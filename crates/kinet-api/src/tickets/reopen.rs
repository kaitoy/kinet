use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::approvals::{self, ApprovalContext};
use crate::auth::OperatorUser;
use crate::domain::TicketType;
use crate::error::{ApiError, ErrorResponse};
use crate::notifications::emit::{
    emit_ticket_notifications, TicketNotificationChange, TicketNotificationContext,
};
use crate::response::{ApiOk, ApiResponse};
use crate::schema::TicketSchemaSnapshot;
use crate::tickets::{TicketRecord, TICKET_COLUMNS};
use crate::AppState;

#[derive(Debug, sqlx::FromRow)]
struct ReopenLockRow {
    ticket_type: String,
    status: String,
    is_archived: bool,
    details: Value,
}

/// Reopen a closed or archived ticket (in its initial status when approvals block the usual one), restoring it, its comments, and connected links to active sync.
#[utoipa::path(
    post,
    path = "/api/v1/tickets/{id}/reopen",
    operation_id = "tickets_reopen",
    tag = "tickets",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID")
    ),
    responses(
        (status = 200, description = "Reopened ticket record", body = ApiResponse<TicketRecord>),
        (status = 400, description = "Ticket is already in an open status", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
    )
)]
pub async fn handle_reopen(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(ticket_id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let request_id = headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, operator.tenant_id).await?;

    let row: ReopenLockRow = sqlx::query_as(
        "SELECT ticket_type, status, is_archived, details
         FROM tickets
         WHERE id = $1 AND tenant_id = $2
         FOR UPDATE",
    )
    .bind(ticket_id)
    .bind(operator.tenant_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;

    let ticket_type = TicketType::parse(&row.ticket_type)?;
    if !schema.is_closed_status(ticket_type, &row.status) {
        return Err(ApiError::Validation(format!(
            "ticket is already in open status '{}'",
            row.status
        )));
    }

    let mut target_status = schema.reopen_target_status(ticket_type)?;
    let blocked = approvals::gate_error(
        &mut tx,
        &schema,
        operator.tenant_id,
        ticket_id,
        ticket_type,
        row.details.as_object().unwrap_or(&Map::new()),
        Some(&row.status),
        target_status,
    )
    .await?;
    if blocked.is_some() {
        target_status = schema.default_initial_status(ticket_type)?;
    }
    let update_sql = format!(
        "UPDATE tickets
         SET status = $2,
             closed_at = NULL,
             is_archived = FALSE,
             version = version + 1,
             updated_at = NOW()
         WHERE id = $1
         RETURNING {TICKET_COLUMNS}"
    );
    let updated_ticket: TicketRecord = sqlx::query_as(&update_sql)
        .bind(ticket_id)
        .bind(target_status)
        .fetch_one(&mut *tx)
        .await?;

    crate::tickets::unarchive_ticket_relations(&mut tx, ticket_id).await?;

    let mut diffs = Map::new();
    diffs.insert(
        "status".to_string(),
        json!({ "before": row.status, "after": target_status }),
    );
    if row.is_archived {
        diffs.insert(
            "is_archived".to_string(),
            json!({ "before": true, "after": false }),
        );
    }

    crate::tickets::insert_ticket_audit_log(
        &mut tx,
        ticket_id,
        operator.user_id,
        "reopened",
        &Value::Object(diffs),
        request_id.as_deref(),
    )
    .await?;

    emit_ticket_notifications(
        &mut tx,
        &schema,
        &TicketNotificationContext {
            ticket_id,
            tenant_id: operator.tenant_id,
            ticket_key: &updated_ticket.ticket_key,
            ticket_type,
            title: &updated_ticket.title,
            description: &updated_ticket.description,
            actor_id: operator.user_id,
            current_assignee_id: updated_ticket.assignee_id,
            current_assignee_group_id: updated_ticket.assignee_group_id,
            current_requester_id: updated_ticket.requester_id,
            app_base_url: state.config.app_base_url.as_deref(),
            email_config: &state.config.email_worker,
            max_recipients_per_event: state.config.notification_max_recipients_per_event,
        },
        &TicketNotificationChange {
            ticket_created: false,
            newly_assigned_user_id: None,
            newly_assigned_group_id: None,
            comment_added: None,
            priority_escalated: None,
            status_changed: Some((&row.status, target_status)),
        },
    )
    .await?;

    let ctx = ApprovalContext {
        schema: &schema,
        config: &state.config,
        actor_id: operator.user_id,
        request_id: request_id.as_deref(),
    };
    approvals::after_status_write(&mut tx, &ctx, operator.tenant_id, ticket_id, true, false)
        .await?;

    tx.commit().await?;

    Ok(ApiOk(updated_ticket))
}
