use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Postgres, QueryBuilder};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::OperatorUser;
use crate::domain::TicketType;
use crate::error::{ApiError, ErrorResponse};
use crate::schema::TicketSchemaSnapshot;
use crate::tickets::{TicketRecord, TICKET_COLUMNS};
use crate::AppState;

/// Query parameters for `GET /api/v1/tickets/search`.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TicketSearchParams {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub ticket_type: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub priority: Option<String>,
    #[serde(default)]
    pub assignee_id: Option<String>,
    #[serde(default)]
    pub include_archived: Option<String>,
    #[serde(default)]
    pub limit: Option<String>,
    #[serde(default)]
    pub offset: Option<String>,
}

/// Paginated search response returned by `GET /api/v1/tickets/search`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TicketSearchResponse {
    pub items: Vec<TicketRecord>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

/// Comment record returned inside `GET /api/v1/tickets/{id}`.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct TicketCommentItem {
    pub id: Uuid,
    pub ticket_id: Uuid,
    pub author_id: Uuid,
    pub author_display_name: String,
    pub visibility: String,
    pub body: String,
    pub is_archived: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Link record (outgoing or incoming) enriched with peer ticket summary for `GET /api/v1/tickets/{id}`.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct TicketLinkItem {
    pub id: Uuid,
    pub source_ticket_id: Uuid,
    pub target_ticket_id: Uuid,
    pub link_type: String,
    pub created_by: Uuid,
    pub is_archived: bool,
    pub created_at: DateTime<Utc>,
    pub direction: String,
    pub peer_ticket_id: Uuid,
    pub peer_ticket_key: String,
    pub peer_title: String,
    pub peer_ticket_type: String,
    pub peer_status: String,
}

/// Full operator ticket detail response including archived records, comments, and links.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TicketDetailResponse {
    pub ticket: TicketRecord,
    pub comments: Vec<TicketCommentItem>,
    pub links: Vec<TicketLinkItem>,
}

/// Audit log entry enriched with actor display name for `GET /api/v1/tickets/{id}/audit-logs`.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct AuditLogItem {
    pub id: Uuid,
    pub ticket_id: Uuid,
    pub actor_id: Uuid,
    pub actor_display_name: String,
    pub action: String,
    #[schema(value_type = Object)]
    pub diffs: Value,
    pub request_id: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Audit log list response for `GET /api/v1/tickets/{id}/audit-logs`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AuditLogsResponse {
    pub items: Vec<AuditLogItem>,
}

struct ParsedSearchFilters {
    q_pattern: Option<String>,
    ticket_type: Option<TicketType>,
    status: Option<String>,
    priority: Option<String>,
    assignee_id: Option<Uuid>,
    include_archived: bool,
    limit: i64,
    offset: i64,
}

/// Search across all active and archived tickets using `pg_trgm` `ILIKE` matching and filters.
#[utoipa::path(
    get,
    path = "/api/v1/tickets/search",
    operation_id = "tickets_search",
    tag = "tickets",
    security(("bearer_auth" = [])),
    params(TicketSearchParams),
    responses(
        (status = 200, description = "Paginated matching tickets", body = TicketSearchResponse),
        (status = 400, description = "Invalid filter parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
    )
)]
pub async fn search_tickets(
    State(state): State<AppState>,
    _operator: OperatorUser,
    Query(params): Query<TicketSearchParams>,
) -> Result<impl IntoResponse, ApiError> {
    let schema = TicketSchemaSnapshot::load(&state.pool).await?;
    let filters = parse_search_filters(&params, &schema)?;

    let mut count_qb = QueryBuilder::<Postgres>::new("SELECT COUNT(*) FROM tickets");
    apply_search_filters(&mut count_qb, &filters);
    let total: i64 = count_qb.build_query_scalar().fetch_one(&state.pool).await?;

    let mut select_qb =
        QueryBuilder::<Postgres>::new(format!("SELECT {TICKET_COLUMNS} FROM tickets"));
    apply_search_filters(&mut select_qb, &filters);
    select_qb.push(" ORDER BY updated_at DESC, id DESC LIMIT ");
    select_qb.push_bind(filters.limit);
    select_qb.push(" OFFSET ");
    select_qb.push_bind(filters.offset);

    let items: Vec<TicketRecord> = select_qb.build_query_as().fetch_all(&state.pool).await?;

    Ok((
        StatusCode::OK,
        Json(TicketSearchResponse {
            items,
            total,
            limit: filters.limit,
            offset: filters.offset,
        }),
    ))
}

/// Fetch full ticket detail (including archived tickets), ordered comments, and bidirectional links.
#[utoipa::path(
    get,
    path = "/api/v1/tickets/{id}",
    operation_id = "tickets_get_detail",
    tag = "tickets",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID")
    ),
    responses(
        (status = 200, description = "Full ticket detail including comments and links", body = TicketDetailResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
    )
)]
pub async fn get_ticket_detail(
    State(state): State<AppState>,
    _operator: OperatorUser,
    Path(ticket_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let ticket_sql = format!("SELECT {TICKET_COLUMNS} FROM tickets WHERE id = $1");
    let ticket: TicketRecord = sqlx::query_as(&ticket_sql)
        .bind(ticket_id)
        .fetch_optional(&state.pool)
        .await?
        .ok_or(ApiError::NotFound)?;

    let comments: Vec<TicketCommentItem> = sqlx::query_as(
        "SELECT
             c.id,
             c.ticket_id,
             c.author_id,
             u.display_name AS author_display_name,
             c.visibility,
             c.body,
             c.is_archived,
             c.created_at,
             c.updated_at
         FROM ticket_comments c
         JOIN users u ON u.id = c.author_id
         WHERE c.ticket_id = $1
         ORDER BY c.created_at ASC, c.id ASC",
    )
    .bind(ticket_id)
    .fetch_all(&state.pool)
    .await?;

    let links: Vec<TicketLinkItem> = sqlx::query_as(
        "SELECT
             l.id,
             l.source_ticket_id,
             l.target_ticket_id,
             l.link_type,
             l.created_by,
             l.is_archived,
             l.created_at,
             CASE WHEN l.source_ticket_id = $1 THEN 'outgoing' ELSE 'incoming' END AS direction,
             peer.id AS peer_ticket_id,
             peer.ticket_key AS peer_ticket_key,
             peer.title AS peer_title,
             peer.ticket_type AS peer_ticket_type,
             peer.status AS peer_status
         FROM ticket_links l
         JOIN tickets peer
           ON peer.id = CASE
               WHEN l.source_ticket_id = $1 THEN l.target_ticket_id
               ELSE l.source_ticket_id
           END
         WHERE l.source_ticket_id = $1 OR l.target_ticket_id = $1
         ORDER BY l.created_at ASC, l.id ASC",
    )
    .bind(ticket_id)
    .fetch_all(&state.pool)
    .await?;

    Ok((
        StatusCode::OK,
        Json(TicketDetailResponse {
            ticket,
            comments,
            links,
        }),
    ))
}

/// Fetch immutable audit history for a ticket ordered newest-first with actor display names.
#[utoipa::path(
    get,
    path = "/api/v1/tickets/{id}/audit-logs",
    operation_id = "tickets_get_audit_logs",
    tag = "tickets",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID")
    ),
    responses(
        (status = 200, description = "Ordered ticket audit history", body = AuditLogsResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
    )
)]
pub async fn get_ticket_audit_logs(
    State(state): State<AppState>,
    _operator: OperatorUser,
    Path(ticket_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tickets WHERE id = $1)")
        .bind(ticket_id)
        .fetch_one(&state.pool)
        .await?;
    if !exists {
        return Err(ApiError::NotFound);
    }

    let items: Vec<AuditLogItem> = sqlx::query_as(
        "SELECT
             a.id,
             a.ticket_id,
             a.actor_id,
             u.display_name AS actor_display_name,
             a.action,
             a.diffs,
             a.request_id,
             a.created_at
         FROM ticket_audit_logs a
         JOIN users u ON u.id = a.actor_id
         WHERE a.ticket_id = $1
         ORDER BY a.created_at DESC, a.id DESC",
    )
    .bind(ticket_id)
    .fetch_all(&state.pool)
    .await?;

    Ok((StatusCode::OK, Json(AuditLogsResponse { items })))
}

/// Escape PostgreSQL `ILIKE` special characters (`\`, `%`, `_`) and wrap in `%...%`.
pub fn escape_ilike_pattern(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len() + 4);
    escaped.push('%');
    for ch in raw.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped.push('%');
    escaped
}

fn parse_search_filters(
    params: &TicketSearchParams,
    schema: &TicketSchemaSnapshot,
) -> Result<ParsedSearchFilters, ApiError> {
    let q_pattern = normalize_optional_text(params.q.as_deref()).map(escape_ilike_pattern);
    let ticket_type = normalize_optional_text(params.ticket_type.as_deref())
        .map(TicketType::parse)
        .transpose()?;
    let status = normalize_optional_text(params.status.as_deref()).map(ToString::to_string);
    let priority = match normalize_optional_text(params.priority.as_deref()) {
        Some(raw) => {
            if schema.is_known_priority(raw) {
                Some(raw.to_string())
            } else {
                return Err(ApiError::Validation(format!("invalid priority: {raw}")));
            }
        }
        None => None,
    };
    let assignee_id =
        match normalize_optional_text(params.assignee_id.as_deref()) {
            Some(raw) => Some(Uuid::parse_str(raw).map_err(|_| {
                ApiError::Validation("assignee_id must be a valid UUID".to_string())
            })?),
            None => None,
        };
    let include_archived = match normalize_optional_text(params.include_archived.as_deref()) {
        None => true,
        Some(raw) if raw.eq_ignore_ascii_case("true") || raw == "1" => true,
        Some(raw) if raw.eq_ignore_ascii_case("false") || raw == "0" => false,
        Some(raw) => {
            return Err(ApiError::Validation(format!(
                "invalid include_archived value '{raw}'"
            )));
        }
    };
    let limit = match normalize_optional_text(params.limit.as_deref()) {
        None => 50,
        Some(raw) => raw
            .parse::<i64>()
            .map_err(|_| ApiError::Validation("limit must be an integer".to_string()))?
            .clamp(1, 100),
    };
    let offset = match normalize_optional_text(params.offset.as_deref()) {
        None => 0,
        Some(raw) => raw
            .parse::<i64>()
            .map_err(|_| ApiError::Validation("offset must be an integer".to_string()))?
            .max(0),
    };

    Ok(ParsedSearchFilters {
        q_pattern,
        ticket_type,
        status,
        priority,
        assignee_id,
        include_archived,
        limit,
        offset,
    })
}

fn apply_search_filters<'a>(qb: &mut QueryBuilder<'a, Postgres>, filters: &'a ParsedSearchFilters) {
    qb.push(" WHERE 1=1");

    if !filters.include_archived {
        qb.push(" AND is_archived = FALSE");
    }
    if let Some(tt) = filters.ticket_type {
        qb.push(" AND ticket_type = ");
        qb.push_bind(tt.as_str());
    }
    if let Some(ref status) = filters.status {
        qb.push(" AND status = ");
        qb.push_bind(status.as_str());
    }
    if let Some(ref priority) = filters.priority {
        qb.push(" AND priority = ");
        qb.push_bind(priority.as_str());
    }
    if let Some(assignee_id) = filters.assignee_id {
        qb.push(" AND assignee_id = ");
        qb.push_bind(assignee_id);
    }
    if let Some(ref pattern) = filters.q_pattern {
        qb.push(" AND (ticket_key ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\' OR title ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\' OR description ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\')");
    }
}

fn normalize_optional_text(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_ilike_wildcards_and_backslashes() {
        assert_eq!(escape_ilike_pattern("database"), "%database%");
        assert_eq!(escape_ilike_pattern("100%"), r"%100\%%");
        assert_eq!(escape_ilike_pattern("CPU_spike"), r"%CPU\_spike%");
        assert_eq!(escape_ilike_pattern(r"\var\log"), r"%\\var\\log%");
    }
}
