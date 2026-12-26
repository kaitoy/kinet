use std::collections::HashSet;

use axum::extract::{Path, Query, RawQuery, State};
use axum::response::IntoResponse;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Postgres, QueryBuilder};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{OperatorReader, OperatorUser};
use crate::domain::TicketType;
use crate::error::{ApiError, ErrorResponse};
use crate::query::{
    parse_list_query, validate_resolve_ids, FilterOp, FilterSpec, ResolveIdsRequest, SortSpec,
};
use crate::response::{ApiOk, ApiResponse};
use crate::schema::{FieldKind, TicketSchemaSnapshot};
use crate::tickets::{TicketRecord, TICKET_COLUMNS};
use crate::AppState;

const QUALIFIED_TICKET_COLUMNS: &str = "
    t.id, t.ticket_key, t.ticket_type, t.title, t.description, t.status, t.priority,
    t.requester_id, t.requester_email, t.requester_name, t.assignee_id,
    t.assignee_group_id, t.details, t.version, t.is_archived, t.created_at, t.updated_at, t.closed_at
";

/// Query parameters for `GET /api/v1/tickets/search`.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TicketSearchParams {
    /// Global case-insensitive substring matched against `ticket_key`, `title`, and `description`.
    #[serde(default)]
    pub q: Option<String>,
    /// Case-insensitive substring filter for `ticket_key`.
    #[serde(default)]
    pub ticket_key: Option<String>,
    /// Case-insensitive substring filter for `title`.
    #[serde(default)]
    pub title: Option<String>,
    /// Case-insensitive substring filter matched against requester display name or email.
    #[serde(default)]
    pub requester: Option<String>,
    /// Optional ticket type filter.
    #[serde(default)]
    pub ticket_type: Option<String>,
    /// Optional status option key filter.
    #[serde(default)]
    pub status: Option<String>,
    /// Optional priority option key filter.
    #[serde(default)]
    pub priority: Option<String>,
    /// Optional assignee UUID filter, or `"unassigned"` to match tickets with no assignee.
    #[serde(default)]
    pub assignee_id: Option<String>,
    /// Optional assignee group UUID filter, or `"unassigned"` to match tickets with no assignee group.
    #[serde(default)]
    pub assignee_group_id: Option<String>,
    /// Optional JSON-encoded object mapping custom `details` field keys to filter values.
    #[serde(default)]
    pub detail_filters: Option<String>,
    /// Whether to include archived tickets (`true`/`false`, defaults to `true`).
    #[serde(default)]
    pub include_archived: Option<String>,
    /// Optional sort column (`ticket_key`, `ticket_type`, `title`, `status`, `priority`, `assignee`, `requester`, `is_archived`, `created_at`, `updated_at`, or `detail:<field_key>`).
    #[serde(default)]
    pub sort_by: Option<String>,
    /// Optional sort direction (`"asc"` or `"desc"`).
    #[serde(default)]
    pub sort_dir: Option<String>,
    /// Maximum number of records to return (`1..=100`, defaults to `50`).
    #[serde(default)]
    pub limit: Option<String>,
    /// Number of matching records to skip (`>= 0`, defaults to `0`).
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

/// Comment record returned inside `GET /api/v1/tickets/{id}` and portal ticket detail/comment responses.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct TicketCommentItem {
    pub id: Uuid,
    pub ticket_id: Uuid,
    pub author_id: Uuid,
    pub author_display_name: String,
    /// Persisted seed-avatar variant of the comment author (`"emblem"` or `"critter"`).
    pub author_avatar_style: String,
    /// Timestamp when the comment author's custom avatar image was last updated (`None` when unset).
    pub author_avatar_updated_at: Option<DateTime<Utc>>,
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

/// Full operator ticket detail response including archived records, comments, links, and attachments.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TicketDetailResponse {
    pub ticket: TicketRecord,
    pub comments: Vec<TicketCommentItem>,
    pub links: Vec<TicketLinkItem>,
    /// All attachment metadata (public and internal) for the ticket and its comments.
    pub attachments: Vec<crate::attachments::TicketAttachmentRecord>,
    /// Watchers and request participants, including archived rows.
    pub watchers: Vec<TicketWatcherItem>,
}

/// A `ticket_watchers` row: an operator watching the ticket (`watcher`) or an email address
/// it is shared with (`participant`).
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct TicketWatcherItem {
    pub id: Uuid,
    pub ticket_id: Uuid,
    /// The watching operator (`watcher` rows only).
    pub user_id: Option<Uuid>,
    /// The normalized email the ticket is shared with (`participant` rows only).
    pub email: Option<String>,
    /// `watcher` or `participant`.
    pub role: String,
    pub created_at: DateTime<Utc>,
}

/// Audit log entry enriched with actor display name and avatar style for `GET /api/v1/tickets/{id}/audit-logs`.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct AuditLogItem {
    pub id: Uuid,
    pub ticket_id: Uuid,
    pub actor_id: Uuid,
    pub actor_display_name: String,
    /// Persisted seed-avatar variant of the actor (`"emblem"` or `"critter"`).
    pub actor_avatar_style: String,
    /// Timestamp when the actor's custom avatar image was last updated (`None` when unset).
    pub actor_avatar_updated_at: Option<DateTime<Utc>>,
    pub action: String,
    #[schema(value_type = Object)]
    pub diffs: Value,
    pub request_id: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Query parameters for `GET /api/v1/tickets/{id}/audit-logs` modeled after `a2flow`.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TicketAuditLogsQuery {
    /// Page size (`1..=1000`, defaults to `20`).
    #[serde(default)]
    pub limit: Option<i64>,
    /// Number of matching records to skip (`>= 0`, defaults to `0`).
    #[serde(default)]
    pub offset: Option<i64>,
    /// Comma-separated sort fields (`id`, `actor_id`, `actor_display_name`, `action`, `request_id`, `created_at`); prefix `-` for descending (defaults to `-created_at`).
    #[serde(default)]
    pub s: Option<String>,
    /// Repeatable `field:op:value` filters (`op` in `eq`, `ne`, `lt`, `lte`, `gt`, `gte`, `like`, `in`).
    #[serde(default)]
    pub q: Option<Vec<String>>,
    /// Repeatable diff-field key presence filters (e.g. `status`, `details.severity`), combined with AND.
    #[serde(default)]
    pub field: Option<Vec<String>>,
}

/// Resolved ticket summary returned by `POST /api/v1/tickets/resolve-names`.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct ResolvedTicketName {
    /// Ticket UUID.
    pub id: Uuid,
    /// Human-readable ticket key (e.g. `INC-42`).
    pub ticket_key: String,
    /// Ticket title.
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortDirection {
    Asc,
    Desc,
}

impl SortDirection {
    fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw.to_ascii_lowercase().as_str() {
            "asc" => Ok(Self::Asc),
            "desc" => Ok(Self::Desc),
            _ => Err(ApiError::Validation(format!(
                "invalid sort_dir '{raw}'; expected 'asc' or 'desc'"
            ))),
        }
    }

    const fn as_sql(&self) -> &'static str {
        match self {
            Self::Asc => "ASC",
            Self::Desc => "DESC",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AssigneeFilter {
    Unassigned,
    Specific(Uuid),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DetailFilterClause {
    TextContains { key: String, pattern: String },
    Exact { key: String, value: String },
    MultiContainsAll { key: String, values: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TicketSortBy {
    TicketKey,
    TicketType,
    Title,
    Status,
    Priority,
    Assignee,
    Requester,
    IsArchived,
    CreatedAt,
    UpdatedAt,
    Detail { key: String, kind: FieldKind },
}

struct ParsedSearchFilters {
    tenant_id: Uuid,
    q_pattern: Option<String>,
    ticket_key_pattern: Option<String>,
    title_pattern: Option<String>,
    requester_pattern: Option<String>,
    ticket_type: Option<TicketType>,
    status: Option<String>,
    priority: Option<String>,
    assignee: Option<AssigneeFilter>,
    assignee_group: Option<AssigneeFilter>,
    detail_filters: Vec<DetailFilterClause>,
    include_archived: bool,
    sort_by: TicketSortBy,
    sort_dir: SortDirection,
    limit: i64,
    offset: i64,
}

impl ParsedSearchFilters {
    fn needs_requester_join(&self) -> bool {
        self.requester_pattern.is_some() || matches!(self.sort_by, TicketSortBy::Requester)
    }

    fn needs_assignee_join(&self) -> bool {
        matches!(self.sort_by, TicketSortBy::Assignee)
    }
}

/// Search across all active and archived tickets using `pg_trgm` `ILIKE` matching, column filters, and sorting.
#[utoipa::path(
    get,
    path = "/api/v1/tickets/search",
    operation_id = "tickets_search",
    tag = "tickets",
    security(("bearer_auth" = [])),
    params(TicketSearchParams),
    responses(
        (status = 200, description = "Paginated matching tickets", body = ApiResponse<TicketSearchResponse>),
        (status = 400, description = "Invalid filter or sort parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
    )
)]
pub async fn search_tickets(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Query(params): Query<TicketSearchParams>,
) -> Result<impl IntoResponse, ApiError> {
    let schema = TicketSchemaSnapshot::load(&state.pool, operator.tenant_id).await?;
    let filters = parse_search_filters(operator.tenant_id, &params, &schema)?;

    let mut count_qb = QueryBuilder::<Postgres>::new("SELECT COUNT(*) FROM tickets t");
    if filters.needs_requester_join() {
        count_qb.push(" LEFT JOIN users requester_u ON requester_u.id = t.requester_id");
    }
    apply_search_filters(&mut count_qb, &filters);
    let total: i64 = count_qb.build_query_scalar().fetch_one(&state.pool).await?;

    let mut select_qb =
        QueryBuilder::<Postgres>::new(format!("SELECT {QUALIFIED_TICKET_COLUMNS} FROM tickets t"));
    if filters.needs_assignee_join() {
        select_qb.push(" LEFT JOIN users assignee_u ON assignee_u.id = t.assignee_id");
    }
    if filters.needs_requester_join() {
        select_qb.push(" LEFT JOIN users requester_u ON requester_u.id = t.requester_id");
    }
    apply_search_filters(&mut select_qb, &filters);
    apply_search_order(&mut select_qb, &filters, &schema);
    select_qb.push(" LIMIT ");
    select_qb.push_bind(filters.limit);
    select_qb.push(" OFFSET ");
    select_qb.push_bind(filters.offset);

    let items: Vec<TicketRecord> = select_qb.build_query_as().fetch_all(&state.pool).await?;

    Ok(ApiOk(TicketSearchResponse {
        items,
        total,
        limit: filters.limit,
        offset: filters.offset,
    }))
}

/// Fetch full ticket detail (including archived tickets), ordered comments, bidirectional links, and attachments.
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
        (status = 200, description = "Full ticket detail including comments and links", body = ApiResponse<TicketDetailResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
    )
)]
pub async fn get_ticket_detail(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(ticket_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let ticket_sql =
        format!("SELECT {TICKET_COLUMNS} FROM tickets WHERE id = $1 AND tenant_id = $2");
    let (ticket, comments, links, attachments, watchers) = tokio::try_join!(
        sqlx::query_as::<_, TicketRecord>(&ticket_sql)
            .bind(ticket_id)
            .bind(operator.tenant_id)
            .fetch_optional(&state.pool),
        sqlx::query_as::<_, TicketCommentItem>(
            "SELECT
                 c.id,
                 c.ticket_id,
                 c.author_id,
                 u.display_name AS author_display_name,
                 u.avatar_style AS author_avatar_style,
                 u.avatar_updated_at AS author_avatar_updated_at,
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
        .fetch_all(&state.pool),
        sqlx::query_as::<_, TicketLinkItem>(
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
        .fetch_all(&state.pool),
        crate::attachments::list_ticket_attachments(&state.pool, ticket_id, false),
        sqlx::query_as::<_, TicketWatcherItem>(
            "SELECT id, ticket_id, user_id, email, role, created_at
             FROM ticket_watchers
             WHERE ticket_id = $1
             ORDER BY created_at ASC, id ASC",
        )
        .bind(ticket_id)
        .fetch_all(&state.pool),
    )?;
    let ticket = ticket.ok_or(ApiError::NotFound)?;

    Ok(ApiOk(TicketDetailResponse {
        ticket,
        comments,
        links,
        attachments,
        watchers,
    }))
}

/// Fetch paginated, filterable, sortable immutable audit history for a ticket in `{ meta, data, error }` format.
#[utoipa::path(
    get,
    path = "/api/v1/tickets/{id}/audit-logs",
    operation_id = "tickets_get_audit_logs",
    tag = "tickets",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID"),
        TicketAuditLogsQuery,
    ),
    responses(
        (status = 200, description = "Enveloped ticket audit history page", body = ApiResponse<Vec<AuditLogItem>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
    )
)]
pub async fn get_ticket_audit_logs(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(ticket_id): Path<Uuid>,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Vec<AuditLogItem>>, ApiError> {
    query_ticket_audit_logs(&state, operator.tenant_id, ticket_id, raw_query.as_deref())
        .await
        .map(ApiOk)
}

/// Resolve a batch of ticket UUIDs to their `ticket_key` and `title` (operator/admin only).
///
/// Includes archived tickets so audit log link references remain readable even after archival.
/// Unknown IDs are silently omitted so callers can fall back to rendering the raw UUID.
#[utoipa::path(
    post,
    path = "/api/v1/tickets/resolve-names",
    operation_id = "tickets_resolve_names",
    tag = "tickets",
    security(("bearer_auth" = [])),
    request_body = ResolveIdsRequest,
    responses(
        (status = 200, description = "Resolved ticket keys and titles", body = ApiResponse<Vec<ResolvedTicketName>>),
        (status = 400, description = "Validation error (e.g. more than 1000 IDs)", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
    )
)]
pub async fn resolve_ticket_names(
    State(state): State<AppState>,
    OperatorReader(operator): OperatorReader,
    Json(req): Json<ResolveIdsRequest>,
) -> Result<ApiOk<Vec<ResolvedTicketName>>, ApiError> {
    let unique_ids = validate_resolve_ids(&req.ids)?;
    if unique_ids.is_empty() {
        return Ok(ApiOk(Vec::new()));
    }
    let rows: Vec<ResolvedTicketName> = sqlx::query_as(
        "SELECT id, ticket_key, title
         FROM tickets
         WHERE id = ANY($1) AND tenant_id = $2",
    )
    .bind(&unique_ids)
    .bind(operator.tenant_id)
    .fetch_all(&state.pool)
    .await?;
    Ok(ApiOk(rows))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuditLogColumn {
    Id,
    ActorId,
    ActorDisplayName,
    Action,
    RequestId,
    CreatedAt,
}

impl AuditLogColumn {
    fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw {
            "id" => Ok(Self::Id),
            "actor_id" | "actorId" => Ok(Self::ActorId),
            "actor_display_name" | "actorDisplayName" => Ok(Self::ActorDisplayName),
            "action" => Ok(Self::Action),
            "request_id" | "requestId" => Ok(Self::RequestId),
            "created_at" | "createdAt" => Ok(Self::CreatedAt),
            other => Err(ApiError::Validation(format!("unknown field '{other}'"))),
        }
    }

    const fn sql_expr(self) -> &'static str {
        match self {
            Self::Id => "a.id",
            Self::ActorId => "a.actor_id",
            Self::ActorDisplayName => "u.display_name",
            Self::Action => "a.action",
            Self::RequestId => "a.request_id",
            Self::CreatedAt => "a.created_at",
        }
    }
}

async fn query_ticket_audit_logs(
    state: &AppState,
    tenant_id: Uuid,
    ticket_id: Uuid,
    raw_query: Option<&str>,
) -> Result<Vec<AuditLogItem>, ApiError> {
    let list_query = parse_list_query(raw_query)?;

    // Validate all filter and sort fields upfront so invalid queries always fail with 400.
    let parsed_filters: Vec<(AuditLogColumn, &FilterSpec)> = list_query
        .filters
        .iter()
        .map(|spec| Ok((AuditLogColumn::parse(&spec.field)?, spec)))
        .collect::<Result<_, ApiError>>()?;

    let parsed_sort: Vec<(AuditLogColumn, &SortSpec)> = list_query
        .sort
        .iter()
        .map(|spec| Ok((AuditLogColumn::parse(&spec.field)?, spec)))
        .collect::<Result<_, ApiError>>()?;

    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM tickets WHERE id = $1 AND tenant_id = $2)",
    )
    .bind(ticket_id)
    .bind(tenant_id)
    .fetch_one(&state.pool)
    .await?;
    if !exists {
        return Err(ApiError::NotFound);
    }

    let mut qb = QueryBuilder::<Postgres>::new(
        "SELECT
             a.id,
             a.ticket_id,
             a.actor_id,
             u.display_name AS actor_display_name,
             u.avatar_style AS actor_avatar_style,
             u.avatar_updated_at AS actor_avatar_updated_at,
             a.action,
             a.diffs,
             a.request_id,
             a.created_at
         FROM ticket_audit_logs a
         JOIN users u ON u.id = a.actor_id
         WHERE a.ticket_id = ",
    );
    qb.push_bind(ticket_id);

    for (col, spec) in parsed_filters {
        apply_audit_filter(&mut qb, col, spec)?;
    }

    for diff_key in &list_query.fields {
        qb.push(" AND a.diffs ? ");
        qb.push_bind(diff_key.clone());
    }

    if parsed_sort.is_empty() {
        qb.push(" ORDER BY a.created_at DESC, a.id DESC");
    } else {
        qb.push(" ORDER BY ");
        let mut has_id = false;
        for (idx, (col, spec)) in parsed_sort.iter().enumerate() {
            if idx > 0 {
                qb.push(", ");
            }
            if *col == AuditLogColumn::Id {
                has_id = true;
            }
            qb.push(col.sql_expr());
            qb.push(if spec.descending { " DESC" } else { " ASC" });
        }
        if !has_id {
            let tie_dir = if parsed_sort[0].1.descending {
                " DESC"
            } else {
                " ASC"
            };
            qb.push(", a.id");
            qb.push(tie_dir);
        }
    }

    qb.push(" LIMIT ");
    qb.push_bind(list_query.limit);
    qb.push(" OFFSET ");
    qb.push_bind(list_query.offset);

    let items: Vec<AuditLogItem> = qb.build_query_as().fetch_all(&state.pool).await?;
    Ok(items)
}

fn apply_audit_filter(
    qb: &mut QueryBuilder<'_, Postgres>,
    col: AuditLogColumn,
    spec: &FilterSpec,
) -> Result<(), ApiError> {
    let expr = col.sql_expr();
    match col {
        AuditLogColumn::Id | AuditLogColumn::ActorId => match spec.op {
            FilterOp::Like => {
                qb.push(" AND CAST(");
                qb.push(expr);
                qb.push(" AS TEXT) ILIKE ");
                qb.push_bind(escape_ilike_pattern(&spec.value));
                qb.push(r" ESCAPE '\'");
            }
            FilterOp::In => {
                let ids: Vec<Uuid> = spec
                    .value
                    .split(',')
                    .map(|raw| {
                        Uuid::parse_str(raw.trim()).map_err(|_| {
                            ApiError::Validation(format!(
                                "invalid UUID '{}' for field '{}'",
                                raw.trim(),
                                spec.field
                            ))
                        })
                    })
                    .collect::<Result<_, _>>()?;
                qb.push(" AND ");
                qb.push(expr);
                qb.push(" = ANY(");
                qb.push_bind(ids);
                qb.push(")");
            }
            op => {
                let parsed = Uuid::parse_str(spec.value.trim()).map_err(|_| {
                    ApiError::Validation(format!(
                        "invalid UUID '{}' for field '{}'",
                        spec.value, spec.field
                    ))
                })?;
                qb.push(" AND ");
                qb.push(expr);
                qb.push(sql_comparison_op(op));
                qb.push_bind(parsed);
            }
        },
        AuditLogColumn::CreatedAt => match spec.op {
            FilterOp::Like => {
                qb.push(" AND CAST(");
                qb.push(expr);
                qb.push(" AS TEXT) ILIKE ");
                qb.push_bind(escape_ilike_pattern(&spec.value));
                qb.push(r" ESCAPE '\'");
            }
            FilterOp::In => {
                let timestamps: Vec<DateTime<Utc>> = spec
                    .value
                    .split(',')
                    .map(|raw| parse_rfc3339_utc(raw.trim(), &spec.field))
                    .collect::<Result<_, _>>()?;
                qb.push(" AND ");
                qb.push(expr);
                qb.push(" = ANY(");
                qb.push_bind(timestamps);
                qb.push(")");
            }
            op => {
                let ts = parse_rfc3339_utc(spec.value.trim(), &spec.field)?;
                qb.push(" AND ");
                qb.push(expr);
                qb.push(sql_comparison_op(op));
                qb.push_bind(ts);
            }
        },
        AuditLogColumn::ActorDisplayName | AuditLogColumn::Action | AuditLogColumn::RequestId => {
            match spec.op {
                FilterOp::Like => {
                    qb.push(" AND ");
                    qb.push(expr);
                    qb.push(" ILIKE ");
                    qb.push_bind(escape_ilike_pattern(&spec.value));
                    qb.push(r" ESCAPE '\'");
                }
                FilterOp::In => {
                    let values: Vec<String> = spec
                        .value
                        .split(',')
                        .map(|raw| raw.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    qb.push(" AND ");
                    qb.push(expr);
                    qb.push(" = ANY(");
                    qb.push_bind(values);
                    qb.push(")");
                }
                op => {
                    qb.push(" AND ");
                    qb.push(expr);
                    qb.push(sql_comparison_op(op));
                    qb.push_bind(spec.value.clone());
                }
            }
        }
    }
    Ok(())
}

fn sql_comparison_op(op: FilterOp) -> &'static str {
    match op {
        FilterOp::Eq => " = ",
        FilterOp::Ne => " <> ",
        FilterOp::Lt => " < ",
        FilterOp::Lte => " <= ",
        FilterOp::Gt => " > ",
        FilterOp::Gte => " >= ",
        FilterOp::Like | FilterOp::In => unreachable!("handled explicitly"),
    }
}

fn parse_rfc3339_utc(raw: &str, field: &str) -> Result<DateTime<Utc>, ApiError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|_| {
            ApiError::Validation(format!(
                "invalid RFC 3339 timestamp '{raw}' for field '{field}'"
            ))
        })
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

fn resolve_detail_field_kind(
    schema: &TicketSchemaSnapshot,
    field_key: &str,
    ticket_type: Option<TicketType>,
) -> Option<FieldKind> {
    let mut fallback: Option<FieldKind> = None;
    for field in schema.fields() {
        if field.definition.storage_kind != "detail" || field.definition.field_key != field_key {
            continue;
        }
        let Ok(kind) = FieldKind::parse(&field.definition.field_kind) else {
            continue;
        };
        if let Some(tt) = ticket_type {
            if field.definition.scope == tt.as_str() {
                return Some(kind);
            }
            if field.definition.scope == "global" {
                fallback = Some(kind);
            }
        } else {
            if field.definition.scope == "global" {
                return Some(kind);
            }
            if fallback.is_none() {
                fallback = Some(kind);
            }
        }
    }
    fallback
}

fn parse_detail_filters(
    raw: Option<&str>,
    schema: &TicketSchemaSnapshot,
    ticket_type: Option<TicketType>,
) -> Result<Vec<DetailFilterClause>, ApiError> {
    let Some(text) = normalize_optional_text(raw) else {
        return Ok(Vec::new());
    };
    let parsed: Value = serde_json::from_str(text).map_err(|_| {
        ApiError::Validation("detail_filters must be a valid JSON object".to_string())
    })?;
    let Some(obj) = parsed.as_object() else {
        return Err(ApiError::Validation(
            "detail_filters must be a JSON object".to_string(),
        ));
    };

    let mut clauses = Vec::new();
    for (field_key, value) in obj {
        let Some(kind) = resolve_detail_field_kind(schema, field_key, ticket_type) else {
            return Err(ApiError::Validation(format!(
                "unknown detail filter field '{field_key}'"
            )));
        };

        match kind {
            FieldKind::Text | FieldKind::Textarea | FieldKind::Datetime | FieldKind::Number => {
                let Some(s) = value.as_str() else {
                    return Err(ApiError::Validation(format!(
                        "detail filter '{field_key}' must be a string"
                    )));
                };
                if let Some(trimmed) = normalize_optional_text(Some(s)) {
                    clauses.push(DetailFilterClause::TextContains {
                        key: field_key.clone(),
                        pattern: escape_ilike_pattern(trimmed),
                    });
                }
            }
            FieldKind::Select => {
                let Some(s) = value.as_str() else {
                    return Err(ApiError::Validation(format!(
                        "detail filter '{field_key}' must be a string"
                    )));
                };
                if let Some(trimmed) = normalize_optional_text(Some(s)) {
                    clauses.push(DetailFilterClause::Exact {
                        key: field_key.clone(),
                        value: trimmed.to_string(),
                    });
                }
            }
            FieldKind::Boolean => {
                let normalized = match value {
                    Value::Bool(b) => Some(if *b { "true" } else { "false" }),
                    Value::String(s) => match normalize_optional_text(Some(s.as_str())) {
                        None => None,
                        Some("true") => Some("true"),
                        Some("false") => Some("false"),
                        Some(other) => {
                            return Err(ApiError::Validation(format!(
                                "invalid boolean detail filter '{field_key}': '{other}'"
                            )));
                        }
                    },
                    _ => {
                        return Err(ApiError::Validation(format!(
                            "detail filter '{field_key}' must be a boolean or 'true'/'false'"
                        )));
                    }
                };
                if let Some(bool_val) = normalized {
                    clauses.push(DetailFilterClause::Exact {
                        key: field_key.clone(),
                        value: bool_val.to_string(),
                    });
                }
            }
            FieldKind::MultiSelect => {
                let Some(arr) = value.as_array() else {
                    return Err(ApiError::Validation(format!(
                        "detail filter '{field_key}' must be an array of option keys"
                    )));
                };
                let mut values = Vec::new();
                for item in arr {
                    let Some(s) = item.as_str() else {
                        return Err(ApiError::Validation(format!(
                            "detail filter '{field_key}' entries must be strings"
                        )));
                    };
                    if let Some(trimmed) = normalize_optional_text(Some(s)) {
                        values.push(trimmed.to_string());
                    }
                }
                if !values.is_empty() {
                    clauses.push(DetailFilterClause::MultiContainsAll {
                        key: field_key.clone(),
                        values,
                    });
                }
            }
        }
    }

    Ok(clauses)
}

fn parse_sort_by(
    raw: Option<&str>,
    schema: &TicketSchemaSnapshot,
    ticket_type: Option<TicketType>,
) -> Result<Option<TicketSortBy>, ApiError> {
    let Some(value) = normalize_optional_text(raw) else {
        return Ok(None);
    };
    if let Some(detail_key) = value.strip_prefix("detail:") {
        let Some(kind) = resolve_detail_field_kind(schema, detail_key, ticket_type) else {
            return Err(ApiError::Validation(format!(
                "unknown detail sort field '{detail_key}'"
            )));
        };
        if kind == FieldKind::MultiSelect {
            return Err(ApiError::Validation(format!(
                "multi_select detail field '{detail_key}' is not sortable"
            )));
        }
        return Ok(Some(TicketSortBy::Detail {
            key: detail_key.to_string(),
            kind,
        }));
    }

    match value {
        "ticket_key" => Ok(Some(TicketSortBy::TicketKey)),
        "ticket_type" => Ok(Some(TicketSortBy::TicketType)),
        "title" => Ok(Some(TicketSortBy::Title)),
        "status" => Ok(Some(TicketSortBy::Status)),
        "priority" => Ok(Some(TicketSortBy::Priority)),
        "assignee" => Ok(Some(TicketSortBy::Assignee)),
        "requester" => Ok(Some(TicketSortBy::Requester)),
        "is_archived" => Ok(Some(TicketSortBy::IsArchived)),
        "created_at" => Ok(Some(TicketSortBy::CreatedAt)),
        "updated_at" => Ok(Some(TicketSortBy::UpdatedAt)),
        other => Err(ApiError::Validation(format!(
            "invalid sort_by column '{other}'"
        ))),
    }
}

fn parse_search_filters(
    tenant_id: Uuid,
    params: &TicketSearchParams,
    schema: &TicketSchemaSnapshot,
) -> Result<ParsedSearchFilters, ApiError> {
    let q_pattern = normalize_optional_text(params.q.as_deref()).map(escape_ilike_pattern);
    let ticket_key_pattern =
        normalize_optional_text(params.ticket_key.as_deref()).map(escape_ilike_pattern);
    let title_pattern = normalize_optional_text(params.title.as_deref()).map(escape_ilike_pattern);
    let requester_pattern =
        normalize_optional_text(params.requester.as_deref()).map(escape_ilike_pattern);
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
    let assignee = parse_assignee_filter(params.assignee_id.as_deref(), "assignee_id")?;
    let assignee_group =
        parse_assignee_filter(params.assignee_group_id.as_deref(), "assignee_group_id")?;
    let detail_filters =
        parse_detail_filters(params.detail_filters.as_deref(), schema, ticket_type)?;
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
    let parsed_sort_by = parse_sort_by(params.sort_by.as_deref(), schema, ticket_type)?;
    let parsed_sort_dir = normalize_optional_text(params.sort_dir.as_deref())
        .map(SortDirection::parse)
        .transpose()?;
    let (sort_by, sort_dir) = match parsed_sort_by {
        Some(col) => (col, parsed_sort_dir.unwrap_or(SortDirection::Asc)),
        None => (
            TicketSortBy::UpdatedAt,
            parsed_sort_dir.unwrap_or(SortDirection::Desc),
        ),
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
        tenant_id,
        q_pattern,
        ticket_key_pattern,
        title_pattern,
        requester_pattern,
        ticket_type,
        status,
        priority,
        assignee,
        assignee_group,
        detail_filters,
        include_archived,
        sort_by,
        sort_dir,
        limit,
        offset,
    })
}

fn parse_assignee_filter(
    raw: Option<&str>,
    field: &str,
) -> Result<Option<AssigneeFilter>, ApiError> {
    match normalize_optional_text(raw) {
        Some("unassigned") => Ok(Some(AssigneeFilter::Unassigned)),
        Some(raw) => Uuid::parse_str(raw)
            .map(|id| Some(AssigneeFilter::Specific(id)))
            .map_err(|_| ApiError::Validation(format!("{field} must be a valid UUID"))),
        None => Ok(None),
    }
}

fn apply_search_filters<'a>(qb: &mut QueryBuilder<'a, Postgres>, filters: &'a ParsedSearchFilters) {
    qb.push(" WHERE t.tenant_id = ");
    qb.push_bind(filters.tenant_id);

    if !filters.include_archived {
        qb.push(" AND t.is_archived = FALSE");
    }
    if let Some(tt) = filters.ticket_type {
        qb.push(" AND t.ticket_type = ");
        qb.push_bind(tt.as_str());
    }
    if let Some(ref status) = filters.status {
        qb.push(" AND t.status = ");
        qb.push_bind(status.as_str());
    }
    if let Some(ref priority) = filters.priority {
        qb.push(" AND t.priority = ");
        qb.push_bind(priority.as_str());
    }
    for (column, filter) in [
        ("t.assignee_id", &filters.assignee),
        ("t.assignee_group_id", &filters.assignee_group),
    ] {
        match filter {
            Some(AssigneeFilter::Unassigned) => {
                qb.push(format!(" AND {column} IS NULL"));
            }
            Some(AssigneeFilter::Specific(id)) => {
                qb.push(format!(" AND {column} = "));
                qb.push_bind(*id);
            }
            None => {}
        }
    }
    if let Some(ref pattern) = filters.ticket_key_pattern {
        qb.push(" AND t.ticket_key ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\'");
    }
    if let Some(ref pattern) = filters.title_pattern {
        qb.push(" AND t.title ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\'");
    }
    if let Some(ref pattern) = filters.requester_pattern {
        qb.push(" AND (COALESCE(t.requester_name, '') ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\' OR COALESCE(t.requester_email, '') ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\' OR COALESCE(requester_u.display_name, '') ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\' OR COALESCE(requester_u.email, '') ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\')");
    }
    if let Some(ref pattern) = filters.q_pattern {
        qb.push(" AND (t.ticket_key ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\' OR t.title ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\' OR t.description ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\')");
    }

    for clause in &filters.detail_filters {
        match clause {
            DetailFilterClause::TextContains { key, pattern } => {
                qb.push(" AND COALESCE(t.details ->> ");
                qb.push_bind(key.as_str());
                qb.push(", '') ILIKE ");
                qb.push_bind(pattern.as_str());
                qb.push(r" ESCAPE '\'");
            }
            DetailFilterClause::Exact { key, value } => {
                qb.push(" AND (t.details ->> ");
                qb.push_bind(key.as_str());
                qb.push(") = ");
                qb.push_bind(value.as_str());
            }
            DetailFilterClause::MultiContainsAll { key, values } => {
                for val in values {
                    qb.push(
                        " AND EXISTS (SELECT 1 FROM jsonb_array_elements_text(CASE WHEN jsonb_typeof(t.details -> ",
                    );
                    qb.push_bind(key.as_str());
                    qb.push(") = 'array' THEN t.details -> ");
                    qb.push_bind(key.as_str());
                    qb.push(" ELSE '[]'::jsonb END) AS elem WHERE elem = ");
                    qb.push_bind(val.as_str());
                    qb.push(")");
                }
            }
        }
    }
}

fn push_ordered_option_case<'a>(
    qb: &mut QueryBuilder<'a, Postgres>,
    column_expr: &str,
    ordered_keys: Vec<String>,
) {
    if ordered_keys.is_empty() {
        qb.push("LOWER(");
        qb.push(column_expr);
        qb.push(")");
        return;
    }
    qb.push("CASE ");
    qb.push(column_expr);
    for (idx, key) in ordered_keys.into_iter().enumerate() {
        qb.push(" WHEN ");
        qb.push_bind(key);
        qb.push(" THEN ");
        qb.push_bind(idx as i32);
    }
    qb.push(" ELSE 999999 END");
}

fn ordered_priority_keys(schema: &TicketSchemaSnapshot) -> Vec<String> {
    let Some(field) = schema
        .fields()
        .iter()
        .find(|f| f.definition.storage_kind == "priority")
    else {
        return Vec::new();
    };
    let mut opts = field.options.clone();
    opts.sort_by(|a, b| a.display_order.cmp(&b.display_order).then(a.id.cmp(&b.id)));
    opts.into_iter().map(|o| o.option_key).collect()
}

fn ordered_status_keys(
    schema: &TicketSchemaSnapshot,
    ticket_type: Option<TicketType>,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for field in schema.fields() {
        if field.definition.storage_kind != "status" {
            continue;
        }
        if let Some(tt) = ticket_type {
            if field.definition.scope != tt.as_str() {
                continue;
            }
        }
        let mut opts = field.options.clone();
        opts.sort_by(|a, b| a.display_order.cmp(&b.display_order).then(a.id.cmp(&b.id)));
        for opt in opts {
            if seen.insert(opt.option_key.clone()) {
                result.push(opt.option_key);
            }
        }
    }
    result
}

fn apply_search_order<'a>(
    qb: &mut QueryBuilder<'a, Postgres>,
    filters: &'a ParsedSearchFilters,
    schema: &TicketSchemaSnapshot,
) {
    let dir = filters.sort_dir.as_sql();
    qb.push(" ORDER BY ");
    match &filters.sort_by {
        TicketSortBy::TicketKey => {
            qb.push("split_part(t.ticket_key, '-', 1) ");
            qb.push(dir);
            qb.push(", NULLIF(regexp_replace(split_part(t.ticket_key, '-', 2), '[^0-9]', '', 'g'), '')::bigint ");
            qb.push(dir);
            qb.push(" NULLS LAST, t.ticket_key ");
            qb.push(dir);
        }
        TicketSortBy::TicketType => {
            qb.push("t.ticket_type ");
            qb.push(dir);
        }
        TicketSortBy::Title => {
            qb.push("LOWER(t.title) ");
            qb.push(dir);
        }
        TicketSortBy::Status => {
            push_ordered_option_case(
                qb,
                "t.status",
                ordered_status_keys(schema, filters.ticket_type),
            );
            qb.push(" ");
            qb.push(dir);
            qb.push(", LOWER(t.status) ");
            qb.push(dir);
        }
        TicketSortBy::Priority => {
            push_ordered_option_case(qb, "t.priority", ordered_priority_keys(schema));
            qb.push(" ");
            qb.push(dir);
            qb.push(", LOWER(t.priority) ");
            qb.push(dir);
        }
        TicketSortBy::Assignee => {
            qb.push("LOWER(assignee_u.display_name) ");
            qb.push(dir);
            qb.push(" NULLS LAST");
        }
        TicketSortBy::Requester => {
            qb.push("LOWER(NULLIF(COALESCE(t.requester_name, requester_u.display_name, t.requester_email, requester_u.email, ''), '')) ");
            qb.push(dir);
            qb.push(" NULLS LAST");
        }
        TicketSortBy::IsArchived => {
            qb.push("t.is_archived ");
            qb.push(dir);
        }
        TicketSortBy::CreatedAt => {
            qb.push("t.created_at ");
            qb.push(dir);
        }
        TicketSortBy::UpdatedAt => {
            qb.push("t.updated_at ");
            qb.push(dir);
        }
        TicketSortBy::Detail { key, kind } => match kind {
            FieldKind::Number => {
                qb.push("CASE WHEN (t.details ->> ");
                qb.push_bind(key.as_str());
                qb.push(r") ~ '^-?[0-9]+(\.[0-9]+)?$' THEN (t.details ->> ");
                qb.push_bind(key.as_str());
                qb.push(")::double precision END ");
                qb.push(dir);
                qb.push(" NULLS LAST");
            }
            FieldKind::Boolean => {
                qb.push("CASE WHEN (t.details ->> ");
                qb.push_bind(key.as_str());
                qb.push(") IN ('true', 'false') THEN (t.details ->> ");
                qb.push_bind(key.as_str());
                qb.push(")::boolean END ");
                qb.push(dir);
                qb.push(" NULLS LAST");
            }
            _ => {
                qb.push("LOWER(NULLIF(t.details ->> ");
                qb.push_bind(key.as_str());
                qb.push(", '')) ");
                qb.push(dir);
                qb.push(" NULLS LAST");
            }
        },
    }
    qb.push(", t.id ");
    qb.push(dir);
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
