//! REST endpoints that create, update and comment on tickets one at a time, mainly for scripts.
//!
//! They go through the same code as the workbench's synced edits ([`apply_ops`]), so validation,
//! approval gates, audit logs and notifications are the same.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::{Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{OperatorUser, TenantUser};
use crate::domain::{CommentVisibility, TicketType};
use crate::error::{ApiError, ErrorResponse};
use crate::queues::present;
use crate::response::{request_id, ApiOk, ApiResponse};
use crate::sync::upload::{apply_ops, CrudOp};
use crate::tickets::search::{TicketCommentItem, COMMENT_COLUMNS};
use crate::tickets::{TicketRecord, TICKET_COLUMNS};
use crate::AppState;

/// Request payload for `POST /api/v1/tickets`.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateTicketRequest {
    /// Ticket type, which cannot be changed later.
    pub ticket_type: TicketType,
    /// Title (trimmed, 1..=500 characters).
    pub title: String,
    /// Description; empty by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Status key; defaults to the initial status of the ticket type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Priority key; defaults to the tenant's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    /// User the ticket is for. Without it and `requester_email`, the caller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requester_id: Option<Uuid>,
    /// Email of the person the ticket is for; they need not have an account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requester_email: Option<String>,
    /// Name of that person; only together with `requester_id` or `requester_email`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requester_name: Option<String>,
    /// Assigned user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_id: Option<Uuid>,
    /// Assigned user group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_group_id: Option<Uuid>,
    /// Custom fields by field key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub details: Option<Map<String, Value>>,
}

/// Request payload for `PATCH /api/v1/tickets/{id}`. Fields that are left out keep their value.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateTicketRequest {
    /// `version` of the ticket when it was last read. If the ticket changed since, the update is
    /// refused with `409`. Without it, the update overwrites whatever is there.
    #[serde(default, skip_serializing)]
    pub expected_version: Option<i32>,
    /// New title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// New description; an empty string clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// New status key. Moving to a closed status closes the ticket, and moving back reopens it. The
    /// ticket may end up in another status when an approval is required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// New priority key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    /// New assigned user; `null` unassigns.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<Uuid>, nullable)]
    pub assignee_id: Option<Option<Uuid>>,
    /// New assigned group; `null` unassigns.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<Uuid>, nullable)]
    pub assignee_group_id: Option<Option<Uuid>>,
    /// Custom fields to change, by field key; `null` clears one. Others keep their value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub details: Option<Map<String, Value>>,
}

/// Request payload for `POST /api/v1/tickets/{id}/comments`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateTicketCommentRequest {
    /// Comment text (trimmed, 1..=20000 characters).
    pub body: String,
    /// `public` comments are shown to the requester; `internal` notes only to operators and admins.
    pub visibility: CommentVisibility,
}

/// The fields of a request as the `data` of a sync operation.
fn op_data(request: &impl Serialize) -> Result<Map<String, Value>, ApiError> {
    match serde_json::to_value(request) {
        Ok(Value::Object(data)) => Ok(data),
        other => Err(ApiError::Internal(anyhow::anyhow!(
            "request is not an object: {other:?}"
        ))),
    }
}

/// Build the operation that stores `data` as a new row.
pub(crate) fn put_op(table: &str, id: Uuid, data: Map<String, Value>) -> CrudOp {
    CrudOp {
        op: "PUT".to_string(),
        table: table.to_string(),
        id,
        data: Some(data),
        previous: None,
        expected_version: None,
    }
}

/// Name of the caller if it is a service account. Tickets it requests have to carry the name, since
/// the workbench does not sync service accounts.
pub(crate) async fn service_account_name(
    tx: &mut Transaction<'_, Postgres>,
    caller: TenantUser,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT display_name FROM users WHERE id = $1 AND role = 'service'")
        .bind(caller.user_id)
        .fetch_optional(&mut **tx)
        .await
}

async fn fetch_ticket(
    tx: &mut Transaction<'_, Postgres>,
    caller: TenantUser,
    id: Uuid,
) -> Result<TicketRecord, ApiError> {
    sqlx::query_as(&format!(
        "SELECT {TICKET_COLUMNS} FROM tickets WHERE id = $1 AND tenant_id = $2"
    ))
    .bind(id)
    .bind(caller.tenant_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound)
}

/// Create a ticket of any type.
#[utoipa::path(
    post,
    path = "/api/v1/tickets",
    operation_id = "tickets_create",
    tag = "tickets",
    security(("bearer_auth" = [])),
    request_body = CreateTicketRequest,
    responses(
        (status = 201, description = "Created ticket", body = ApiResponse<TicketRecord>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role or the tickets:write scope required", body = ErrorResponse),
        (status = 404, description = "Referenced user or group not found", body = ErrorResponse),
        (status = 409, description = "The status needs approval, or the ticket limit is reached", body = ErrorResponse),
    )
)]
pub async fn create_ticket(
    State(state): State<AppState>,
    OperatorUser(caller): OperatorUser,
    headers: HeaderMap,
    Json(mut req): Json<CreateTicketRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let mut tx = state.pool.begin().await?;
    if req.requester_id.is_none() && req.requester_email.is_none() {
        if req.requester_name.is_some() {
            return Err(ApiError::Validation(
                "requester_name needs requester_id or requester_email".to_string(),
            ));
        }
        req.requester_id = Some(caller.user_id);
        req.requester_name = service_account_name(&mut tx, caller).await?;
    }
    let id = Uuid::now_v7();
    let op = put_op("tickets", id, op_data(&req)?);

    apply_ops(&mut tx, &state.config, caller, request_id(&headers), &[op]).await?;
    let ticket = fetch_ticket(&mut tx, caller, id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, ApiOk(ticket)))
}

/// Update fields of a ticket.
#[utoipa::path(
    patch,
    path = "/api/v1/tickets/{id}",
    operation_id = "tickets_update",
    tag = "tickets",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Ticket UUID")),
    request_body = UpdateTicketRequest,
    responses(
        (status = 200, description = "Updated ticket", body = ApiResponse<TicketRecord>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role or the tickets:write scope required", body = ErrorResponse),
        (status = 404, description = "Ticket, or a referenced user or group, not found", body = ErrorResponse),
        (status = 409, description = "The ticket changed since expected_version, or the status needs approval", body = ErrorResponse),
    )
)]
pub async fn update_ticket(
    State(state): State<AppState>,
    OperatorUser(caller): OperatorUser,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<UpdateTicketRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let data = op_data(&req)?;
    if data.is_empty() {
        return Err(ApiError::Validation(
            "at least one field must be provided".to_string(),
        ));
    }

    let mut tx = state.pool.begin().await?;
    // Locking the row first makes "the current version" still current when the update is applied.
    let current_version: i32 = sqlx::query_scalar(
        "SELECT version FROM tickets WHERE id = $1 AND tenant_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(caller.tenant_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    let op = CrudOp {
        op: "PATCH".to_string(),
        table: "tickets".to_string(),
        id,
        data: Some(data),
        previous: None,
        expected_version: Some(req.expected_version.unwrap_or(current_version)),
    };
    apply_ops(&mut tx, &state.config, caller, request_id(&headers), &[op]).await?;
    let ticket = fetch_ticket(&mut tx, caller, id).await?;
    tx.commit().await?;
    Ok(ApiOk(ticket))
}

/// Add a comment to a ticket.
#[utoipa::path(
    post,
    path = "/api/v1/tickets/{id}/comments",
    operation_id = "tickets_create_comment",
    tag = "tickets",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Ticket UUID")),
    request_body = CreateTicketCommentRequest,
    responses(
        (status = 201, description = "Created comment", body = ApiResponse<TicketCommentItem>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role or the tickets:write scope required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
        (status = 409, description = "The comment limit of the ticket is reached", body = ErrorResponse),
    )
)]
pub async fn create_ticket_comment(
    State(state): State<AppState>,
    OperatorUser(caller): OperatorUser,
    Path(ticket_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<CreateTicketCommentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let id = Uuid::now_v7();
    let data = op_data(&json!({
        "ticket_id": ticket_id,
        "visibility": req.visibility,
        "body": req.body,
    }))?;

    let mut tx = state.pool.begin().await?;
    apply_ops(
        &mut tx,
        &state.config,
        caller,
        request_id(&headers),
        &[put_op("ticket_comments", id, data)],
    )
    .await?;
    let comment: TicketCommentItem = sqlx::query_as(&format!(
        "SELECT {COMMENT_COLUMNS} FROM ticket_comments c JOIN users u ON u.id = c.author_id
         WHERE c.id = $1"
    ))
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, ApiOk(comment)))
}
