pub mod archive_job;
pub mod reopen;
pub mod search;
/// Operator ticket field and linked-ticket suggestions backed by the Decision API.
pub mod suggestions;
pub(crate) mod watchers;

use axum::routing::{get, post};
use axum::Router;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::domain::ticket::TicketType;
use crate::AppState;

pub use archive_job::{run_archive_sweep, spawn_archive_scheduler, ArchiveStats};

pub(crate) const TICKET_COLUMNS: &str = "
    id, ticket_key, ticket_type, title, description, status, priority,
    requester_id, requester_email, requester_name, assignee_id,
    assignee_group_id, details, version, is_archived, created_at, updated_at, closed_at
";

/// Full ticket record returned by operator search, detail, and reopen endpoints.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct TicketRecord {
    pub id: Uuid,
    pub ticket_key: String,
    pub ticket_type: String,
    pub title: String,
    pub description: String,
    pub status: String,
    pub priority: String,
    pub requester_id: Option<Uuid>,
    pub requester_email: Option<String>,
    pub requester_name: Option<String>,
    pub assignee_id: Option<Uuid>,
    pub assignee_group_id: Option<Uuid>,
    #[schema(value_type = Object)]
    pub details: Value,
    pub version: i32,
    pub is_archived: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
}

/// Take the next `ticket_key` of the tenant's own per-type numbering.
///
/// The counter row stays locked until the transaction ends, so a rollback leaves no gap.
pub(crate) async fn next_ticket_key(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant_id: Uuid,
    ticket_type: TicketType,
) -> Result<String, sqlx::Error> {
    let number: i64 = sqlx::query_scalar(
        "INSERT INTO ticket_counters AS c (tenant_id, ticket_type, last_number)
         VALUES ($1, $2, 1)
         ON CONFLICT (tenant_id, ticket_type) DO UPDATE SET last_number = c.last_number + 1
         RETURNING last_number",
    )
    .bind(tenant_id)
    .bind(ticket_type.as_str())
    .fetch_one(&mut **tx)
    .await?;
    Ok(format!("{}{number}", ticket_type.key_prefix()))
}

/// Lock the tenant's counters of the given ticket types, always in the same order.
///
/// A transaction that creates tickets of several types must call this before taking any other
/// row lock; otherwise two of them can take the counters in opposite orders and deadlock.
pub(crate) async fn lock_ticket_counters(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant_id: Uuid,
    ticket_types: &[TicketType],
) -> Result<(), sqlx::Error> {
    if ticket_types.is_empty() {
        return Ok(());
    }
    let types: Vec<&str> = ticket_types.iter().map(TicketType::as_str).collect();
    // Upsert rather than SELECT FOR UPDATE: a new tenant has no counter rows to lock yet.
    sqlx::query(
        "INSERT INTO ticket_counters AS c (tenant_id, ticket_type, last_number)
         SELECT $1, kind, 0 FROM (SELECT DISTINCT unnest($2::text[]) AS kind) kinds ORDER BY kind
         ON CONFLICT (tenant_id, ticket_type) DO UPDATE SET last_number = c.last_number",
    )
    .bind(tenant_id)
    .bind(&types)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Un-archive a ticket's comments, attachments, watchers, and connected links inside an active transaction.
pub(crate) async fn unarchive_ticket_relations(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ticket_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "WITH comments AS (
             UPDATE ticket_comments
             SET is_archived = FALSE
             WHERE ticket_id = $1 AND is_archived = TRUE
         ),
         attachments AS (
             UPDATE ticket_attachments
             SET is_archived = FALSE
             WHERE ticket_id = $1 AND is_archived = TRUE
         ),
         watchers AS (
             UPDATE ticket_watchers
             SET is_archived = FALSE
             WHERE ticket_id = $1 AND is_archived = TRUE
         )
         UPDATE ticket_links
         SET is_archived = FALSE
         WHERE (source_ticket_id = $1 OR target_ticket_id = $1) AND is_archived = TRUE",
    )
    .bind(ticket_id)
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// Append one immutable `ticket_audit_logs` row inside an active transaction.
pub(crate) async fn insert_ticket_audit_log(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ticket_id: Uuid,
    actor_id: Uuid,
    action: &str,
    diffs: &Value,
    request_id: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO ticket_audit_logs (id, ticket_id, actor_id, action, diffs, request_id, tenant_id)
         VALUES ($1, $2, $3, $4, $5, $6, (SELECT tenant_id FROM tickets WHERE id = $2))",
    )
    .bind(Uuid::now_v7())
    .bind(ticket_id)
    .bind(actor_id)
    .bind(action)
    .bind(diffs)
    .bind(request_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Build the router for operator on-demand ticket search, detail, audit logs, reopen, and suggestions endpoints.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/tickets/search", get(search::search_tickets))
        .route(
            "/api/v1/tickets/resolve-names",
            post(search::resolve_ticket_names),
        )
        .route("/api/v1/tickets/{id}", get(search::get_ticket_detail))
        .route(
            "/api/v1/tickets/{id}/comments",
            get(search::list_ticket_comments),
        )
        .route("/api/v1/tickets/{id}/links", get(search::list_ticket_links))
        .route(
            "/api/v1/tickets/{id}/watchers",
            get(search::list_ticket_watchers),
        )
        .route(
            "/api/v1/tickets/{id}/audit-logs",
            get(search::get_ticket_audit_logs),
        )
        .route("/api/v1/tickets/{id}/reopen", post(reopen::handle_reopen))
        .route(
            "/api/v1/tickets/{id}/suggestions",
            post(suggestions::suggest_ticket_fields),
        )
}
