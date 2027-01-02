use std::collections::HashSet;

use axum::extract::{Path, RawQuery, State};
use axum::response::IntoResponse;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, Postgres, QueryBuilder};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{OperatorReader, OperatorUser};
use crate::domain::TicketType;
use crate::error::{ApiError, ErrorResponse};
use crate::query::{
    fetch_page, fetch_page_with_max_limit, parse_list_query_with_max_limit, push_filters,
    reject_fields, unsupported_operator, validate_resolve_ids, ColumnKind, FilterOp, FilterSpec,
    ListColumn, Page, PageParams, ResolveIdsRequest, SortSpec, MAX_TEXT_LIST_LIMIT,
};
use crate::response::{ApiOk, ApiResponse};
use crate::schema::{FieldKind, TicketSchemaSnapshot};
use crate::tickets::{fetch_ticket, TicketRecord};
use crate::AppState;

const QUALIFIED_TICKET_LIST_COLUMNS: &str = "
    t.id, t.ticket_key, t.ticket_type, t.title,
    CASE WHEN char_length(t.description) > 300 THEN left(t.description, 300) || '…' ELSE t.description END AS description,
    t.status, t.priority,
    t.requester_id, t.requester_email, t.requester_name, t.assignee_id,
    t.assignee_group_id, t.details, t.version, t.is_archived, t.created_at, t.updated_at, t.closed_at
";

/// Ticket columns with the standard filters. [`push_search_filters`] handles the other fields.
const SEARCH_LIST: &[ListColumn] = &[
    ListColumn::new("id", "t.id", ColumnKind::Uuid),
    ListColumn::new("ticket_key", "t.ticket_key", ColumnKind::Text),
    ListColumn::new("title", "t.title", ColumnKind::Text),
    ListColumn::new(
        "ticket_type",
        "t.ticket_type",
        ColumnKind::Enum(&[
            "incident",
            "change_request",
            "inquiry",
            "problem",
            "release",
            "request",
        ]),
    ),
    ListColumn::new("status", "t.status", ColumnKind::Text),
    ListColumn::new("priority", "t.priority", ColumnKind::Text),
    ListColumn::new("is_archived", "t.is_archived", ColumnKind::Bool),
    ListColumn::new("created_at", "t.created_at", ColumnKind::Timestamp),
    ListColumn::new("updated_at", "t.updated_at", ColumnKind::Timestamp),
];

/// Comment fields clients can filter and sort by.
const COMMENT_LIST: &[ListColumn] = &[
    ListColumn::new("id", "c.id", ColumnKind::Uuid),
    ListColumn::new("author_id", "c.author_id", ColumnKind::Uuid),
    ListColumn::new(
        "visibility",
        "c.visibility",
        ColumnKind::Enum(&["public", "internal"]),
    ),
    ListColumn::new("created_at", "c.created_at", ColumnKind::Timestamp),
    ListColumn::new("updated_at", "c.updated_at", ColumnKind::Timestamp),
];

/// Link fields operators can filter and sort by.
const LINK_LIST: &[ListColumn] = &[
    ListColumn::new("id", "l.id", ColumnKind::Uuid),
    ListColumn::new(
        "link_type",
        "l.link_type",
        ColumnKind::Enum(&[
            "caused_by",
            "resolved_by",
            "included_in",
            "duplicates",
            "related_to",
        ]),
    ),
    ListColumn::new("peer_ticket_id", "peer.id", ColumnKind::Uuid),
    ListColumn::new("peer_ticket_key", "peer.ticket_key", ColumnKind::Text),
    ListColumn::new("created_at", "l.created_at", ColumnKind::Timestamp),
];

/// Watcher and participant fields operators can filter and sort by.
const WATCHER_LIST: &[ListColumn] = &[
    ListColumn::new("id", "id", ColumnKind::Uuid),
    ListColumn::new("user_id", "user_id", ColumnKind::Uuid),
    ListColumn::new("email", "email", ColumnKind::Text),
    ListColumn::new(
        "role",
        "role",
        ColumnKind::Enum(&["watcher", "participant"]),
    ),
    ListColumn::new("created_at", "created_at", ColumnKind::Timestamp),
];

/// Prefix of filter and sort fields that name a custom detail field.
const DETAILS_PREFIX: &str = "details.";

/// Select list of [`TicketCommentItem`] over a comment `c` and its author `u`.
pub(crate) const COMMENT_COLUMNS: &str = concat!(
    "c.id, c.ticket_id, c.author_id, u.display_name AS author_display_name,
         u.avatar_style AS author_avatar_style, u.avatar_updated_at AS author_avatar_updated_at,
         ",
    crate::automation::is_automation_sql!(),
    " AS author_is_automation,
         c.visibility, c.body, c.is_archived, c.created_at, c.updated_at"
);

/// Comment record returned by the operator and portal comment endpoints.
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
    /// Whether an automation rule wrote the comment.
    pub author_is_automation: bool,
    pub visibility: String,
    pub body: String,
    pub is_archived: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Link record (outgoing or incoming) enriched with peer ticket summary for
/// `GET /api/v1/tickets/{id}/links`.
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

/// Operator ticket detail response of `GET /api/v1/tickets/{id}`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TicketDetailResponse {
    pub ticket: TicketRecord,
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
    /// Automation rule that made the change; `null` for other changes and once it is deleted.
    pub automation_rule_id: Option<Uuid>,
    /// Name that the automation rule had when it made the change.
    pub automation_rule_name: Option<String>,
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

/// Search active and archived tickets, most recently updated first by default.
///
/// Fields: `id`, `ticket_key`, `title`, `ticket_type`, `status`, `priority`, `is_archived`,
/// `created_at`, `updated_at`, and:
/// - `text` (`like`, filter only): key, title or description
/// - `requester` (`like`): name or email
/// - `assignee_id`, `assignee_group_id` (`eq`, filter only): a UUID or `unassigned`
/// - `assignee` (sort only): assignee name
/// - `details.<field_key>`: `like` for text, number and date fields, `eq` for the others; on a
///   multi-select field `eq` means that it contains the option, and it cannot be sorted by
#[utoipa::path(
    get,
    path = "/api/v1/tickets/search",
    operation_id = "tickets_search",
    tag = "tickets",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "One page of matching tickets", body = ApiResponse<Page<TicketRecord>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
    )
)]
pub async fn search_tickets(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<TicketRecord>>, ApiError> {
    let query = parse_list_query_with_max_limit(raw_query.as_deref(), MAX_TEXT_LIST_LIMIT)?;
    reject_fields(&query)?;
    let schema = TicketSchemaSnapshot::load(&state.pool, operator.tenant_id).await?;
    // A single wanted type decides which definition a detail field or status refers to.
    let ticket_type = query
        .filters
        .iter()
        .find(|spec| spec.field == "ticket_type" && spec.op == FilterOp::Eq)
        .and_then(|spec| TicketType::parse(spec.value.trim()).ok());

    let push_from = |qb: &mut QueryBuilder<'_, Postgres>| {
        qb.push(
            " FROM tickets t
             LEFT JOIN users assignee_u ON assignee_u.id = t.assignee_id
             LEFT JOIN users requester_u ON requester_u.id = t.requester_id
             WHERE t.tenant_id = ",
        );
        qb.push_bind(operator.tenant_id);
        push_search_filters(qb, &query.filters, &schema, ticket_type)
    };
    let mut count = QueryBuilder::<Postgres>::new("SELECT COUNT(*)");
    push_from(&mut count)?;
    let mut rows = QueryBuilder::<Postgres>::new(format!("SELECT {QUALIFIED_TICKET_LIST_COLUMNS}"));
    push_from(&mut rows)?;
    push_search_order(&mut rows, &query.sort, &schema, ticket_type)?;
    rows.push(" LIMIT ").push_bind(query.limit);
    rows.push(" OFFSET ").push_bind(query.offset);

    Ok(ApiOk(Page {
        total: count.build_query_scalar().fetch_one(&state.pool).await?,
        items: rows.build_query_as().fetch_all(&state.pool).await?,
        limit: query.limit,
        offset: query.offset,
    }))
}

/// Fetch one ticket, archived or not. Its comments, attachments, links and watchers are separate
/// lists below this path.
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
        (status = 200, description = "Ticket detail", body = ApiResponse<TicketDetailResponse>),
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
    let ticket = fetch_ticket(&state.pool, operator.tenant_id, ticket_id).await?;
    Ok(ApiOk(TicketDetailResponse { ticket }))
}

/// Answer `404` unless `tenant_id` has the ticket.
pub(crate) async fn ensure_ticket_exists(
    pool: &PgPool,
    tenant_id: Uuid,
    ticket_id: Uuid,
) -> Result<(), ApiError> {
    sqlx::query("SELECT 1 FROM tickets WHERE id = $1 AND tenant_id = $2")
        .bind(ticket_id)
        .bind(tenant_id)
        .fetch_optional(pool)
        .await?
        .map(|_| ())
        .ok_or(ApiError::NotFound)
}

/// One page of a ticket's comments, only the `public` ones if `public_only`. The caller checks
/// access to the ticket.
pub(crate) async fn fetch_ticket_comments(
    pool: &PgPool,
    raw_query: Option<&str>,
    tenant_id: Uuid,
    ticket_id: Uuid,
    public_only: bool,
) -> Result<Page<TicketCommentItem>, ApiError> {
    fetch_page_with_max_limit(
        pool,
        raw_query,
        MAX_TEXT_LIST_LIMIT,
        COMMENT_LIST,
        "created_at",
        COMMENT_COLUMNS,
        |qb| {
            qb.push(
                " FROM ticket_comments c JOIN users u ON u.id = c.author_id WHERE c.ticket_id = ",
            );
            qb.push_bind(ticket_id);
            qb.push(" AND c.tenant_id = ").push_bind(tenant_id);
            if public_only {
                qb.push(" AND c.visibility = 'public'");
            }
        },
    )
    .await
}

/// List the comments of a ticket, oldest first by default.
#[utoipa::path(
    get,
    path = "/api/v1/tickets/{id}/comments",
    operation_id = "tickets_list_comments",
    tag = "tickets",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID"),
        PageParams,
    ),
    responses(
        (status = 200, description = "Public and internal comments", body = ApiResponse<Page<TicketCommentItem>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
    )
)]
pub async fn list_ticket_comments(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(ticket_id): Path<Uuid>,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<TicketCommentItem>>, ApiError> {
    ensure_ticket_exists(&state.pool, operator.tenant_id, ticket_id).await?;
    fetch_ticket_comments(
        &state.pool,
        raw_query.as_deref(),
        operator.tenant_id,
        ticket_id,
        false,
    )
    .await
    .map(ApiOk)
}

/// List the links from and to a ticket, oldest first by default.
#[utoipa::path(
    get,
    path = "/api/v1/tickets/{id}/links",
    operation_id = "tickets_list_links",
    tag = "tickets",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID"),
        PageParams,
    ),
    responses(
        (status = 200, description = "Outgoing and incoming links with their peer tickets", body = ApiResponse<Page<TicketLinkItem>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
    )
)]
pub async fn list_ticket_links(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(ticket_id): Path<Uuid>,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<TicketLinkItem>>, ApiError> {
    ensure_ticket_exists(&state.pool, operator.tenant_id, ticket_id).await?;
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        LINK_LIST,
        "created_at",
        "l.id, l.source_ticket_id, l.target_ticket_id, l.link_type, l.created_by, l.is_archived,
         l.created_at,
         CASE WHEN l.source_ticket_id = t.id THEN 'outgoing' ELSE 'incoming' END AS direction,
         peer.id AS peer_ticket_id, peer.ticket_key AS peer_ticket_key, peer.title AS peer_title,
         peer.ticket_type AS peer_ticket_type, peer.status AS peer_status",
        |qb| {
            qb.push(
                " FROM tickets t
                  JOIN ticket_links l ON t.id IN (l.source_ticket_id, l.target_ticket_id)
                  JOIN tickets peer ON peer.id = CASE
                      WHEN l.source_ticket_id = t.id THEN l.target_ticket_id
                      ELSE l.source_ticket_id
                  END
                  WHERE t.id = ",
            );
            qb.push_bind(ticket_id);
            qb.push(" AND t.tenant_id = ").push_bind(operator.tenant_id);
        },
    )
    .await
    .map(ApiOk)
}

/// List the watchers and participants of a ticket, oldest first by default.
#[utoipa::path(
    get,
    path = "/api/v1/tickets/{id}/watchers",
    operation_id = "tickets_list_watchers",
    tag = "tickets",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID"),
        PageParams,
    ),
    responses(
        (status = 200, description = "Watchers and request participants, including archived rows", body = ApiResponse<Page<TicketWatcherItem>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
    )
)]
pub async fn list_ticket_watchers(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(ticket_id): Path<Uuid>,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<TicketWatcherItem>>, ApiError> {
    ensure_ticket_exists(&state.pool, operator.tenant_id, ticket_id).await?;
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        WATCHER_LIST,
        "created_at",
        "id, ticket_id, user_id, email, role, created_at",
        |qb| {
            qb.push(" FROM ticket_watchers WHERE ticket_id = ")
                .push_bind(ticket_id);
            qb.push(" AND tenant_id = ").push_bind(operator.tenant_id);
        },
    )
    .await
    .map(ApiOk)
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
        (status = 200, description = "Enveloped ticket audit history page", body = ApiResponse<Page<AuditLogItem>>),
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
) -> Result<ApiOk<Page<AuditLogItem>>, ApiError> {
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
) -> Result<Page<AuditLogItem>, ApiError> {
    let list_query = parse_list_query_with_max_limit(raw_query, MAX_TEXT_LIST_LIMIT)?;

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

    ensure_ticket_exists(&state.pool, tenant_id, ticket_id).await?;

    let push_from = |qb: &mut QueryBuilder<'_, Postgres>| -> Result<(), ApiError> {
        qb.push(
            " FROM ticket_audit_logs a
             JOIN users u ON u.id = a.actor_id
             WHERE a.ticket_id = ",
        );
        qb.push_bind(ticket_id);
        for &(col, spec) in &parsed_filters {
            apply_audit_filter(qb, col, spec)?;
        }
        for diff_key in &list_query.fields {
            qb.push(" AND a.diffs ? ").push_bind(diff_key.clone());
        }
        Ok(())
    };
    let mut count = QueryBuilder::<Postgres>::new("SELECT COUNT(*)");
    push_from(&mut count)?;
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
             a.automation_rule_id,
             a.automation_rule_name,
             a.created_at",
    );
    push_from(&mut qb)?;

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

    Ok(Page {
        total: count.build_query_scalar().fetch_one(&state.pool).await?,
        items: qb.build_query_as().fetch_all(&state.pool).await?,
        limit: list_query.limit,
        offset: list_query.offset,
    })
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

/// Append ` AND …` for each search filter.
fn push_search_filters(
    qb: &mut QueryBuilder<'_, Postgres>,
    filters: &[FilterSpec],
    schema: &TicketSchemaSnapshot,
    ticket_type: Option<TicketType>,
) -> Result<(), ApiError> {
    for spec in filters {
        if let Some(key) = spec.field.strip_prefix(DETAILS_PREFIX) {
            push_detail_filter(qb, spec, key, schema, ticket_type)?;
            continue;
        }
        match spec.field.as_str() {
            // Separate conditions let PostgreSQL use the trigram index of each column.
            "text" => push_any_like(qb, spec, &["t.ticket_key", "t.title", "t.description"])?,
            "requester" => push_any_like(
                qb,
                spec,
                &[
                    "t.requester_name",
                    "t.requester_email",
                    "requester_u.display_name",
                    "requester_u.email",
                ],
            )?,
            field @ ("assignee_id" | "assignee_group_id") => {
                if spec.op != FilterOp::Eq {
                    return Err(unsupported_operator(spec));
                }
                qb.push(" AND t.").push(field);
                match spec.value.trim() {
                    "unassigned" => qb.push(" IS NULL"),
                    raw => qb.push(" = ").push_bind(Uuid::parse_str(raw).map_err(|_| {
                        ApiError::Validation(format!("{field} must be a valid UUID"))
                    })?),
                };
            }
            field => {
                if field == "priority" && spec.op != FilterOp::Like {
                    for raw in spec.value.split(',').map(str::trim) {
                        if !schema.is_known_priority(raw) {
                            return Err(ApiError::Validation(format!("invalid priority: {raw}")));
                        }
                    }
                }
                push_filters(qb, SEARCH_LIST, std::slice::from_ref(spec))?;
            }
        }
    }
    Ok(())
}

fn push_any_like(
    qb: &mut QueryBuilder<'_, Postgres>,
    spec: &FilterSpec,
    exprs: &[&str],
) -> Result<(), ApiError> {
    if spec.op != FilterOp::Like {
        return Err(unsupported_operator(spec));
    }
    let pattern = escape_ilike_pattern(&spec.value);
    for (idx, expr) in exprs.iter().enumerate() {
        qb.push(if idx == 0 { " AND (" } else { " OR " });
        qb.push(expr).push(" ILIKE ").push_bind(pattern.clone());
        qb.push(r" ESCAPE '\'");
    }
    qb.push(")");
    Ok(())
}

fn push_detail_filter(
    qb: &mut QueryBuilder<'_, Postgres>,
    spec: &FilterSpec,
    key: &str,
    schema: &TicketSchemaSnapshot,
    ticket_type: Option<TicketType>,
) -> Result<(), ApiError> {
    let kind = resolve_detail_field_kind(schema, key, ticket_type)
        .ok_or_else(|| ApiError::Validation(format!("unknown field '{}'", spec.field)))?;
    let value = spec.value.trim();
    match (kind, spec.op) {
        (
            FieldKind::Text | FieldKind::Textarea | FieldKind::Datetime | FieldKind::Number,
            FilterOp::Like,
        ) => {
            qb.push(" AND t.details ->> ").push_bind(key.to_string());
            qb.push(" ILIKE ").push_bind(escape_ilike_pattern(value));
            qb.push(r" ESCAPE '\'");
        }
        (FieldKind::Boolean, FilterOp::Eq) if !matches!(value, "true" | "false") => {
            return Err(ApiError::Validation(format!(
                "invalid value '{value}' for field '{}'",
                spec.field
            )));
        }
        (FieldKind::Select | FieldKind::Boolean, FilterOp::Eq) => {
            qb.push(" AND (t.details ->> ").push_bind(key.to_string());
            qb.push(") = ").push_bind(value.to_string());
        }
        (FieldKind::MultiSelect, FilterOp::Eq) => {
            qb.push(" AND EXISTS (SELECT 1 FROM jsonb_array_elements_text(CASE WHEN jsonb_typeof(t.details -> ");
            qb.push_bind(key.to_string());
            qb.push(") = 'array' THEN t.details -> ");
            qb.push_bind(key.to_string());
            qb.push(" ELSE '[]'::jsonb END) AS elem WHERE elem = ");
            qb.push_bind(value.to_string()).push(")");
        }
        _ => return Err(unsupported_operator(spec)),
    }
    Ok(())
}

fn push_ordered_option_case(
    qb: &mut QueryBuilder<'_, Postgres>,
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

/// Append `ORDER BY` for `sort`, ending with the ticket ID so that rows never move between pages.
fn push_search_order(
    qb: &mut QueryBuilder<'_, Postgres>,
    sort: &[SortSpec],
    schema: &TicketSchemaSnapshot,
    ticket_type: Option<TicketType>,
) -> Result<(), ApiError> {
    if sort.is_empty() {
        qb.push(" ORDER BY t.updated_at DESC, t.id DESC");
        return Ok(());
    }
    let direction = |spec: &SortSpec| if spec.descending { "DESC" } else { "ASC" };
    for (idx, spec) in sort.iter().enumerate() {
        qb.push(if idx == 0 { " ORDER BY " } else { ", " });
        push_search_sort(qb, spec, direction(spec), schema, ticket_type)?;
    }
    if !sort.iter().any(|spec| spec.field == "id") {
        qb.push(", t.id ");
        qb.push(sort.last().map_or("DESC", direction));
    }
    Ok(())
}

fn push_search_sort(
    qb: &mut QueryBuilder<'_, Postgres>,
    spec: &SortSpec,
    dir: &str,
    schema: &TicketSchemaSnapshot,
    ticket_type: Option<TicketType>,
) -> Result<(), ApiError> {
    match spec.field.as_str() {
        "ticket_key" => {
            qb.push("split_part(t.ticket_key, '-', 1) ");
            qb.push(dir);
            qb.push(", NULLIF(regexp_replace(split_part(t.ticket_key, '-', 2), '[^0-9]', '', 'g'), '')::bigint ");
            qb.push(dir);
            qb.push(" NULLS LAST, t.ticket_key ");
            qb.push(dir);
        }
        "ticket_type" => {
            qb.push("t.ticket_type ");
            qb.push(dir);
        }
        "title" => {
            qb.push("LOWER(t.title) ");
            qb.push(dir);
        }
        "status" => {
            push_ordered_option_case(qb, "t.status", ordered_status_keys(schema, ticket_type));
            qb.push(" ");
            qb.push(dir);
            qb.push(", LOWER(t.status) ");
            qb.push(dir);
        }
        "priority" => {
            push_ordered_option_case(qb, "t.priority", ordered_priority_keys(schema));
            qb.push(" ");
            qb.push(dir);
            qb.push(", LOWER(t.priority) ");
            qb.push(dir);
        }
        "assignee" => {
            qb.push("LOWER(assignee_u.display_name) ");
            qb.push(dir);
            qb.push(" NULLS LAST");
        }
        "requester" => {
            qb.push("LOWER(NULLIF(COALESCE(t.requester_name, requester_u.display_name, t.requester_email, requester_u.email, ''), '')) ");
            qb.push(dir);
            qb.push(" NULLS LAST");
        }
        "is_archived" => {
            qb.push("t.is_archived ");
            qb.push(dir);
        }
        "created_at" => {
            qb.push("t.created_at ");
            qb.push(dir);
        }
        "updated_at" => {
            qb.push("t.updated_at ");
            qb.push(dir);
        }
        "id" => {
            qb.push("t.id ").push(dir);
        }
        field => {
            let detail = field
                .strip_prefix(DETAILS_PREFIX)
                .and_then(|key| Some((key, resolve_detail_field_kind(schema, key, ticket_type)?)));
            let Some((key, kind)) = detail else {
                return Err(ApiError::Validation(format!("unknown field '{field}'")));
            };
            match kind {
                FieldKind::MultiSelect => {
                    return Err(ApiError::Validation(format!(
                        "field '{field}' is not sortable"
                    )));
                }
                FieldKind::Number => {
                    qb.push("CASE WHEN (t.details ->> ");
                    qb.push_bind(key.to_string());
                    qb.push(r") ~ '^-?[0-9]+(\.[0-9]+)?$' THEN (t.details ->> ");
                    qb.push_bind(key.to_string());
                    qb.push(")::double precision END ");
                    qb.push(dir);
                    qb.push(" NULLS LAST");
                }
                FieldKind::Boolean => {
                    qb.push("CASE WHEN (t.details ->> ");
                    qb.push_bind(key.to_string());
                    qb.push(") IN ('true', 'false') THEN (t.details ->> ");
                    qb.push_bind(key.to_string());
                    qb.push(")::boolean END ");
                    qb.push(dir);
                    qb.push(" NULLS LAST");
                }
                _ => {
                    qb.push("LOWER(NULLIF(t.details ->> ");
                    qb.push_bind(key.to_string());
                    qb.push(", '')) ");
                    qb.push(dir);
                    qb.push(" NULLS LAST");
                }
            }
        }
    }
    Ok(())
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
