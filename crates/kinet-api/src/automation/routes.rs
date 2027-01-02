use std::collections::HashSet;

use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::types::Json as SqlJson;
use utoipa::ToSchema;
use uuid::Uuid;

use super::idle::{find_idle, forget_idle_runs_without_effect};
use super::rules::{validate, AutomationAction, AutomationCondition, AutomationTrigger};
use super::worker::{AppliedAction, AutomationStatus, CommentFacts, Rule, Runner, TicketRow};
use crate::auth::{AdminUser, TenantUser};
use crate::error::{ApiError, ErrorResponse};
use crate::groups::{validate_description, validate_name};
use crate::query::{fetch_page, ColumnKind, ListColumn, Page, PageParams};
use crate::response::{ApiOk, ApiResponse};
use crate::schema::TicketSchemaSnapshot;
use crate::AppState;

/// Rules one tenant may have. The screen shows and reorders all of them at once.
const MAX_RULES: i64 = 100;

const RULE_COLUMNS: &str = "id, name, description, enabled, execution_order, trigger_type,
     idle_hours, conditions, actions, created_by, updated_by, created_at, updated_at";

const TRIGGERS: &[&str] = &[
    "ticket_created",
    "ticket_updated",
    "status_changed",
    "comment_added",
    "link_added",
    "status_idle",
];

/// Rule fields clients can filter and sort by.
const RULE_LIST: &[ListColumn] = &[
    ListColumn::new("id", "id", ColumnKind::Uuid),
    ListColumn::new("name", "name", ColumnKind::Text).sorted_by("lower(name)"),
    ListColumn::new("enabled", "enabled", ColumnKind::Bool),
    ListColumn::new("execution_order", "execution_order", ColumnKind::Int),
    ListColumn::new("trigger_type", "trigger_type", ColumnKind::Enum(TRIGGERS)),
    ListColumn::new("updated_at", "updated_at", ColumnKind::Timestamp),
];

/// Execution log fields clients can filter and sort by.
const EXECUTION_LIST: &[ListColumn] = &[
    ListColumn::new("id", "e.id", ColumnKind::Uuid),
    ListColumn::new("rule_id", "e.rule_id", ColumnKind::Uuid),
    ListColumn::new("ticket_id", "e.ticket_id", ColumnKind::Uuid),
    ListColumn::new("ticket_key", "t.ticket_key", ColumnKind::Text),
    ListColumn::new(
        "status",
        "e.status",
        ColumnKind::Enum(&["matched", "skipped", "failed"]),
    ),
    ListColumn::new("executed_at", "e.created_at", ColumnKind::Timestamp),
];

/// Build the router for managing automation rules.
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/automation-rules",
            get(list_rules).post(create_rule),
        )
        .route("/api/v1/automation-rules/reorder", post(reorder_rules))
        .route("/api/v1/automation-rules/dry-run", post(dry_run_rule))
        .route("/api/v1/automation-rules/count-idle", post(count_idle))
        .route("/api/v1/automation-rules/executions", get(list_executions))
        .route(
            "/api/v1/automation-rules/{id}",
            put(update_rule).delete(delete_rule),
        )
}

/// Automation rule of the tenant.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct AutomationRuleResponse {
    /// Rule UUID.
    pub id: Uuid,
    /// Name, which the history of tickets shows.
    pub name: String,
    /// What the rule is for.
    pub description: String,
    /// Whether the rule runs.
    pub enabled: bool,
    /// Rules run in ascending order.
    pub execution_order: i32,
    /// What sets the rule off.
    pub trigger_type: AutomationTrigger,
    /// Hours after which `status_idle` sets the rule off; `null` for other triggers.
    pub idle_hours: Option<i32>,
    /// Conditions, all of which have to match.
    #[schema(value_type = Vec<AutomationCondition>)]
    pub conditions: SqlJson<Vec<AutomationCondition>>,
    /// What the rule does.
    #[schema(value_type = Vec<AutomationAction>)]
    pub actions: SqlJson<Vec<AutomationAction>>,
    /// Admin who created the rule.
    pub created_by: Uuid,
    /// Admin who changed the rule last.
    pub updated_by: Uuid,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Last update timestamp.
    pub updated_at: DateTime<Utc>,
}

/// Request payload for creating, replacing, or trying out an automation rule.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AutomationRuleRequest {
    /// Name (trimmed, 1..=200 characters).
    pub name: String,
    /// What the rule is for (up to 2000 characters).
    #[serde(default)]
    pub description: String,
    /// Whether the rule runs. A disabled rule may refer to things that no longer exist.
    pub enabled: bool,
    /// What sets the rule off.
    pub trigger_type: AutomationTrigger,
    /// Hours after which `status_idle` sets the rule off (1..=8760). Required with, and only allowed
    /// with, that trigger.
    #[serde(default)]
    pub idle_hours: Option<i32>,
    /// Conditions, all of which have to match; none matches every ticket.
    #[serde(default)]
    pub conditions: Vec<AutomationCondition>,
    /// What the rule does (1..=20).
    pub actions: Vec<AutomationAction>,
    /// `updated_at` of the rule that this one was made from. If given, a rule that has changed since
    /// then is not replaced.
    #[serde(default)]
    pub updated_at: Option<DateTime<Utc>>,
}

/// Request payload for `POST /api/v1/automation-rules/reorder`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReorderAutomationRulesRequest {
    /// IDs of all rules of the tenant, in the order in which they shall run.
    pub ids: Vec<Uuid>,
}

/// Request payload for `POST /api/v1/automation-rules/dry-run`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DryRunAutomationRuleRequest {
    /// Key of the ticket to try the rule on, such as `INC-42`.
    pub ticket_key: String,
    /// The rule, which does not need to be saved.
    pub rule: AutomationRuleRequest,
}

/// Request payload for `POST /api/v1/automation-rules/count-idle`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CountIdleTicketsRequest {
    /// A rule with the trigger `status_idle`, as it is about to be saved.
    pub rule: AutomationRuleRequest,
    /// ID of the rule if it exists already, to leave out the tickets that it has handled.
    #[serde(default)]
    pub rule_id: Option<Uuid>,
}

/// How many tickets a `status_idle` rule would run on right away.
#[derive(Debug, Serialize, ToSchema)]
pub struct CountIdleTicketsResponse {
    /// Number of tickets that are overdue and match all conditions.
    pub tickets: usize,
}

/// What a rule would do to a ticket.
#[derive(Debug, Serialize, ToSchema)]
pub struct DryRunAutomationRuleResponse {
    /// Ticket the rule was tried on.
    pub ticket_id: Uuid,
    /// Key of that ticket.
    pub ticket_key: String,
    /// Whether each condition matches, in the order of the rule.
    pub conditions: Vec<bool>,
    /// What would become of the actions; `null` if the conditions do not match.
    pub status: Option<AutomationStatus>,
    /// What the rule would do.
    pub actions_applied: Vec<AppliedAction>,
    /// Why it would do nothing.
    pub error_message: Option<String>,
}

/// Entry of the execution log: a rule whose conditions matched.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub struct AutomationExecutionItem {
    /// Entry UUID.
    pub id: Uuid,
    /// Rule that ran.
    pub rule_id: Uuid,
    /// Name of that rule.
    pub rule_name: String,
    /// Ticket it ran on.
    pub ticket_id: Uuid,
    /// Key of that ticket.
    pub ticket_key: String,
    /// Trigger that set it off.
    pub trigger_event: String,
    /// What became of it.
    pub status: AutomationStatus,
    /// What it did.
    #[schema(value_type = Vec<AppliedAction>)]
    pub actions_applied: SqlJson<Vec<AppliedAction>>,
    /// Why it did nothing.
    pub error_message: Option<String>,
    /// When it ran.
    pub executed_at: DateTime<Utc>,
}

/// List the tenant's automation rules, in the order in which they run by default.
///
/// Fields: `id`, `name`, `enabled`, `execution_order`, `trigger_type`, `updated_at`.
#[utoipa::path(
    get,
    path = "/api/v1/automation-rules",
    operation_id = "automation_rules_list",
    tag = "automation",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "One page of the list", body = ApiResponse<Page<AutomationRuleResponse>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn list_rules(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<AutomationRuleResponse>>, ApiError> {
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        RULE_LIST,
        "execution_order",
        RULE_COLUMNS,
        |qb| {
            qb.push(" FROM automation_rules WHERE tenant_id = ");
            qb.push_bind(admin.tenant_id);
        },
    )
    .await
    .map(ApiOk)
}

/// Create an automation rule, which runs after the existing ones.
#[utoipa::path(
    post,
    path = "/api/v1/automation-rules",
    operation_id = "automation_rules_create",
    tag = "automation",
    security(("bearer_auth" = [])),
    request_body = AutomationRuleRequest,
    responses(
        (status = 201, description = "Created rule", body = ApiResponse<AutomationRuleResponse>),
        (status = 400, description = "Validation error, or unknown status, field, option, user, or group", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 409, description = "The tenant has the maximum number of rules", body = ErrorResponse),
    )
)]
pub async fn create_rule(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<AutomationRuleRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok((
        StatusCode::CREATED,
        ApiOk(save_rule(&state, admin, None, req).await?),
    ))
}

/// Replace an automation rule. Its place in the order stays the same.
#[utoipa::path(
    put,
    path = "/api/v1/automation-rules/{id}",
    operation_id = "automation_rules_update",
    tag = "automation",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Rule UUID")),
    request_body = AutomationRuleRequest,
    responses(
        (status = 200, description = "Replaced rule", body = ApiResponse<AutomationRuleResponse>),
        (status = 400, description = "Validation error, or unknown status, field, option, user, or group", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Rule not found", body = ErrorResponse),
        (status = 409, description = "The rule has changed since `updated_at`", body = ErrorResponse),
    )
)]
pub async fn update_rule(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(rule_id): Path<Uuid>,
    Json(req): Json<AutomationRuleRequest>,
) -> Result<ApiOk<AutomationRuleResponse>, ApiError> {
    save_rule(&state, admin, Some(rule_id), req)
        .await
        .map(ApiOk)
}

/// Validate and store a rule: a new one, or a replacement of `existing`.
async fn save_rule(
    state: &AppState,
    admin: TenantUser,
    existing: Option<Uuid>,
    mut req: AutomationRuleRequest,
) -> Result<AutomationRuleResponse, ApiError> {
    let name = validate_name(&req.name)?;
    let description = validate_description(&req.description)?;
    let mut tx = state.pool.begin().await?;
    if let Some(rule_id) = existing {
        let updated_at: DateTime<Utc> = sqlx::query_scalar(
            "SELECT updated_at FROM automation_rules WHERE id = $1 AND tenant_id = $2 FOR UPDATE",
        )
        .bind(rule_id)
        .bind(admin.tenant_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::NotFound)?;
        if req.updated_at.is_some_and(|loaded| loaded != updated_at) {
            return Err(ApiError::BusinessConflict(
                "the rule has changed meanwhile; load it again before you change it".to_string(),
            ));
        }
    }
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, admin.tenant_id).await?;
    let check_references = req.enabled;
    validate(
        &mut tx,
        &schema,
        admin.tenant_id,
        &mut req,
        check_references,
    )
    .await?;

    let sql = if existing.is_some() {
        format!(
            "UPDATE automation_rules
             SET name = $3, description = $4, enabled = $5, trigger_type = $6, conditions = $7,
                 actions = $8, updated_by = $9, idle_hours = $10, updated_at = NOW()
             WHERE id = $1 AND tenant_id = $2
             RETURNING {RULE_COLUMNS}"
        )
    } else {
        lock_rules(&mut tx, admin.tenant_id).await?;
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM automation_rules WHERE tenant_id = $1")
                .bind(admin.tenant_id)
                .fetch_one(&mut *tx)
                .await?;
        if count >= MAX_RULES {
            return Err(ApiError::BusinessConflict(format!(
                "automation rule limit ({MAX_RULES}) reached"
            )));
        }
        format!(
            "INSERT INTO automation_rules
                 (id, tenant_id, name, description, enabled, trigger_type, conditions, actions,
                  created_by, updated_by, idle_hours, execution_order)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9, $10,
                     (SELECT COALESCE(MAX(execution_order) + 1, 0)
                      FROM automation_rules WHERE tenant_id = $2))
             RETURNING {RULE_COLUMNS}"
        )
    };
    let rule = sqlx::query_as(&sql)
        .bind(existing.unwrap_or_else(Uuid::now_v7))
        .bind(admin.tenant_id)
        .bind(name)
        .bind(description)
        .bind(req.enabled)
        .bind(req.trigger_type)
        .bind(SqlJson(req.conditions))
        .bind(SqlJson(req.actions))
        .bind(admin.user_id)
        .bind(req.idle_hours)
        .fetch_one(&mut *tx)
        .await?;
    // The admin may just have fixed what was wrong, so try the tickets again.
    if let Some(rule_id) = existing {
        forget_idle_runs_without_effect(&mut tx, admin.tenant_id, rule_id).await?;
    }
    tx.commit().await?;
    Ok(rule)
}

/// Let only one admin at a time change which rules there are and how they are ordered.
async fn lock_rules(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "SELECT pg_advisory_xact_lock(hashtextextended('automation_rules:' || $1::text, 0))",
    )
    .bind(tenant_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Delete an automation rule with its execution log. The history of tickets keeps its name.
#[utoipa::path(
    delete,
    path = "/api/v1/automation-rules/{id}",
    operation_id = "automation_rules_delete",
    tag = "automation",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Rule UUID")),
    responses(
        (status = 204, description = "Rule deleted"),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Rule not found", body = ErrorResponse),
    )
)]
pub async fn delete_rule(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(rule_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let deleted = sqlx::query("DELETE FROM automation_rules WHERE id = $1 AND tenant_id = $2")
        .bind(rule_id)
        .bind(admin.tenant_id)
        .execute(&state.pool)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Set the order in which the tenant's rules run.
#[utoipa::path(
    post,
    path = "/api/v1/automation-rules/reorder",
    operation_id = "automation_rules_reorder",
    tag = "automation",
    security(("bearer_auth" = [])),
    request_body = ReorderAutomationRulesRequest,
    responses(
        (status = 204, description = "Order changed"),
        (status = 400, description = "The IDs are not those of all rules", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn reorder_rules(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<ReorderAutomationRulesRequest>,
) -> Result<StatusCode, ApiError> {
    let mut tx = state.pool.begin().await?;
    lock_rules(&mut tx, admin.tenant_id).await?;
    let known: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM automation_rules WHERE tenant_id = $1")
            .bind(admin.tenant_id)
            .fetch_all(&mut *tx)
            .await?;
    let requested: HashSet<Uuid> = req.ids.iter().copied().collect();
    if requested.len() != req.ids.len() || requested != known.into_iter().collect() {
        return Err(ApiError::Validation(
            "ids must name every rule exactly once; the rules may have changed meanwhile"
                .to_string(),
        ));
    }
    sqlx::query(
        "UPDATE automation_rules r
         SET execution_order = o.position - 1
         FROM unnest($1::uuid[]) WITH ORDINALITY AS o (id, position)
         WHERE r.id = o.id AND r.tenant_id = $2",
    )
    .bind(&req.ids)
    .bind(admin.tenant_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Tell what a rule would do to a ticket, without changing anything.
///
/// The rule is run for real and then rolled back, so the result covers validation and approvals.
/// Its trigger is taken for granted, also the hours of `status_idle`, and conditions on a comment look at the latest one.
#[utoipa::path(
    post,
    path = "/api/v1/automation-rules/dry-run",
    operation_id = "automation_rules_dry_run",
    tag = "automation",
    security(("bearer_auth" = [])),
    request_body = DryRunAutomationRuleRequest,
    responses(
        (status = 200, description = "What the rule would do", body = ApiResponse<DryRunAutomationRuleResponse>),
        (status = 400, description = "The rule is not valid", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
    )
)]
pub async fn dry_run_rule(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<DryRunAutomationRuleRequest>,
) -> Result<ApiOk<DryRunAutomationRuleResponse>, ApiError> {
    let mut rule = req.rule;
    let mut tx = state.pool.begin().await?;
    let (ticket_id, ticket_key): (Uuid, String) = sqlx::query_as(
        "SELECT id, ticket_key FROM tickets WHERE ticket_key = upper(trim($1)) AND tenant_id = $2",
    )
    .bind(&req.ticket_key)
    .bind(admin.tenant_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    let runner = Runner::new(&mut tx, &state.config, admin.tenant_id).await?;
    validate(&mut tx, runner.schema(), admin.tenant_id, &mut rule, true).await?;
    let comment: Option<CommentFacts> = if rule.trigger_type == AutomationTrigger::CommentAdded {
        sqlx::query_as(
            "SELECT c.visibility, c.author_id, u.role AS author_role
             FROM ticket_comments c JOIN users u ON u.id = c.author_id
             WHERE c.ticket_id = $1 AND c.tenant_id = $2
             ORDER BY c.created_at DESC, c.id DESC
             LIMIT 1",
        )
        .bind(ticket_id)
        .bind(admin.tenant_id)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        None
    };
    let rule = Rule::unsaved(rule, admin.tenant_id);
    let ticket = TicketRow::lock(&mut tx, admin.tenant_id, ticket_id).await?;
    let facts = ticket.facts(comment.as_ref());
    let cascade_id = Uuid::now_v7();
    runner
        .lock_linked(&mut tx, std::slice::from_ref(&rule), cascade_id, ticket_id)
        .await?;
    let outcome = runner
        .run(&mut tx, &rule, &ticket, &facts, (cascade_id, 0), false)
        .await?;
    tx.rollback().await?;
    Ok(ApiOk(DryRunAutomationRuleResponse {
        ticket_id,
        ticket_key,
        conditions: outcome.conditions,
        status: outcome.status,
        actions_applied: outcome.applied,
        error_message: outcome.message,
    }))
}

/// Count the tickets on which a `status_idle` rule would run within minutes of being saved.
#[utoipa::path(
    post,
    path = "/api/v1/automation-rules/count-idle",
    operation_id = "automation_rules_count_idle",
    tag = "automation",
    security(("bearer_auth" = [])),
    request_body = CountIdleTicketsRequest,
    responses(
        (status = 200, description = "Number of tickets", body = ApiResponse<CountIdleTicketsResponse>),
        (status = 400, description = "The rule is not valid", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn count_idle(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<CountIdleTicketsRequest>,
) -> Result<ApiOk<CountIdleTicketsResponse>, ApiError> {
    let mut rule = req.rule;
    if rule.trigger_type != AutomationTrigger::StatusIdle {
        return Err(ApiError::Validation(
            "the rule must have the trigger 'status_idle'".to_string(),
        ));
    }
    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, admin.tenant_id).await?;
    validate(&mut tx, &schema, admin.tenant_id, &mut rule, true).await?;
    let mut rule = Rule::unsaved(rule, admin.tenant_id);
    if let Some(rule_id) = req.rule_id {
        rule.id = rule_id;
        // As saving the rule does.
        forget_idle_runs_without_effect(&mut tx, admin.tenant_id, rule_id).await?;
    }
    let tickets = find_idle(&mut tx, &rule).await?.len();
    tx.rollback().await?;
    Ok(ApiOk(CountIdleTicketsResponse { tickets }))
}

/// List what rules did, newest first by default. Entries are kept for 90 days.
///
/// Fields: `id`, `rule_id`, `ticket_id`, `ticket_key`, `status`, `executed_at`.
#[utoipa::path(
    get,
    path = "/api/v1/automation-rules/executions",
    operation_id = "automation_rules_list_executions",
    tag = "automation",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "One page of the list", body = ApiResponse<Page<AutomationExecutionItem>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn list_executions(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<AutomationExecutionItem>>, ApiError> {
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        EXECUTION_LIST,
        "-executed_at",
        "e.id, e.rule_id, r.name AS rule_name, e.ticket_id, t.ticket_key, e.trigger_event,
         e.status, e.actions_applied, e.error_message, e.created_at AS executed_at",
        |qb| {
            qb.push(
                " FROM automation_executions e
                 JOIN automation_rules r ON r.id = e.rule_id
                 JOIN tickets t ON t.id = e.ticket_id
                 WHERE e.tenant_id = ",
            );
            qb.push_bind(admin.tenant_id);
        },
    )
    .await
    .map(ApiOk)
}
