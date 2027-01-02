//! REST endpoints that create, update and comment on tickets one at a time, mainly for scripts.
//!
//! They go through the same code as the workbench's synced edits ([`apply_ops`]), so validation,
//! approval gates, audit logs and notifications are the same.

use axum::extract::{FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::api_keys::WriteOnlyKey;
use crate::auth::{OperatorUser, TenantUser};
use crate::domain::{CommentVisibility, TicketType};
use crate::error::{ApiError, ErrorResponse};
use crate::queues::present;
use crate::response::{request_id, ApiOk, ApiResponse};
use crate::sync::upload::{apply_ops, CrudOp};
use crate::tickets::search::{TicketCommentItem, COMMENT_COLUMNS};
use crate::tickets::{fetch_ticket, TicketRecord};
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
    #[serde(default)]
    pub description: Option<String>,
    /// Status key; defaults to the initial status of the ticket type.
    #[serde(default)]
    pub status: Option<String>,
    /// Priority key; defaults to the tenant's default.
    #[serde(default)]
    pub priority: Option<String>,
    /// User the ticket is for. Without it and `requester_email`, the caller.
    #[serde(default)]
    pub requester_id: Option<Uuid>,
    /// Email of the person the ticket is for; they need not have an account.
    #[serde(default)]
    pub requester_email: Option<String>,
    /// Name of that person; only together with `requester_id` or `requester_email`.
    #[serde(default)]
    pub requester_name: Option<String>,
    /// Assigned user.
    #[serde(default)]
    pub assignee_id: Option<Uuid>,
    /// Assigned user group.
    #[serde(default)]
    pub assignee_group_id: Option<Uuid>,
    /// Custom fields by field key.
    #[serde(default)]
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// New description; an empty string clears it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// New status key. Moving to a closed status closes the ticket, and moving back reopens it. The
    /// ticket may end up in another status when an approval is required.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// New priority key.
    #[serde(skip_serializing_if = "Option::is_none")]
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
    #[serde(skip_serializing_if = "Option::is_none")]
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

/// What a caller who may not read tickets learns about one they created or changed.
#[derive(Debug, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TicketReceipt {
    /// Ticket UUID.
    pub id: Uuid,
    /// Readable key, such as `INC-42`.
    pub ticket_key: String,
    /// Version after the change, for `expected_version`.
    pub version: i32,
}

/// A created or changed ticket: a receipt for API keys without the `tickets:read` scope, the whole
/// ticket for everyone else.
#[derive(Debug, Serialize, ToSchema)]
#[serde(untagged)]
pub enum WrittenTicket {
    /// The whole ticket.
    Ticket(Box<TicketRecord>),
    /// Only what identifies the ticket.
    Receipt(TicketReceipt),
}

/// Extractor for an [`OperatorUser`] who changes a ticket and gets it back.
#[derive(Debug, Clone, Copy)]
pub struct TicketWriter {
    /// The caller.
    pub user: TenantUser,
    may_read: bool,
}

impl TicketWriter {
    /// The ticket as this caller may see it.
    pub(crate) fn view(&self, ticket: TicketRecord) -> WrittenTicket {
        if self.may_read {
            WrittenTicket::Ticket(Box::new(ticket))
        } else {
            WrittenTicket::Receipt(TicketReceipt {
                id: ticket.id,
                ticket_key: ticket.ticket_key,
                version: ticket.version,
            })
        }
    }
}

impl FromRequestParts<AppState> for TicketWriter {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let OperatorUser(user) = OperatorUser::from_request_parts(parts, state).await?;
        Ok(Self {
            user,
            may_read: parts.extensions.get::<WriteOnlyKey>().is_none(),
        })
    }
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
pub(crate) fn put_op(table: &str, id: Uuid, data: &impl Serialize) -> Result<CrudOp, ApiError> {
    Ok(CrudOp {
        op: "PUT".to_string(),
        table: table.to_string(),
        id,
        data: Some(op_data(data)?),
        previous: None,
        expected_version: None,
    })
}

/// Build the operation that changes a ticket which is at `version`.
pub(crate) fn edit_op(ticket_id: Uuid, version: i32, data: Map<String, Value>) -> CrudOp {
    CrudOp {
        op: "PATCH".to_string(),
        table: "tickets".to_string(),
        id: ticket_id,
        data: Some(data),
        previous: None,
        expected_version: Some(version),
    }
}

/// Build the operation that adds a new comment to a ticket.
pub(crate) fn comment_op(
    ticket_id: Uuid,
    visibility: CommentVisibility,
    body: &str,
) -> Result<CrudOp, ApiError> {
    let data = json!({ "ticket_id": ticket_id, "visibility": visibility, "body": body });
    put_op("ticket_comments", Uuid::now_v7(), &data)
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
        (status = 201, description = "Created ticket", body = ApiResponse<WrittenTicket>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role or the tickets:write scope required", body = ErrorResponse),
        (status = 404, description = "Referenced user or group not found", body = ErrorResponse),
        (status = 409, description = "The status needs approval, or the ticket limit is reached", body = ErrorResponse),
    )
)]
pub async fn create_ticket(
    State(state): State<AppState>,
    writer: TicketWriter,
    headers: HeaderMap,
    Json(mut req): Json<CreateTicketRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let caller = writer.user;
    if req.requester_id.is_none() && req.requester_email.is_none() {
        if req.requester_name.is_some() {
            return Err(ApiError::Validation(
                "requester_name needs requester_id or requester_email".to_string(),
            ));
        }
        req.requester_id = Some(caller.user_id);
    }
    let id = Uuid::now_v7();
    let op = put_op("tickets", id, &req)?;

    let mut tx = state.pool.begin().await?;
    apply_ops(&mut tx, &state.config, caller, request_id(&headers), &[op]).await?;
    let ticket = fetch_ticket(&mut *tx, caller.tenant_id, id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, ApiOk(writer.view(ticket))))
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
        (status = 200, description = "Updated ticket", body = ApiResponse<WrittenTicket>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role or the tickets:write scope required", body = ErrorResponse),
        (status = 404, description = "Ticket, or a referenced user or group, not found", body = ErrorResponse),
        (status = 409, description = "The ticket changed since expected_version, or the status needs approval", body = ErrorResponse),
    )
)]
pub async fn update_ticket(
    State(state): State<AppState>,
    writer: TicketWriter,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<UpdateTicketRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let caller = writer.user;
    let data = op_data(&req)?;
    if data.is_empty() {
        return Err(ApiError::Validation(
            "at least one field must be provided".to_string(),
        ));
    }

    let mut tx = state.pool.begin().await?;
    // Locking the row makes "the current version" still current when the update is applied.
    let version: i32 = sqlx::query_scalar(
        "SELECT version FROM tickets WHERE id = $1 AND tenant_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(caller.tenant_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    // `apply_ops` would merge an older version where it can, as it does for the workbench.
    if req
        .expected_version
        .is_some_and(|expected| expected != version)
    {
        return Err(ApiError::BusinessConflict(format!(
            "the ticket changed since expected_version; it is now at version {version}"
        )));
    }
    let op = edit_op(id, version, data);
    apply_ops(&mut tx, &state.config, caller, request_id(&headers), &[op]).await?;
    let ticket = fetch_ticket(&mut *tx, caller.tenant_id, id).await?;
    tx.commit().await?;
    Ok(ApiOk(writer.view(ticket)))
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
    let op = comment_op(ticket_id, req.visibility, &req.body)?;
    let id = op.id;

    let mut tx = state.pool.begin().await?;
    apply_ops(&mut tx, &state.config, caller, request_id(&headers), &[op]).await?;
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
