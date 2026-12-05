pub mod archive_job;
pub mod reopen;
pub mod search;

use axum::routing::{get, post};
use axum::Router;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::AppState;

pub use archive_job::{run_archive_sweep, spawn_archive_scheduler, ArchiveStats};

pub(crate) const TICKET_COLUMNS: &str = "
    id, ticket_key, ticket_type, title, description, status, priority,
    requester_id, requester_email, requester_name, assignee_id,
    details, version, is_archived, created_at, updated_at, closed_at
";

/// Full ticket record returned by operator search, detail, and reopen endpoints.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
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
    pub details: Value,
    pub version: i32,
    pub is_archived: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
}

/// Build the router for operator on-demand ticket search, detail, audit logs, and reopen endpoints.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/tickets/search", get(search::search_tickets))
        .route("/api/v1/tickets/{id}", get(search::get_ticket_detail))
        .route(
            "/api/v1/tickets/{id}/audit-logs",
            get(search::get_ticket_audit_logs),
        )
        .route("/api/v1/tickets/{id}/reopen", post(reopen::handle_reopen))
}
