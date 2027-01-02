pub mod archive_job;
pub(crate) mod change;
pub mod reopen;
pub mod search;
pub(crate) mod status;
/// Operator ticket field and linked-ticket suggestions backed by the Decision API.
pub mod suggestions;
pub(crate) mod watchers;
/// REST endpoints with which scripts create, update and comment on tickets.
pub mod write;

use axum::routing::{get, post};
use axum::Router;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::automation::{AutomationTrigger, QUEUE_EVENT_SQL};
use crate::domain::ticket::TicketType;
use crate::error::ApiError;
use crate::AppState;

pub use archive_job::{run_archive_sweep, spawn_archive_scheduler, ArchiveStats};

/// Maximum characters preserved for any string field stored inside `ticket_audit_logs.diffs`.
pub const MAX_AUDIT_DIFF_TEXT_CHARS: usize = 2_000;

/// Maximum characters returned for `description` in paginated ticket list responses.
pub const TICKET_LIST_DESCRIPTION_EXCERPT_CHARS: usize = 300;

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

/// Fetch one ticket, archived or not; `404` unless `tenant_id` has it.
pub(crate) async fn fetch_ticket(
    executor: impl sqlx::PgExecutor<'_>,
    tenant_id: Uuid,
    id: Uuid,
) -> Result<TicketRecord, ApiError> {
    sqlx::query_as(&format!(
        "SELECT {TICKET_COLUMNS} FROM tickets WHERE id = $1 AND tenant_id = $2"
    ))
    .bind(id)
    .bind(tenant_id)
    .fetch_optional(executor)
    .await?
    .ok_or(ApiError::NotFound)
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

/// Un-archive a ticket's comments, attachments, watchers, approvals, alert, and connected links inside an active transaction.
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
         ),
         approvals AS (
             UPDATE ticket_approvals
             SET is_archived = FALSE
             WHERE ticket_id = $1 AND is_archived = TRUE
         ),
         decisions AS (
             UPDATE ticket_approval_decisions
             SET is_archived = FALSE
             WHERE approval_id IN (SELECT id FROM ticket_approvals WHERE ticket_id = $1)
               AND is_archived = TRUE
         ),
         external_refs AS (
             UPDATE ticket_external_refs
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

/// Acquire the per-tenant ticket quota transaction advisory lock so concurrent creates cannot
/// race past `TENANT_MAX_TICKETS` and lock ordering with `ticket_counters` stays consistent.
pub(crate) async fn lock_tenant_ticket_quota(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('tickets:quota:' || $1::text, 0))")
        .bind(tenant_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Enforce the per-tenant maximum ticket count inside an active transaction.
pub(crate) async fn enforce_tenant_ticket_quota(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant_id: Uuid,
    max_tickets: i64,
) -> Result<(), ApiError> {
    lock_tenant_ticket_quota(tx, tenant_id).await?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tickets WHERE tenant_id = $1")
        .bind(tenant_id)
        .fetch_one(&mut **tx)
        .await?;
    if count >= max_tickets {
        return Err(ApiError::BusinessConflict(format!(
            "tenant ticket limit ({max_tickets}) reached"
        )));
    }
    Ok(())
}

/// Enforce the per-ticket maximum comment count inside an active transaction.
///
/// This locks the ticket row, like edits do, and not something of its own: the order of two locks
/// would depend on whether an edit or a comment comes first in a transaction.
pub(crate) async fn enforce_ticket_comment_quota(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant_id: Uuid,
    ticket_id: Uuid,
    max_comments: i64,
) -> Result<(), ApiError> {
    sqlx::query("SELECT 1 FROM tickets WHERE id = $1 AND tenant_id = $2 FOR NO KEY UPDATE")
        .bind(ticket_id)
        .bind(tenant_id)
        .execute(&mut **tx)
        .await?;
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticket_comments WHERE tenant_id = $1 AND ticket_id = $2",
    )
    .bind(tenant_id)
    .bind(ticket_id)
    .fetch_one(&mut **tx)
    .await?;
    if count >= max_comments {
        return Err(ApiError::BusinessConflict(format!(
            "ticket comment limit ({max_comments}) reached"
        )));
    }
    Ok(())
}

/// Shorten a long text to an excerpt for `ticket_audit_logs` and similar logs.
pub(crate) fn truncate_audit_text(raw: &str) -> String {
    let mut chars = raw.chars();
    let mut excerpt: String = chars.by_ref().take(MAX_AUDIT_DIFF_TEXT_CHARS).collect();
    if chars.next().is_some() {
        excerpt.push('…');
    }
    excerpt
}

/// Recursively truncate long string values inside an audit diff JSON tree so repeated edits to
/// large text fields cannot amplify storage or response sizes in `ticket_audit_logs`.
pub fn truncate_audit_diffs(diffs: &Value) -> Value {
    match diffs {
        Value::String(raw) => Value::String(truncate_audit_text(raw)),
        Value::Array(items) => Value::Array(items.iter().map(truncate_audit_diffs).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), truncate_audit_diffs(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Append one immutable `ticket_audit_logs` row inside an active transaction, bounding long
/// text excerpts inside `diffs`, and queue the change if automation rules react to it.
pub(crate) async fn insert_ticket_audit_log(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ticket_id: Uuid,
    actor_id: Uuid,
    action: &str,
    diffs: &Value,
    request_id: Option<&str>,
) -> Result<(), sqlx::Error> {
    let bounded_diffs = truncate_audit_diffs(diffs);
    sqlx::query(&format!(
        "WITH origin AS (
             SELECT NULLIF(current_setting('kinet.automation', TRUE), '')::jsonb AS value
         ),
         audit AS (
             INSERT INTO ticket_audit_logs (id, ticket_id, actor_id, action, diffs, request_id,
                                            tenant_id, automation_rule_id, automation_rule_name)
             SELECT $1, $2, $3, $4, $5, $6, (SELECT tenant_id FROM tickets WHERE id = $2),
                    r.id, r.name
             FROM origin
             LEFT JOIN automation_rules r ON r.id = (origin.value ->> 'rule_id')::uuid
             RETURNING id, tenant_id
         )
         {QUEUE_EVENT_SQL}"
    ))
    .bind(Uuid::now_v7())
    .bind(ticket_id)
    .bind(actor_id)
    .bind(action)
    .bind(bounded_diffs)
    .bind(request_id)
    .bind(AutomationTrigger::of_audit_action(action))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Build the router for operator on-demand ticket search, detail, audit logs, reopen, and suggestions endpoints.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/tickets", post(write::create_ticket))
        .route("/api/v1/tickets/search", get(search::search_tickets))
        .route(
            "/api/v1/tickets/resolve-names",
            post(search::resolve_ticket_names),
        )
        .route(
            "/api/v1/tickets/{id}",
            get(search::get_ticket_detail).patch(write::update_ticket),
        )
        .route(
            "/api/v1/tickets/{id}/comments",
            get(search::list_ticket_comments).post(write::create_ticket_comment),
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn truncate_audit_diffs_bounds_nested_strings_on_char_boundaries() {
        let long_text = "あ".repeat(MAX_AUDIT_DIFF_TEXT_CHARS + 50);
        let input = json!({
            "description": {
                "before": "short",
                "after": long_text
            },
            "details": {
                "before": null,
                "after": {
                    "notes": long_text
                }
            },
            "version": 3
        });

        let truncated = truncate_audit_diffs(&input);
        assert_eq!(truncated["description"]["before"], "short");
        let after_desc = truncated["description"]["after"].as_str().unwrap();
        assert_eq!(after_desc.chars().count(), MAX_AUDIT_DIFF_TEXT_CHARS + 1);
        assert!(after_desc.ends_with('…'));
        let after_notes = truncated["details"]["after"]["notes"].as_str().unwrap();
        assert_eq!(after_notes.chars().count(), MAX_AUDIT_DIFF_TEXT_CHARS + 1);
        assert_eq!(truncated["version"], 3);
    }
}
