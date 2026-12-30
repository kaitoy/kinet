//! Approval steps of a ticket: listing, ad-hoc steps, decisions, and admin interventions.

use axum::extract::{Path, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::types::Json as SqlJson;
use sqlx::{Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use super::policies::{
    validate_approver_ids, validate_gated_statuses, validate_quorum, validate_step_order,
    QuorumMode, MAX_APPROVERS,
};
use super::{
    advance, cancel_step, decide, expand_approvers, insert_approvers, insert_step,
    is_emergency_change, live_steps, log, matching_policies, notify_current_approvers,
    required_approvals, resolve_step, set_step_status, supports_approvals, ApprovalContext,
    ApprovalTicket, LiveStep, NewStep, Vote,
};
use crate::auth::{AdminUser, OperatorUser, RequesterUser, Role, TenantUser};
use crate::domain::TicketType;
use crate::error::{ApiError, ErrorResponse};
use crate::groups::validate_name;
use crate::query::{
    fetch_page, fetch_page_with_max_limit, ColumnKind, ListColumn, Page, PageParams,
    MAX_TEXT_LIST_LIMIT,
};
use crate::response::{ApiOk, ApiResponse};
use crate::schema::TicketSchemaSnapshot;
use crate::AppState;

const MAX_COMMENT_CHARS: usize = 2000;
const MAX_LIVE_STEPS: usize = 50;

const STATUSES: ColumnKind =
    ColumnKind::Enum(&["pending", "approved", "rejected", "cancelled", "overridden"]);

const APPROVAL_COLUMNS: &str =
    "a.id, a.ticket_id, a.policy_id, a.from_policy, a.step_order, a.title, a.gated_statuses,
     a.quorum_mode, a.required_count, a.status, a.requested_by, a.decided_at, a.created_at,
     COALESCE((SELECT jsonb_agg(jsonb_build_object(
                          'id', d.id, 'approver_id', d.approver_id, 'decision', d.decision,
                          'comment', d.comment, 'decided_at', d.decided_at) ORDER BY d.id)
               FROM ticket_approval_decisions d WHERE d.approval_id = a.id), '[]') AS decisions";

/// Fields clients can filter and sort a ticket's approval steps by.
const APPROVAL_LIST: &[ListColumn] = &[
    ListColumn::new("id", "a.id", ColumnKind::Uuid),
    ListColumn::new("status", "a.status", STATUSES),
    ListColumn::new("step_order", "a.step_order", ColumnKind::Int),
    ListColumn::new("created_at", "a.created_at", ColumnKind::Timestamp),
];

/// Whether the approver `d` may vote on step `a` now.
const ACTIONABLE: &str = "(a.status = 'pending' AND d.decision = 'pending' AND NOT EXISTS (
         SELECT 1 FROM ticket_approvals earlier
         WHERE earlier.ticket_id = a.ticket_id AND earlier.status = 'pending'
           AND earlier.step_order < a.step_order))";

/// Fields approvers can filter and sort their portal approvals by.
const PORTAL_APPROVAL_LIST: &[ListColumn] = &[
    ListColumn::new("id", "a.id", ColumnKind::Uuid),
    ListColumn::new("status", "a.status", STATUSES),
    ListColumn::new(
        "decision",
        "d.decision",
        ColumnKind::Enum(&["pending", "approved", "rejected"]),
    ),
    ListColumn::new("actionable", ACTIONABLE, ColumnKind::Bool),
    ListColumn::new("ticket_key", "t.ticket_key", ColumnKind::Text),
    ListColumn::new("created_at", "a.created_at", ColumnKind::Timestamp),
];

/// Build the router for ticket approval endpoints.
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/tickets/{id}/approvals",
            get(list_ticket_approvals).post(create_approval),
        )
        .route(
            "/api/v1/tickets/{id}/approvals/override",
            post(override_approvals),
        )
        .route("/api/v1/approvals/{id}/decide", post(decide_approval))
        .route("/api/v1/approvals/{id}/cancel", post(cancel_approval))
        .route("/api/v1/approvals/{id}/approvers", put(replace_approvers))
        .route("/api/v1/portal/approvals", get(list_my_approvals))
        .route(
            "/api/v1/portal/approvals/{id}/decide",
            post(portal_decide_approval),
        )
}

/// One approver's vote on an approval step.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ApprovalDecisionItem {
    /// Decision UUID.
    pub id: Uuid,
    /// Approver user UUID.
    pub approver_id: Uuid,
    /// `pending`, `approved`, or `rejected`.
    pub decision: String,
    /// Comment given with the vote.
    pub comment: Option<String>,
    /// When the approver voted.
    pub decided_at: Option<DateTime<Utc>>,
}

/// One approval step of a ticket with its approvers' votes.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct TicketApprovalResponse {
    /// Approval step UUID.
    pub id: Uuid,
    /// Ticket the step belongs to.
    pub ticket_id: Uuid,
    /// Policy that attached the step, unless it was added by hand or the policy was deleted.
    pub policy_id: Option<Uuid>,
    /// Whether a policy attached the step; only admins may change those.
    pub from_policy: bool,
    /// Steps run in ascending order; equal numbers run in parallel.
    pub step_order: i32,
    /// What is being approved.
    pub title: String,
    /// Statuses the ticket cannot enter before approval.
    pub gated_statuses: Vec<String>,
    /// `any`, `all`, or `min_count`.
    pub quorum_mode: String,
    /// Number of approvals the step needs.
    pub required_count: i32,
    /// `pending`, `approved`, `rejected`, `cancelled`, or `overridden`.
    pub status: String,
    /// User whose action requested the approval.
    pub requested_by: Uuid,
    /// When the step left `pending`.
    pub decided_at: Option<DateTime<Utc>>,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Approvers and their votes.
    #[schema(value_type = Vec<ApprovalDecisionItem>)]
    pub decisions: SqlJson<Vec<ApprovalDecisionItem>>,
}

/// Request payload for adding an approval step to a ticket by hand.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateApprovalRequest {
    /// What is being approved (1..=200 characters).
    pub title: String,
    #[serde(default)]
    pub approver_user_ids: Vec<Uuid>,
    /// User groups whose current members approve.
    #[serde(default)]
    pub approver_group_ids: Vec<Uuid>,
    pub quorum_mode: QuorumMode,
    /// Required in `min_count` mode and ignored otherwise.
    #[serde(default)]
    pub required_count: Option<i32>,
    /// Defaults to one after the last step.
    #[serde(default)]
    pub step_order: Option<i32>,
    /// Statuses the ticket cannot enter before approval.
    pub gated_statuses: Vec<String>,
}

/// Request payload for replacing the approvers of a pending step.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ReplaceApproversRequest {
    /// New approvers. Those who already voted stay approvers in any case.
    #[serde(default)]
    pub approver_user_ids: Vec<Uuid>,
    /// User groups whose current members approve.
    #[serde(default)]
    pub approver_group_ids: Vec<Uuid>,
}

/// An approver's vote as sent by clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalVote {
    Approve,
    Reject,
}

/// Request payload for deciding on an approval step.
#[derive(Debug, Deserialize, ToSchema)]
pub struct DecideApprovalRequest {
    pub decision: ApprovalVote,
    /// Up to 2000 characters; required to reject.
    #[serde(default)]
    pub comment: Option<String>,
}

/// Request payload for overriding the approvals of an emergency change.
#[derive(Debug, Deserialize, ToSchema)]
pub struct OverrideApprovalsRequest {
    /// Why the change cannot wait for approval (1..=2000 characters).
    pub reason: String,
}

/// Label and readable value of a requester-visible ticket field.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PortalApprovalField {
    pub label: String,
    pub value: String,
}

/// An approval step assigned to the caller, with what they may know about its ticket.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PortalApprovalItem {
    /// Approval step UUID.
    pub id: Uuid,
    /// What is being approved.
    pub title: String,
    /// `pending`, `approved`, `rejected`, `cancelled`, or `overridden`.
    pub status: String,
    /// The caller's vote: `pending`, `approved`, or `rejected`.
    pub decision: String,
    /// The caller's comment.
    pub comment: Option<String>,
    /// When the caller voted.
    pub decided_at: Option<DateTime<Utc>>,
    /// Whether the caller may vote now.
    pub actionable: bool,
    /// When approval was requested.
    pub created_at: DateTime<Utc>,
    pub ticket_key: String,
    /// `change_request` or `request`.
    pub ticket_type: String,
    pub ticket_title: String,
    pub ticket_description: String,
    pub ticket_status_label: String,
    pub requester_name: Option<String>,
    /// Ticket fields that are set and marked as visible to requesters.
    pub fields: Vec<PortalApprovalField>,
}

#[derive(Debug, sqlx::FromRow)]
struct PortalApprovalRow {
    id: Uuid,
    title: String,
    status: String,
    decision: String,
    comment: Option<String>,
    decided_at: Option<DateTime<Utc>>,
    actionable: bool,
    created_at: DateTime<Utc>,
    ticket_key: String,
    ticket_type: String,
    ticket_title: String,
    ticket_description: String,
    ticket_status: String,
    requester_name: Option<String>,
    details: Value,
}

/// List the approval steps of a ticket, including cancelled ones, in step order by default.
///
/// Fields: `id`, `status`, `step_order`, `created_at`.
#[utoipa::path(
    get,
    path = "/api/v1/tickets/{id}/approvals",
    operation_id = "tickets_list_approvals",
    tag = "approvals",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Ticket UUID"), PageParams),
    responses(
        (status = 200, description = "One page of the list", body = ApiResponse<Page<TicketApprovalResponse>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
    )
)]
pub async fn list_ticket_approvals(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(ticket_id): Path<Uuid>,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<TicketApprovalResponse>>, ApiError> {
    crate::tickets::search::ensure_ticket_exists(&state.pool, operator.tenant_id, ticket_id)
        .await?;
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        APPROVAL_LIST,
        "step_order,created_at",
        APPROVAL_COLUMNS,
        |qb| {
            qb.push(" FROM ticket_approvals a WHERE a.ticket_id = ")
                .push_bind(ticket_id);
            qb.push(" AND a.tenant_id = ").push_bind(operator.tenant_id);
        },
    )
    .await
    .map(ApiOk)
}

/// Add an approval step to an open Change Request or Request by hand.
#[utoipa::path(
    post,
    path = "/api/v1/tickets/{id}/approvals",
    operation_id = "tickets_create_approval",
    tag = "approvals",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Ticket UUID")),
    request_body = CreateApprovalRequest,
    responses(
        (status = 201, description = "Created approval step", body = ApiResponse<TicketApprovalResponse>),
        (status = 400, description = "Validation error, or a ticket that cannot have approvals", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
    )
)]
pub async fn create_approval(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(ticket_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<CreateApprovalRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let invalid = |message: &str| Err(ApiError::Validation(message.to_string()));
    let title = validate_name(&req.title)?;
    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, operator.tenant_id).await?;
    let ticket = ApprovalTicket::lock(&mut tx, operator.tenant_id, ticket_id).await?;
    let ticket_type = ticket.ticket_type()?;
    if !supports_approvals(ticket_type) {
        return invalid("only change requests and requests can have approvals");
    }
    if schema.is_closed_status(ticket_type, &ticket.status) {
        return invalid("closed tickets cannot have new approvals");
    }
    let gated_statuses = validate_gated_statuses(&schema, ticket_type, &req.gated_statuses)?;
    if gated_statuses.contains(&ticket.status) {
        return invalid("gated_statuses must not contain the ticket's current status");
    }
    validate_approver_ids(
        &mut tx,
        operator.tenant_id,
        &req.approver_user_ids,
        &req.approver_group_ids,
    )
    .await?;
    let approvers = expand_approvers(
        &mut tx,
        operator.tenant_id,
        &req.approver_user_ids,
        &req.approver_group_ids,
    )
    .await?;
    if approvers.is_empty() || approvers.len() > MAX_APPROVERS {
        return invalid("the selected groups have no active members, or too many");
    }
    let required_count =
        validate_quorum(req.quorum_mode, req.required_count, Some(approvers.len()))?;
    let steps = live_steps(&mut tx, ticket_id).await?;
    if steps.len() >= MAX_LIVE_STEPS {
        return invalid("the ticket has too many approval steps");
    }
    let last_order = steps.iter().map(|step| step.step_order).max().unwrap_or(0);
    let step_order = validate_step_order(req.step_order.unwrap_or(last_order + 1))?;

    let ctx = ApprovalContext {
        schema: &schema,
        config: &state.config,
        actor_id: operator.user_id,
        request_id: request_id(&headers),
    };
    let step = NewStep {
        policy_id: None,
        step_order,
        title: &title,
        trigger_status: &ticket.status,
        gated_statuses: &gated_statuses,
        on_approved_status: None,
        on_rejected_status: None,
        quorum_mode: req.quorum_mode.as_str(),
        required_count,
    };
    let id = insert_step(&mut tx, &ctx, &ticket, &step, &approvers).await?;
    notify_current_approvers(&mut tx, &ctx, &ticket, |step| step.id == id).await?;
    let approval = fetch_approval(&mut tx, id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, ApiOk(approval)))
}

/// Approve or reject an approval step as one of its approvers.
#[utoipa::path(
    post,
    path = "/api/v1/approvals/{id}/decide",
    operation_id = "approvals_decide",
    tag = "approvals",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Approval step UUID")),
    request_body = DecideApprovalRequest,
    responses(
        (status = 200, description = "Approval step after the vote", body = ApiResponse<TicketApprovalResponse>),
        (status = 400, description = "Rejection without a comment, or a comment that is too long", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "No such step among the caller's approvals", body = ErrorResponse),
        (status = 409, description = "The step is not waiting for the caller's vote", body = ErrorResponse),
    )
)]
pub async fn decide_approval(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(approval_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<DecideApprovalRequest>,
) -> Result<impl IntoResponse, ApiError> {
    record_vote(&state, operator, approval_id, &headers, req)
        .await
        .map(ApiOk)
}

/// Approve or reject an approval step as a requester who is one of its approvers.
#[utoipa::path(
    post,
    path = "/api/v1/portal/approvals/{id}/decide",
    operation_id = "portal_decide_approval",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Approval step UUID")),
    request_body = DecideApprovalRequest,
    responses(
        (status = 204, description = "Vote recorded"),
        (status = 400, description = "Rejection without a comment, or a comment that is too long", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "No such step among the caller's approvals", body = ErrorResponse),
        (status = 409, description = "The step is not waiting for the caller's vote", body = ErrorResponse),
    )
)]
pub async fn portal_decide_approval(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path(approval_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<DecideApprovalRequest>,
) -> Result<impl IntoResponse, ApiError> {
    record_vote(&state, requester, approval_id, &headers, req).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// List the approval steps assigned to the calling requester, newest first by default.
///
/// Fields: `id`, `status`, `decision`, `actionable`, `ticket_key`, `created_at`.
#[utoipa::path(
    get,
    path = "/api/v1/portal/approvals",
    operation_id = "portal_list_approvals",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "One page of the list", body = ApiResponse<Page<PortalApprovalItem>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
    )
)]
pub async fn list_my_approvals(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<PortalApprovalItem>>, ApiError> {
    let schema = TicketSchemaSnapshot::load(&state.pool, requester.tenant_id).await?;
    let columns = format!(
        "a.id, a.title, a.status, d.decision, d.comment, d.decided_at, {ACTIONABLE} AS actionable,
         a.created_at, t.ticket_key, t.ticket_type, t.title AS ticket_title,
         t.description AS ticket_description, t.status AS ticket_status,
         COALESCE(t.requester_name, r.display_name, t.requester_email) AS requester_name, t.details"
    );
    let page: Page<PortalApprovalRow> = fetch_page_with_max_limit(
        &state.pool,
        raw_query.as_deref(),
        MAX_TEXT_LIST_LIMIT,
        PORTAL_APPROVAL_LIST,
        "-created_at",
        &columns,
        |qb| {
            qb.push(
                " FROM ticket_approval_decisions d
                  JOIN ticket_approvals a ON a.id = d.approval_id
                  JOIN tickets t ON t.id = a.ticket_id
                  LEFT JOIN users r ON r.id = t.requester_id
                  WHERE d.approver_id = ",
            )
            .push_bind(requester.user_id);
            qb.push(" AND d.tenant_id = ")
                .push_bind(requester.tenant_id);
        },
    )
    .await?;
    page.try_map(|row| {
        let ticket_type = TicketType::parse(&row.ticket_type)?;
        Ok::<_, ApiError>(PortalApprovalItem {
            ticket_status_label: schema.status_label(ticket_type, &row.ticket_status),
            fields: schema
                .portal_detail_labels(ticket_type, &row.details)
                .into_iter()
                .map(|(label, value)| PortalApprovalField { label, value })
                .collect(),
            id: row.id,
            title: row.title,
            status: row.status,
            decision: row.decision,
            comment: row.comment,
            decided_at: row.decided_at,
            actionable: row.actionable,
            created_at: row.created_at,
            ticket_key: row.ticket_key,
            ticket_type: row.ticket_type,
            ticket_title: row.ticket_title,
            ticket_description: row.ticket_description,
            requester_name: row.requester_name,
        })
    })
    .map(ApiOk)
}

/// Cancel an approval step. Steps attached by a policy can be cancelled by admins only, and the
/// ticket then has to request approval again.
#[utoipa::path(
    post,
    path = "/api/v1/approvals/{id}/cancel",
    operation_id = "approvals_cancel",
    tag = "approvals",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Approval step UUID")),
    responses(
        (status = 200, description = "Cancelled approval step", body = ApiResponse<TicketApprovalResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required, or admin role for a policy's step", body = ErrorResponse),
        (status = 404, description = "Approval step not found", body = ErrorResponse),
        (status = 409, description = "The step is already cancelled, or its ticket is closed", body = ErrorResponse),
    )
)]
pub async fn cancel_approval(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(approval_id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, operator.tenant_id).await?;
    let (ticket, step) = lock_managed_step(&mut tx, &schema, operator, approval_id).await?;
    let ctx = ApprovalContext {
        schema: &schema,
        config: &state.config,
        actor_id: operator.user_id,
        request_id: request_id(&headers),
    };
    cancel_step(&mut tx, &ctx, &ticket, &step, "cancelled by hand").await?;
    if step.pending() {
        advance(&mut tx, &ctx, &ticket, &step).await?;
    }
    let approval = fetch_approval(&mut tx, approval_id).await?;
    tx.commit().await?;
    Ok(ApiOk(approval))
}

/// Replace the approvers of a pending step, for example when one of them left. Admins only for
/// steps attached by a policy.
#[utoipa::path(
    put,
    path = "/api/v1/approvals/{id}/approvers",
    operation_id = "approvals_replace_approvers",
    tag = "approvals",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Approval step UUID")),
    request_body = ReplaceApproversRequest,
    responses(
        (status = 200, description = "Approval step with its new approvers", body = ApiResponse<TicketApprovalResponse>),
        (status = 400, description = "Unknown approvers, or fewer than the step needs", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required, or admin role for a policy's step", body = ErrorResponse),
        (status = 404, description = "Approval step not found", body = ErrorResponse),
        (status = 409, description = "The step is no longer pending", body = ErrorResponse),
    )
)]
pub async fn replace_approvers(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(approval_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<ReplaceApproversRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, operator.tenant_id).await?;
    let (ticket, step) = lock_managed_step(&mut tx, &schema, operator, approval_id).await?;
    if !step.pending() {
        return Err(ApiError::BusinessConflict(
            "this approval is no longer pending".to_string(),
        ));
    }
    validate_approver_ids(
        &mut tx,
        operator.tenant_id,
        &req.approver_user_ids,
        &req.approver_group_ids,
    )
    .await?;
    let approvers = expand_approvers(
        &mut tx,
        operator.tenant_id,
        &req.approver_user_ids,
        &req.approver_group_ids,
    )
    .await?;

    let before = approver_ids(&mut tx, approval_id).await?;
    sqlx::query(
        "DELETE FROM ticket_approval_decisions
         WHERE approval_id = $1 AND decision = 'pending' AND approver_id <> ALL($2)",
    )
    .bind(approval_id)
    .bind(&approvers)
    .execute(&mut *tx)
    .await?;
    insert_approvers(&mut tx, &ticket, approval_id, &approvers).await?;
    let after = approver_ids(&mut tx, approval_id).await?;
    let required = required_approvals(&step.quorum_mode, step.required_count, after.len());
    if after.is_empty() || after.len() > MAX_APPROVERS || required as usize > after.len() {
        return Err(ApiError::Validation(format!(
            "this approval needs {required}..={MAX_APPROVERS} active approvers"
        )));
    }
    sqlx::query(
        "UPDATE ticket_approvals SET required_count = $2, updated_at = NOW() WHERE id = $1",
    )
    .bind(approval_id)
    .bind(required)
    .execute(&mut *tx)
    .await?;

    let ctx = ApprovalContext {
        schema: &schema,
        config: &state.config,
        actor_id: operator.user_id,
        request_id: request_id(&headers),
    };
    log(
        &mut tx,
        &ctx,
        &ticket,
        "approval_approvers_changed",
        json!({
            "approval": { "before": step.title, "after": step.title },
            "approver_ids": { "before": before, "after": after },
        }),
    )
    .await?;
    // Asks the earlier approvers again too: a harmless reminder.
    notify_current_approvers(&mut tx, &ctx, &ticket, |s| s.id == approval_id).await?;
    resolve_step(&mut tx, &ctx, &ticket, &step, None).await?;
    let approval = fetch_approval(&mut tx, approval_id).await?;
    tx.commit().await?;
    Ok(ApiOk(approval))
}

/// Let an emergency change proceed without the approvals it needs.
#[utoipa::path(
    post,
    path = "/api/v1/tickets/{id}/approvals/override",
    operation_id = "tickets_override_approvals",
    tag = "approvals",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Ticket UUID")),
    request_body = OverrideApprovalsRequest,
    responses(
        (status = 204, description = "Approvals overridden"),
        (status = 400, description = "Missing reason, no approval to override, or not an open emergency change", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
    )
)]
pub async fn override_approvals(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(ticket_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<OverrideApprovalsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let invalid = |message: &str| Err(ApiError::Validation(message.to_string()));
    let Some(reason) = clean_comment(Some(&req.reason))? else {
        return invalid("reason must not be empty");
    };
    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, admin.tenant_id).await?;
    let ticket = ApprovalTicket::lock(&mut tx, admin.tenant_id, ticket_id).await?;
    let ticket_type = ticket.ticket_type()?;
    let details = ticket.details();
    if !is_emergency_change(ticket_type, &details)
        || schema.is_closed_status(ticket_type, &ticket.status)
    {
        return invalid("only open emergency change requests can skip approval");
    }
    let ctx = ApprovalContext {
        schema: &schema,
        config: &state.config,
        actor_id: admin.user_id,
        request_id: request_id(&headers),
    };

    // Policies that have not attached a step yet would block the ticket as well.
    let attached = live_steps(&mut tx, ticket_id).await?;
    for policy in matching_policies(&mut tx, admin.tenant_id, ticket_type, &details).await? {
        if attached.iter().any(|s| s.policy_id == Some(policy.id)) {
            continue;
        }
        let step = NewStep {
            policy_id: Some(policy.id),
            step_order: policy.step_order,
            title: &policy.name,
            trigger_status: &policy.trigger_status,
            gated_statuses: &policy.gated_statuses,
            on_approved_status: policy.on_approved_status.as_deref(),
            on_rejected_status: policy.on_rejected_status.as_deref(),
            quorum_mode: &policy.quorum_mode,
            required_count: policy.required_count,
        };
        insert_step(&mut tx, &ctx, &ticket, &step, &[]).await?;
    }

    let mut last: Option<LiveStep> = None;
    for step in live_steps(&mut tx, ticket_id).await? {
        if step.passed() {
            continue;
        }
        set_step_status(&mut tx, step.id, "overridden").await?;
        log(
            &mut tx,
            &ctx,
            &ticket,
            "approval_overridden",
            json!({
                "approval": { "before": step.title, "after": step.title },
                "approval_status": { "before": step.status, "after": "overridden" },
                "reason": { "before": null, "after": reason },
            }),
        )
        .await?;
        // Prefer a step of the ticket's current status: passing it can move the ticket.
        if step.trigger_status == ticket.status || last.is_none() {
            last = Some(step);
        }
    }
    let Some(last) = last else {
        return invalid("the ticket has no approval to override");
    };
    advance(&mut tx, &ctx, &ticket, &last).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn record_vote(
    state: &AppState,
    caller: TenantUser,
    approval_id: Uuid,
    headers: &HeaderMap,
    req: DecideApprovalRequest,
) -> Result<TicketApprovalResponse, ApiError> {
    let comment = clean_comment(req.comment.as_deref())?;
    let vote = match req.decision {
        ApprovalVote::Approve => Vote::Approve,
        ApprovalVote::Reject if comment.is_none() => {
            return Err(ApiError::Validation(
                "a comment is required to reject".to_string(),
            ))
        }
        ApprovalVote::Reject => Vote::Reject,
    };
    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, caller.tenant_id).await?;
    let ctx = ApprovalContext {
        schema: &schema,
        config: &state.config,
        actor_id: caller.user_id,
        request_id: request_id(headers),
    };
    decide(
        &mut tx,
        &ctx,
        caller.tenant_id,
        approval_id,
        vote,
        comment.as_deref(),
    )
    .await?;
    let approval = fetch_approval(&mut tx, approval_id).await?;
    tx.commit().await?;
    Ok(approval)
}

/// Lock the ticket of a live step the caller may manage.
async fn lock_managed_step(
    tx: &mut Transaction<'_, Postgres>,
    schema: &TicketSchemaSnapshot,
    caller: TenantUser,
    approval_id: Uuid,
) -> Result<(ApprovalTicket, LiveStep), ApiError> {
    let (ticket_id, from_policy): (Uuid, bool) = sqlx::query_as(
        "SELECT ticket_id, from_policy FROM ticket_approvals WHERE id = $1 AND tenant_id = $2",
    )
    .bind(approval_id)
    .bind(caller.tenant_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    if from_policy && caller.role != Role::Admin {
        return Err(ApiError::Forbidden);
    }
    let ticket = ApprovalTicket::lock(tx, caller.tenant_id, ticket_id).await?;
    if schema.is_closed_status(ticket.ticket_type()?, &ticket.status) {
        return Err(ApiError::BusinessConflict(
            "the ticket is closed".to_string(),
        ));
    }
    let step = live_steps(tx, ticket_id)
        .await?
        .into_iter()
        .find(|step| step.id == approval_id)
        .ok_or_else(|| {
            ApiError::BusinessConflict("this approval is already cancelled".to_string())
        })?;
    Ok((ticket, step))
}

async fn approver_ids(
    tx: &mut Transaction<'_, Postgres>,
    approval_id: Uuid,
) -> Result<Vec<Uuid>, ApiError> {
    Ok(sqlx::query_scalar(
        "SELECT approver_id FROM ticket_approval_decisions WHERE approval_id = $1 ORDER BY id",
    )
    .bind(approval_id)
    .fetch_all(&mut **tx)
    .await?)
}

async fn fetch_approval(
    tx: &mut Transaction<'_, Postgres>,
    approval_id: Uuid,
) -> Result<TicketApprovalResponse, ApiError> {
    Ok(sqlx::query_as(&format!(
        "SELECT {APPROVAL_COLUMNS} FROM ticket_approvals a WHERE a.id = $1"
    ))
    .bind(approval_id)
    .fetch_one(&mut **tx)
    .await?)
}

/// Trim a comment, treating a blank one as absent.
fn clean_comment(raw: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(comment) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if comment.chars().count() > MAX_COMMENT_CHARS {
        return Err(ApiError::Validation(format!(
            "the text must be at most {MAX_COMMENT_CHARS} characters"
        )));
    }
    Ok(Some(comment.to_string()))
}

fn request_id(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
