use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use uuid::Uuid;

use crate::approvals::{self, TicketState};
use crate::auth::OperatorUser;
use crate::error::{ApiError, ErrorResponse};
use crate::response::{ApiOk, ApiResponse};
use crate::schema::TicketSchemaSnapshot;
use crate::tickets::change::{ChangeContext, LockedTicket};
use crate::tickets::status::transition_status;
use crate::tickets::{TicketRecord, TICKET_COLUMNS};
use crate::AppState;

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
    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, operator.tenant_id).await?;

    let ticket = LockedTicket::lock(&mut tx, operator.tenant_id, ticket_id).await?;
    let ticket_type = ticket.ticket_type()?;
    if !schema.is_closed_status(ticket_type, &ticket.status) {
        return Err(ApiError::Validation(format!(
            "ticket is already in open status '{}'",
            ticket.status
        )));
    }

    let ctx = ChangeContext::new(&state, &schema, operator, &headers);
    let details = ticket.details();
    // Falls back to the initial status when approvals block the usual one.
    let plan = approvals::plan_patch(
        &mut tx,
        &ctx,
        ticket_id,
        ticket_type,
        TicketState {
            status: &ticket.status,
            details: &details,
        },
        TicketState {
            status: schema.reopen_target_status(ticket_type)?,
            details: &details,
        },
        false,
    )
    .await?;
    transition_status(&mut tx, &ctx, &ticket, &plan, None).await?;
    let reopened: TicketRecord = sqlx::query_as(&format!(
        "SELECT {TICKET_COLUMNS} FROM tickets WHERE id = $1"
    ))
    .bind(ticket_id)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(ApiOk(reopened))
}
