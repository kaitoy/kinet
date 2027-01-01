//! Admin management of approval policies (`/api/v1/approval-policies*`).

use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::{Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use super::{comparable_text, supports_approvals};
use crate::auth::AdminUser;
use crate::domain::TicketType;
use crate::error::{ApiError, ErrorResponse};
use crate::groups::validate_name;
use crate::query::{fetch_page, ColumnKind, ListColumn, Page, PageParams};
use crate::response::{ApiOk, ApiResponse};
use crate::schema::{FieldKind, TicketSchemaSnapshot};
use crate::AppState;

pub(super) const MAX_APPROVERS: usize = 100;
const MAX_STEP_ORDER: i32 = 100;
const MAX_CRITERIA: usize = 20;
const MAX_CRITERION_CHARS: usize = 200;

const POLICY_COLUMNS: &str =
    "p.id, p.name, p.ticket_type, p.criteria, p.trigger_status, p.gated_statuses,
     p.on_approved_status, p.on_rejected_status, p.quorum_mode, p.required_count, p.step_order,
     p.is_active, p.created_at, p.updated_at,
     COALESCE((SELECT array_agg(a.user_id ORDER BY a.user_id) FILTER (WHERE a.user_id IS NOT NULL)
               FROM approval_policy_approvers a WHERE a.policy_id = p.id), '{}') AS approver_user_ids,
     COALESCE((SELECT array_agg(a.group_id ORDER BY a.group_id) FILTER (WHERE a.group_id IS NOT NULL)
               FROM approval_policy_approvers a WHERE a.policy_id = p.id), '{}') AS approver_group_ids";

/// Fields clients can filter and sort the list by.
const POLICY_LIST: &[ListColumn] = &[
    ListColumn::new("id", "p.id", ColumnKind::Uuid),
    ListColumn::new("name", "p.name", ColumnKind::Text).sorted_by("lower(p.name)"),
    ListColumn::new(
        "ticket_type",
        "p.ticket_type",
        ColumnKind::Enum(&["change_request", "request"]),
    ),
    ListColumn::new("step_order", "p.step_order", ColumnKind::Int),
    ListColumn::new("is_active", "p.is_active", ColumnKind::Bool),
];

/// Build the router for admin approval policy endpoints.
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/approval-policies",
            get(list_policies).post(create_policy),
        )
        .route(
            "/api/v1/approval-policies/{id}",
            put(update_policy).delete(delete_policy),
        )
}

/// How many approvers of a step must approve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuorumMode {
    /// One approval is enough.
    Any,
    /// Every approver must approve.
    All,
    /// `required_count` approvers must approve.
    MinCount,
}

impl QuorumMode {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::All => "all",
            Self::MinCount => "min_count",
        }
    }
}

/// Approval policy returned by the admin endpoints.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct ApprovalPolicyResponse {
    /// Policy UUID.
    pub id: Uuid,
    /// Display name, also the title of the steps it attaches.
    pub name: String,
    /// `change_request` or `request`.
    pub ticket_type: String,
    /// Detail field key to expected value; the policy applies when every entry matches.
    #[schema(value_type = Object)]
    pub criteria: Value,
    /// Entering this status requests approval.
    pub trigger_status: String,
    /// Statuses the ticket cannot enter before approval.
    pub gated_statuses: Vec<String>,
    /// Status the ticket moves to once every step is approved; `null` leaves it in place.
    pub on_approved_status: Option<String>,
    /// Status the ticket moves to when the step is rejected; `null` leaves it in place.
    pub on_rejected_status: Option<String>,
    /// `any`, `all`, or `min_count`.
    pub quorum_mode: String,
    /// Approvals needed in `min_count` mode.
    pub required_count: i32,
    /// Steps run in ascending order; equal numbers run in parallel.
    pub step_order: i32,
    /// Whether the policy applies to tickets.
    pub is_active: bool,
    /// Approvers named directly.
    pub approver_user_ids: Vec<Uuid>,
    /// User groups whose members approve.
    pub approver_group_ids: Vec<Uuid>,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Last update timestamp.
    pub updated_at: DateTime<Utc>,
}

/// Request payload for creating or replacing an approval policy
/// (see [`ApprovalPolicyResponse`] for the fields).
#[derive(Debug, Deserialize, ToSchema)]
pub struct ApprovalPolicyRequest {
    pub name: String,
    /// `change_request` or `request`.
    pub ticket_type: String,
    /// Detail field key to expected string value; omit to match every ticket of the type.
    #[serde(default)]
    #[schema(value_type = Object)]
    pub criteria: Map<String, Value>,
    pub trigger_status: String,
    pub gated_statuses: Vec<String>,
    #[serde(default)]
    pub on_approved_status: Option<String>,
    #[serde(default)]
    pub on_rejected_status: Option<String>,
    pub quorum_mode: QuorumMode,
    /// Required in `min_count` mode and ignored otherwise.
    #[serde(default)]
    pub required_count: Option<i32>,
    /// Defaults to 1.
    #[serde(default)]
    pub step_order: Option<i32>,
    /// Defaults to `true`. An inactive policy may refer to inactive approvers, statuses, and fields.
    #[serde(default)]
    pub is_active: Option<bool>,
    #[serde(default)]
    pub approver_user_ids: Vec<Uuid>,
    #[serde(default)]
    pub approver_group_ids: Vec<Uuid>,
}

/// List approval policies, by ticket type and step order by default. Fields: `id`, `name`,
/// `ticket_type`, `step_order`, `is_active`.
#[utoipa::path(
    get,
    path = "/api/v1/approval-policies",
    operation_id = "approval_policies_list",
    tag = "approvals",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "One page of the list", body = ApiResponse<Page<ApprovalPolicyResponse>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn list_policies(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<ApprovalPolicyResponse>>, ApiError> {
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        POLICY_LIST,
        "ticket_type,step_order,name",
        POLICY_COLUMNS,
        |qb| {
            qb.push(" FROM approval_policies p WHERE p.tenant_id = ");
            qb.push_bind(admin.tenant_id);
        },
    )
    .await
    .map(ApiOk)
}

/// Create an approval policy. It applies to tickets that enter its trigger status from now on.
#[utoipa::path(
    post,
    path = "/api/v1/approval-policies",
    operation_id = "approval_policies_create",
    tag = "approvals",
    security(("bearer_auth" = [])),
    request_body = ApprovalPolicyRequest,
    responses(
        (status = 201, description = "Created approval policy", body = ApiResponse<ApprovalPolicyResponse>),
        (status = 400, description = "Validation error, or unknown status, field, option, user, or group", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn create_policy(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<ApprovalPolicyRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let policy = save_policy(&state, admin.tenant_id, None, req).await?;
    Ok((StatusCode::CREATED, ApiOk(policy)))
}

/// Replace an approval policy. Steps already attached to tickets keep the old rules.
#[utoipa::path(
    put,
    path = "/api/v1/approval-policies/{id}",
    operation_id = "approval_policies_update",
    tag = "approvals",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Policy UUID")),
    request_body = ApprovalPolicyRequest,
    responses(
        (status = 200, description = "Replaced approval policy", body = ApiResponse<ApprovalPolicyResponse>),
        (status = 400, description = "Validation error, or unknown status, field, option, user, or group", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Policy not found", body = ErrorResponse),
    )
)]
pub async fn update_policy(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(policy_id): Path<Uuid>,
    Json(req): Json<ApprovalPolicyRequest>,
) -> Result<impl IntoResponse, ApiError> {
    save_policy(&state, admin.tenant_id, Some(policy_id), req)
        .await
        .map(ApiOk)
}

/// Delete an approval policy. Steps already attached to tickets stay in force.
#[utoipa::path(
    delete,
    path = "/api/v1/approval-policies/{id}",
    operation_id = "approval_policies_delete",
    tag = "approvals",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Policy UUID")),
    responses(
        (status = 204, description = "Policy deleted"),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Policy not found", body = ErrorResponse),
    )
)]
pub async fn delete_policy(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(policy_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let deleted = sqlx::query("DELETE FROM approval_policies WHERE id = $1 AND tenant_id = $2")
        .bind(policy_id)
        .bind(admin.tenant_id)
        .execute(&state.pool)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Validate and store a policy: a new one, or a replacement of `existing`.
async fn save_policy(
    state: &AppState,
    tenant_id: Uuid,
    existing: Option<Uuid>,
    mut req: ApprovalPolicyRequest,
) -> Result<ApprovalPolicyResponse, ApiError> {
    let invalid = |message: String| Err(ApiError::Validation(message));
    let name = validate_name(&req.name)?;
    let is_active = req.is_active.unwrap_or(true);
    let ticket_type = TicketType::parse(&req.ticket_type)?;
    if !supports_approvals(ticket_type) {
        return invalid("ticket_type must be 'change_request' or 'request'".to_string());
    }

    let mut tx = state.pool.begin().await?;
    // Schema changes check the policies under the locks of these rows, see `check_status_change`
    // and `check_criterion_deletion`.
    sqlx::query(
        "SELECT 1 FROM ticket_field_definitions
         WHERE tenant_id = $1 AND scope IN ('global', $2)
         ORDER BY scope, display_order, id
         FOR SHARE",
    )
    .bind(tenant_id)
    .bind(ticket_type.as_str())
    .execute(&mut *tx)
    .await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, tenant_id).await?;
    // An inactive policy may refer to things that are gone, so that it can always be switched
    // off. Activating it checks them.
    if is_active && !schema.has_active_open_status(ticket_type, &req.trigger_status) {
        return invalid("trigger_status must be an active open status".to_string());
    }
    let gated_statuses = if is_active {
        validate_gated_statuses(&schema, ticket_type, &req.gated_statuses)?
    } else if req.gated_statuses.is_empty() {
        return invalid("gated_statuses must not be empty".to_string());
    } else {
        req.gated_statuses.clone()
    };
    if gated_statuses.contains(&req.trigger_status) {
        return invalid("gated_statuses must not contain trigger_status".to_string());
    }
    for (field, target) in [
        ("on_approved_status", &req.on_approved_status),
        ("on_rejected_status", &req.on_rejected_status),
    ] {
        let Some(target) = target else { continue };
        if is_active {
            schema.validate_status(ticket_type, target, None)?;
        }
        if *target == req.trigger_status {
            return invalid(format!("{field} must differ from trigger_status"));
        }
    }
    if req
        .on_rejected_status
        .as_ref()
        .is_some_and(|target| gated_statuses.contains(target))
    {
        return invalid("on_rejected_status must not be one of gated_statuses".to_string());
    }
    validate_criteria(&schema, ticket_type, &mut req.criteria, is_active)?;
    let step_order = validate_step_order(req.step_order.unwrap_or(1))?;
    let required_count = validate_quorum(
        req.quorum_mode,
        req.required_count,
        req.approver_group_ids
            .is_empty()
            .then_some(req.approver_user_ids.len()),
    )?;
    validate_approver_ids(
        &mut tx,
        tenant_id,
        &req.approver_user_ids,
        &req.approver_group_ids,
        is_active,
    )
    .await?;

    let policy_id = existing.unwrap_or_else(Uuid::now_v7);
    let sql = if existing.is_some() {
        "UPDATE approval_policies
         SET name = $3, ticket_type = $4, criteria = $5, trigger_status = $6, gated_statuses = $7,
             on_approved_status = $8, on_rejected_status = $9, quorum_mode = $10,
             required_count = $11, step_order = $12, is_active = $13, updated_at = NOW()
         WHERE id = $1 AND tenant_id = $2"
    } else {
        "INSERT INTO approval_policies (
             id, tenant_id, name, ticket_type, criteria, trigger_status, gated_statuses,
             on_approved_status, on_rejected_status, quorum_mode, required_count, step_order,
             is_active
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)"
    };
    let saved = sqlx::query(sql)
        .bind(policy_id)
        .bind(tenant_id)
        .bind(&name)
        .bind(ticket_type.as_str())
        .bind(Value::Object(req.criteria))
        .bind(&req.trigger_status)
        .bind(&gated_statuses)
        .bind(&req.on_approved_status)
        .bind(&req.on_rejected_status)
        .bind(req.quorum_mode.as_str())
        .bind(required_count)
        .bind(step_order)
        .bind(is_active)
        .execute(&mut *tx)
        .await?;
    if saved.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }

    sqlx::query("DELETE FROM approval_policy_approvers WHERE policy_id = $1")
        .bind(policy_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO approval_policy_approvers (policy_id, tenant_id, user_id, group_id)
         SELECT $1, $2, id, NULL FROM unnest($3::uuid[]) AS id
         UNION
         SELECT $1, $2, NULL, id FROM unnest($4::uuid[]) AS id",
    )
    .bind(policy_id)
    .bind(tenant_id)
    .bind(&req.approver_user_ids)
    .bind(&req.approver_group_ids)
    .execute(&mut *tx)
    .await?;

    let policy = sqlx::query_as(&format!(
        "SELECT {POLICY_COLUMNS} FROM approval_policies p WHERE p.id = $1"
    ))
    .bind(policy_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(policy)
}

/// How an admin is about to change a ticket status.
#[derive(Clone, Copy, Default)]
pub(crate) struct StatusChange {
    /// It is deactivated or deleted.
    pub removed: bool,
    /// It becomes a closed status.
    pub closed: bool,
    /// It becomes the initial status.
    pub initial: bool,
}

/// Refuse to change a status so that an active policy which uses it could no longer be saved.
/// Tickets might otherwise wait for an approval that nobody can request.
///
/// The caller holds the lock of the status field's definition.
///
/// # Errors
/// [`ApiError::BusinessConflict`] naming the policy.
pub(crate) async fn check_status_change(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
    ticket_type: &str,
    status: &str,
    change: StatusChange,
) -> Result<(), ApiError> {
    let policy: Option<String> = sqlx::query_scalar(
        "SELECT name FROM approval_policies
         WHERE tenant_id = $1 AND ticket_type = $2 AND is_active
           AND ($4 AND $3 IN (trigger_status, on_approved_status, on_rejected_status)
                OR $4 AND $3 = ANY(gated_statuses)
                OR $5 AND $3 = trigger_status
                OR $6 AND $3 = ANY(gated_statuses))
         ORDER BY name LIMIT 1",
    )
    .bind(tenant_id)
    .bind(ticket_type)
    .bind(status)
    .bind(change.removed)
    .bind(change.closed)
    .bind(change.initial)
    .fetch_optional(&mut **tx)
    .await?;
    match policy {
        Some(name) => Err(used_by_policy(&format!("Status '{status}'"), &name)),
        None => Ok(()),
    }
}

fn used_by_policy(subject: &str, policy: &str) -> ApiError {
    ApiError::BusinessConflict(format!(
        "{subject} is used by the approval policy '{policy}'; change or deactivate the policy first."
    ))
}

/// Refuse to delete a detail field, or one `option` of it, that the criteria of an active policy
/// name. The policy would silently stop applying to new tickets.
///
/// The caller holds the lock of the field's definition.
///
/// # Errors
/// [`ApiError::BusinessConflict`] naming the policy.
pub(crate) async fn check_criterion_deletion(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
    scope: &str,
    field_key: &str,
    option: Option<&str>,
) -> Result<(), ApiError> {
    // `validate_criteria` saves the exact option key.
    let policy: Option<String> = sqlx::query_scalar(
        "SELECT name FROM approval_policies
         WHERE tenant_id = $1 AND ($2 = 'global' OR ticket_type = $2) AND is_active
           AND criteria ? $3 AND ($4::text IS NULL OR criteria ->> $3 = $4)
         ORDER BY name LIMIT 1",
    )
    .bind(tenant_id)
    .bind(scope)
    .bind(field_key)
    .bind(option)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(name) = policy else {
        return Ok(());
    };
    let subject = match option {
        Some(option) => format!("Option '{option}' of field '{field_key}'"),
        None => format!("Field '{field_key}'"),
    };
    Err(used_by_policy(&subject, &name))
}

/// Check that every status is active and that new tickets can still be created; removes
/// duplicates, keeping the order.
pub(super) fn validate_gated_statuses(
    schema: &TicketSchemaSnapshot,
    ticket_type: TicketType,
    raw: &[String],
) -> Result<Vec<String>, ApiError> {
    if raw.is_empty() {
        return Err(ApiError::Validation(
            "gated_statuses must not be empty".to_string(),
        ));
    }
    let mut unique: Vec<String> = Vec::new();
    for status in raw {
        schema.validate_status(ticket_type, status, None)?;
        if schema.is_initial_status(ticket_type, status) {
            return Err(ApiError::Validation(format!(
                "gated_statuses must not contain the initial status '{status}'"
            )));
        }
        if !unique.contains(status) {
            unique.push(status.clone());
        }
    }
    Ok(unique)
}

pub(super) fn validate_step_order(step_order: i32) -> Result<i32, ApiError> {
    if (1..=MAX_STEP_ORDER).contains(&step_order) {
        Ok(step_order)
    } else {
        Err(ApiError::Validation(format!(
            "step_order must be 1..={MAX_STEP_ORDER}"
        )))
    }
}

/// Return the `min_count` to store. `approvers` is their number when it is already known.
pub(super) fn validate_quorum(
    mode: QuorumMode,
    required_count: Option<i32>,
    approvers: Option<usize>,
) -> Result<i32, ApiError> {
    if mode != QuorumMode::MinCount {
        return Ok(1);
    }
    let count = required_count.unwrap_or(0);
    let most = approvers.unwrap_or(MAX_APPROVERS);
    if usize::try_from(count).is_ok_and(|count| (1..=most).contains(&count)) {
        Ok(count)
    } else {
        Err(ApiError::Validation(
            "required_count must be between 1 and the number of approvers".to_string(),
        ))
    }
}

/// Check that there are approvers, and that all of them are users or groups of the tenant, which
/// must be active if `require_active` is set. Service accounts cannot sign in to approve anything.
pub(super) async fn validate_approver_ids(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
    users: &[Uuid],
    groups: &[Uuid],
    require_active: bool,
) -> Result<(), ApiError> {
    let count = users.len() + groups.len();
    if count == 0 || count > MAX_APPROVERS {
        return Err(ApiError::Validation(format!(
            "1..={MAX_APPROVERS} approver users or groups are required"
        )));
    }
    let all_known: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS (
                    SELECT 1 FROM unnest($2::uuid[]) AS wanted (id)
                    WHERE NOT EXISTS (SELECT 1 FROM users u
                                      WHERE u.id = wanted.id AND u.tenant_id = $1
                                        AND u.role <> 'service'
                                        AND (u.is_active OR NOT $4)))
            AND NOT EXISTS (
                    SELECT 1 FROM unnest($3::uuid[]) AS wanted (id)
                    WHERE NOT EXISTS (SELECT 1 FROM user_groups g
                                      WHERE g.id = wanted.id AND g.tenant_id = $1
                                        AND (g.is_active OR NOT $4)))",
    )
    .bind(tenant_id)
    .bind(users)
    .bind(groups)
    .bind(require_active)
    .fetch_one(&mut **tx)
    .await?;
    if all_known {
        Ok(())
    } else {
        Err(ApiError::Validation(
            "approvers must be active users or user groups, not service accounts".to_string(),
        ))
    }
}

/// Check the criteria and turn the values of select fields into exact option keys.
fn validate_criteria(
    schema: &TicketSchemaSnapshot,
    ticket_type: TicketType,
    criteria: &mut Map<String, Value>,
    require_active: bool,
) -> Result<(), ApiError> {
    if criteria.len() > MAX_CRITERIA {
        return Err(ApiError::Validation(format!(
            "criteria must have at most {MAX_CRITERIA} entries"
        )));
    }
    for (key, value) in criteria {
        let field = schema.active_detail_field(ticket_type, key);
        if require_active && field.is_none() {
            return Err(ApiError::Validation(format!(
                "criteria.{key} is not an active detail field of this ticket type"
            )));
        }
        let valid = value.as_str().is_some_and(|text| {
            !text.trim().is_empty() && text.chars().count() <= MAX_CRITERION_CHARS
        });
        if !valid {
            return Err(ApiError::Validation(format!(
                "criteria.{key} must be a 1..={MAX_CRITERION_CHARS} character string"
            )));
        }
        let Some(field) = field else { continue };
        if FieldKind::parse(&field.definition.field_kind)?.has_options() {
            let option_key = comparable_text(value);
            // Tickets may still have a deactivated option, so it only has to exist.
            if require_active && !field.options.iter().any(|o| o.option_key == option_key) {
                return Err(ApiError::Validation(format!(
                    "criteria.{key} must be one of the field's options"
                )));
            }
            *value = Value::String(option_key);
        }
    }
    Ok(())
}
