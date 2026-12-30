use axum::extract::{Path, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::{PgExecutor, PgPool};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::approvals::{self, ApprovalContext};
use crate::auth::{validate_and_normalize_email, RequesterUser};
use crate::domain::{
    validate_comment_body, validate_ticket_description, validate_ticket_title, CommentVisibility,
    TicketType,
};
use crate::error::{ApiError, ErrorResponse};
use crate::notifications::emit::{
    emit_ticket_notifications, TicketNotificationChange, TicketNotificationContext,
};
use crate::query::{
    fetch_page, fetch_page_with_max_limit, ColumnKind, ListColumn, Page, PageParams,
    MAX_TEXT_LIST_LIMIT,
};
use crate::response::{ApiOk, ApiResponse};
use crate::schema::TicketSchemaSnapshot;
use crate::tickets::search::{fetch_ticket_comments, TicketCommentItem, COMMENT_COLUMNS};
use crate::AppState;

/// SQL column projection for requester-facing portal ticket responses.
///
/// Explicitly omits internal operator assignment columns (`assignee_id`, `assignee_group_id`)
/// so internal routing metadata is never selected or serialized to requesters.
const PORTAL_TICKET_COLUMNS: &str = "
    id, ticket_key, ticket_type, title, description, status, priority,
    requester_id, requester_email, requester_name, details, version,
    is_archived, created_at, updated_at, closed_at
";

/// Column projection for paginated portal ticket lists: omits internal assignment columns
/// and caps `description` to a 300-character excerpt.
const PORTAL_TICKET_LIST_COLUMNS: &str = "
    id, ticket_key, ticket_type, title,
    CASE WHEN char_length(description) > 300 THEN left(description, 300) || '…' ELSE description END AS description,
    status, priority,
    requester_id, requester_email, requester_name, details, version,
    is_archived, created_at, updated_at, closed_at
";

/// Ticket fields requesters can filter and sort by.
const TICKET_LIST: &[ListColumn] = &[
    ListColumn::new("id", "id", ColumnKind::Uuid),
    ListColumn::new("ticket_key", "ticket_key", ColumnKind::Text),
    ListColumn::new("title", "title", ColumnKind::Text).sorted_by("lower(title)"),
    ListColumn::new(
        "ticket_type",
        "ticket_type",
        ColumnKind::Enum(&["inquiry", "request"]),
    ),
    ListColumn::new("status", "status", ColumnKind::Text),
    ListColumn::new("priority", "priority", ColumnKind::Text),
    ListColumn::new("created_at", "created_at", ColumnKind::Timestamp),
    ListColumn::new("updated_at", "updated_at", ColumnKind::Timestamp),
];

/// Participant fields the ticket's requester can filter and sort by.
const PARTICIPANT_LIST: &[ListColumn] = &[
    ListColumn::new("id", "id", ColumnKind::Uuid),
    ListColumn::new("email", "email", ColumnKind::Text),
    ListColumn::new("created_at", "created_at", ColumnKind::Timestamp),
];

/// Build the router for requester-only portal endpoints (`/api/v1/portal/*`).
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/portal/tickets",
            get(list_tickets).post(create_ticket),
        )
        .route("/api/v1/portal/tickets/{id}", get(get_ticket_detail))
        .route(
            "/api/v1/portal/tickets/{id}/comments",
            get(list_comments).post(add_comment),
        )
        .route("/api/v1/portal/tickets/{id}/cancel", post(cancel_ticket))
        .route(
            "/api/v1/portal/tickets/{id}/participants",
            get(list_participants).post(add_participant),
        )
        .route(
            "/api/v1/portal/tickets/{id}/participants/{participant_id}",
            delete(remove_participant),
        )
}

/// Request payload for `POST /api/v1/portal/tickets`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreatePortalTicketRequest {
    pub ticket_type: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub priority: Option<String>,
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub details: Option<Value>,
}

/// Request payload for `POST /api/v1/portal/tickets/{id}/comments`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreatePortalCommentRequest {
    pub body: String,
}

/// Request payload for `POST /api/v1/portal/tickets/{id}/participants`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct AddPortalParticipantRequest {
    /// Email address to share the ticket with (case-insensitive). It need not belong to an
    /// account yet: a requester account with this email can open the ticket.
    pub email: String,
}

/// An email address a portal ticket is shared with. Whether an account uses it is never
/// revealed, so requesters cannot probe for accounts.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct PortalParticipant {
    /// Participant ID, used to stop sharing.
    pub id: Uuid,
    /// Normalized (trimmed, lowercase) email address.
    pub email: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// Requester-safe ticket record returned by `/api/v1/portal/tickets*` endpoints.
///
/// Omits internal operator assignment fields (`assignee_id` and `assignee_group_id`) that are
/// only exposed to workbench operators via [`crate::tickets::TicketRecord`].
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, ToSchema)]
pub struct PortalTicketRecord {
    /// Unique ticket identifier (UUIDv7).
    pub id: Uuid,
    /// Human-readable per-tenant ticket key (for example, `INQ-1` or `REQ-42`).
    pub ticket_key: String,
    /// Portal ticket type (`"inquiry"` or `"request"`).
    pub ticket_type: String,
    /// Short ticket summary.
    pub title: String,
    /// Detailed ticket description.
    pub description: String,
    /// Current workflow status key.
    pub status: String,
    /// Ticket priority key.
    pub priority: String,
    /// UUID of the requester account that owns the ticket, if linked.
    pub requester_id: Option<Uuid>,
    /// Normalized email address of the ticket requester.
    pub requester_email: Option<String>,
    /// Display name of the ticket requester.
    pub requester_name: Option<String>,
    /// Requester-visible type-specific custom detail fields.
    #[schema(value_type = Object)]
    pub details: Value,
    /// Monotonically increasing optimistic concurrency version.
    pub version: i32,
    /// Whether the ticket has been archived.
    pub is_archived: bool,
    /// Timestamp when the ticket was created.
    pub created_at: DateTime<Utc>,
    /// Timestamp when the ticket was last updated.
    pub updated_at: DateTime<Utc>,
    /// Timestamp when the ticket transitioned to a closed status, if closed.
    pub closed_at: Option<DateTime<Utc>>,
}

/// Detail response returned by `GET /api/v1/portal/tickets/{id}`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PortalTicketDetailResponse {
    /// Requester-safe ticket record (without internal assignee fields).
    pub ticket: PortalTicketRecord,
}

/// Response returned by `POST /api/v1/portal/tickets/{id}/comments`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PortalCommentResponse {
    pub comment: TicketCommentItem,
    pub ticket_status: String,
}

#[derive(Debug, sqlx::FromRow)]
struct RequesterProfileRow {
    email: String,
    display_name: String,
    is_active: bool,
}

/// SQL predicate limiting portal access to the ticket types requesters own. It binds no
/// parameters, so it can be spliced into any query regardless of its `$N` numbering.
pub(crate) const PORTAL_TICKET_TYPES: &str = "ticket_type IN ('inquiry', 'request')";

/// SQL predicate letting the requester bound to `$param` reach the `tickets` row named `alias`:
/// they are its requester or their account email is one of its participants, and it is an
/// `inquiry`/`request`.
pub(crate) fn portal_access_predicate(alias: &str, param: usize) -> String {
    format!(
        "({alias}.requester_id = ${param} OR EXISTS (
             SELECT 1 FROM ticket_watchers pw
             JOIN users pu ON pu.tenant_id = pw.tenant_id AND pw.email = lower(trim(pu.email))
             WHERE pw.ticket_id = {alias}.id AND pw.role = 'participant' AND pu.id = ${param}
         )) AND {alias}.{PORTAL_TICKET_TYPES}"
    )
}

/// Access-checked ticket state returned by [`lock_portal_ticket`].
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct PortalTicketLockRow {
    pub(crate) ticket_key: String,
    pub(crate) title: String,
    pub(crate) requester_id: Option<Uuid>,
    pub(crate) assignee_id: Option<Uuid>,
    pub(crate) assignee_group_id: Option<Uuid>,
    pub(crate) ticket_type: String,
    pub(crate) status: String,
    pub(crate) details: Value,
    pub(crate) is_archived: bool,
}

/// List the `inquiry` and `request` tickets the requester owns or participates in.
///
/// Fields: `id`, `ticket_key`, `title`, `ticket_type`, `status`, `priority`, `created_at`,
/// `updated_at`. Newest first by default.
#[utoipa::path(
    get,
    path = "/api/v1/portal/tickets",
    operation_id = "portal_list_tickets",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "Inquiry and request tickets the requester owns or participates in", body = ApiResponse<Page<PortalTicketRecord>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
    )
)]
pub async fn list_tickets(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<PortalTicketRecord>>, ApiError> {
    let schema = TicketSchemaSnapshot::load(&state.pool, requester.tenant_id).await?;
    let mut page: Page<PortalTicketRecord> = fetch_page_with_max_limit(
        &state.pool,
        raw_query.as_deref(),
        MAX_TEXT_LIST_LIMIT,
        TICKET_LIST,
        "-created_at",
        PORTAL_TICKET_LIST_COLUMNS,
        |qb| {
            qb.push(
                " FROM tickets
                 WHERE id IN (
                         SELECT id FROM tickets WHERE requester_id = ",
            );
            qb.push_bind(requester.user_id);
            qb.push(
                "        UNION ALL
                         SELECT w.ticket_id
                         FROM ticket_watchers w
                         JOIN users u
                           ON u.tenant_id = w.tenant_id AND w.email = lower(trim(u.email))
                         WHERE w.role = 'participant' AND u.id = ",
            );
            qb.push_bind(requester.user_id);
            qb.push(") AND ").push(PORTAL_TICKET_TYPES);
        },
    )
    .await?;
    for item in &mut page.items {
        if let Ok(tt) = TicketType::parse(&item.ticket_type) {
            item.details = schema.filter_portal_details(tt, &item.details);
        }
    }
    Ok(ApiOk(page))
}

/// Create a new `inquiry` or `request` ticket on behalf of the authenticated requester.
#[utoipa::path(
    post,
    path = "/api/v1/portal/tickets",
    operation_id = "portal_create_ticket",
    tag = "portal",
    security(("bearer_auth" = [])),
    request_body = CreatePortalTicketRequest,
    responses(
        (status = 201, description = "Created portal ticket", body = ApiResponse<PortalTicketRecord>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required or inactive account", body = ErrorResponse),
    )
)]
pub async fn create_ticket(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    headers: HeaderMap,
    Json(req): Json<CreatePortalTicketRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let ticket_type = parse_portal_ticket_type(&req.ticket_type)?;
    let title = req.title.trim().to_string();
    if title.is_empty() {
        return Err(ApiError::Validation(
            "'title' must not be empty".to_string(),
        ));
    }
    validate_ticket_title(&title)?;
    let description = req.description.unwrap_or_default();
    validate_ticket_description(&description)?;
    let request_id = extract_request_id(&headers);

    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, requester.tenant_id).await?;

    let priority = match req.priority.as_deref() {
        None => schema.default_priority()?.to_string(),
        Some(raw) => {
            schema.validate_priority(raw, None)?;
            raw.to_string()
        }
    };
    let initial_status = schema.default_initial_status(ticket_type)?.to_string();
    let details = normalize_and_validate_details(&schema, ticket_type, req.details)?;

    let profile: RequesterProfileRow = sqlx::query_as(
        "SELECT email, display_name, is_active
         FROM users
         WHERE id = $1",
    )
    .bind(requester.user_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::Unauthorized)?;
    if !profile.is_active {
        return Err(ApiError::Forbidden);
    }

    crate::tickets::enforce_tenant_ticket_quota(
        &mut tx,
        requester.tenant_id,
        state.config.tenant_max_tickets,
    )
    .await?;

    let ticket_key =
        crate::tickets::next_ticket_key(&mut tx, requester.tenant_id, ticket_type).await?;
    let ticket_id = Uuid::now_v7();

    let insert_sql = format!(
        "INSERT INTO tickets (
             id, ticket_key, ticket_type, title, description, status, priority,
             requester_id, requester_email, requester_name, details, version, is_archived,
             tenant_id
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, 1, FALSE, $12)
         RETURNING {PORTAL_TICKET_COLUMNS}"
    );
    let mut ticket: PortalTicketRecord = sqlx::query_as(&insert_sql)
        .bind(ticket_id)
        .bind(&ticket_key)
        .bind(ticket_type.as_str())
        .bind(&title)
        .bind(&description)
        .bind(&initial_status)
        .bind(&priority)
        .bind(requester.user_id)
        .bind(&profile.email)
        .bind(&profile.display_name)
        .bind(details)
        .bind(requester.tenant_id)
        .fetch_one(&mut *tx)
        .await?;

    let diffs = json!({
        "ticket_key": { "before": null, "after": ticket.ticket_key },
        "ticket_type": { "before": null, "after": ticket.ticket_type },
        "title": { "before": null, "after": ticket.title },
        "description": { "before": null, "after": ticket.description },
        "status": { "before": null, "after": ticket.status },
        "priority": { "before": null, "after": ticket.priority },
        "requester_id": { "before": null, "after": ticket.requester_id },
        "requester_email": { "before": null, "after": ticket.requester_email },
        "requester_name": { "before": null, "after": ticket.requester_name },
        "details": { "before": null, "after": ticket.details },
    });
    crate::tickets::insert_ticket_audit_log(
        &mut tx,
        ticket.id,
        requester.user_id,
        "created",
        &diffs,
        request_id.as_deref(),
    )
    .await?;

    emit_ticket_notifications(
        &mut tx,
        &schema,
        &TicketNotificationContext {
            ticket_id: ticket.id,
            tenant_id: requester.tenant_id,
            ticket_key: &ticket.ticket_key,
            ticket_type,
            title: &ticket.title,
            description: &ticket.description,
            actor_id: requester.user_id,
            current_assignee_id: None,
            current_assignee_group_id: None,
            current_requester_id: ticket.requester_id,
            app_base_url: state.config.app_base_url.as_deref(),
            email_config: &state.config.email_worker,
            max_recipients_per_event: state.config.notification_max_recipients_per_event,
        },
        &TicketNotificationChange {
            ticket_created: true,
            newly_assigned_user_id: None,
            newly_assigned_group_id: None,
            comment_added: None,
            priority_escalated: None,
            status_changed: None,
        },
    )
    .await?;

    let ctx = ApprovalContext {
        schema: &schema,
        config: &state.config,
        actor_id: requester.user_id,
        request_id: request_id.as_deref(),
    };
    approvals::after_status_write(&mut tx, &ctx, requester.tenant_id, ticket_id, true, false)
        .await?;

    tx.commit().await?;

    ticket.details = schema.filter_portal_details(ticket_type, &ticket.details);
    Ok((StatusCode::CREATED, ApiOk(ticket)))
}

/// Fetch an `inquiry`/`request` ticket the requester owns or participates in.
#[utoipa::path(
    get,
    path = "/api/v1/portal/tickets/{id}",
    operation_id = "portal_get_ticket_detail",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID")
    ),
    responses(
        (status = 200, description = "Portal ticket detail", body = ApiResponse<PortalTicketDetailResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found or not accessible to the requester", body = ErrorResponse),
    )
)]
pub async fn get_ticket_detail(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path(ticket_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let ticket_sql = format!(
        "SELECT {PORTAL_TICKET_COLUMNS}
         FROM tickets
         WHERE id = $1
           AND {}",
        portal_access_predicate("tickets", 2)
    );
    let (schema, ticket) = tokio::try_join!(
        TicketSchemaSnapshot::load(&state.pool, requester.tenant_id),
        async {
            sqlx::query_as::<_, PortalTicketRecord>(&ticket_sql)
                .bind(ticket_id)
                .bind(requester.user_id)
                .fetch_optional(&state.pool)
                .await
                .map_err(ApiError::from)
        }
    )?;
    let mut ticket = ticket.ok_or(ApiError::NotFound)?;
    if let Ok(tt) = TicketType::parse(&ticket.ticket_type) {
        ticket.details = schema.filter_portal_details(tt, &ticket.details);
    }

    Ok(ApiOk(PortalTicketDetailResponse { ticket }))
}

/// List the `public` comments of a portal ticket, oldest first by default.
#[utoipa::path(
    get,
    path = "/api/v1/portal/tickets/{id}/comments",
    operation_id = "portal_list_comments",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID"),
        PageParams,
    ),
    responses(
        (status = 200, description = "Public comments only", body = ApiResponse<Page<TicketCommentItem>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found or not accessible to the requester", body = ErrorResponse),
    )
)]
pub async fn list_comments(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path(ticket_id): Path<Uuid>,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<TicketCommentItem>>, ApiError> {
    ensure_portal_ticket(&state.pool, ticket_id, requester.user_id).await?;
    fetch_ticket_comments(
        &state.pool,
        raw_query.as_deref(),
        requester.tenant_id,
        ticket_id,
        true,
    )
    .await
    .map(ApiOk)
}

/// Append a `public` comment to an open portal ticket, auto-resuming `waiting_on_requester` -> `in_progress`.
#[utoipa::path(
    post,
    path = "/api/v1/portal/tickets/{id}/comments",
    operation_id = "portal_add_comment",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID")
    ),
    request_body = CreatePortalCommentRequest,
    responses(
        (status = 201, description = "Created public comment and resulting ticket status", body = ApiResponse<PortalCommentResponse>),
        (status = 400, description = "Validation error or ticket is closed", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found or not accessible to the requester", body = ErrorResponse),
    )
)]
pub async fn add_comment(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path(ticket_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<CreatePortalCommentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let body = req.body.trim().to_string();
    if body.is_empty() {
        return Err(ApiError::Validation("'body' must not be empty".to_string()));
    }
    validate_comment_body(&body)?;
    let request_id = extract_request_id(&headers);

    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, requester.tenant_id).await?;
    let row = lock_portal_ticket(&mut *tx, ticket_id, requester.user_id).await?;
    let ticket_type = TicketType::parse(&row.ticket_type)?;
    if schema.is_closed_status(ticket_type, &row.status) {
        return Err(ApiError::Validation(format!(
            "cannot comment on ticket in closed status '{}'",
            row.status
        )));
    }
    crate::tickets::enforce_ticket_comment_quota(
        &mut tx,
        requester.tenant_id,
        ticket_id,
        state.config.tenant_max_comments_per_ticket,
    )
    .await?;

    let comment_id = Uuid::now_v7();
    let comment: TicketCommentItem = sqlx::query_as(&format!(
        "WITH inserted AS (
             INSERT INTO ticket_comments (id, ticket_id, author_id, visibility, body, is_archived, tenant_id)
             VALUES ($1, $2, $3, 'public', $4, $5, $6)
             RETURNING id, ticket_id, author_id, visibility, body, is_archived, created_at, updated_at
         )
         SELECT {COMMENT_COLUMNS} FROM inserted c JOIN users u ON u.id = c.author_id",
    ))
    .bind(comment_id)
    .bind(ticket_id)
    .bind(requester.user_id)
    .bind(&body)
    .bind(row.is_archived)
    .bind(requester.tenant_id)
    .fetch_one(&mut *tx)
    .await?;

    let comment_diffs = json!({
        "comment_id": { "before": null, "after": comment.id },
        "visibility": { "before": null, "after": "public" },
        "body": { "before": null, "after": comment.body }
    });
    crate::tickets::insert_ticket_audit_log(
        &mut tx,
        ticket_id,
        requester.user_id,
        "comment_added",
        &comment_diffs,
        request_id.as_deref(),
    )
    .await?;

    // A ticket that still needs approval keeps its status; the comment is stored all the same.
    let resumes = row.status == "waiting_on_requester"
        && schema.has_active_open_status(ticket_type, "in_progress")
        && approvals::gate_error(
            &mut tx,
            &schema,
            requester.tenant_id,
            ticket_id,
            ticket_type,
            row.details.as_object().unwrap_or(&Map::new()),
            Some(&row.status),
            "in_progress",
        )
        .await?
        .is_none();
    let (ticket_status, status_changed) = if resumes {
        let next_status = "in_progress";
        sqlx::query(
            "UPDATE tickets
             SET status = $2,
                 version = version + 1,
                 updated_at = NOW()
             WHERE id = $1",
        )
        .bind(ticket_id)
        .bind(next_status)
        .execute(&mut *tx)
        .await?;

        let status_diffs = json!({
            "status": { "before": row.status, "after": next_status }
        });
        crate::tickets::insert_ticket_audit_log(
            &mut tx,
            ticket_id,
            requester.user_id,
            "status_changed",
            &status_diffs,
            request_id.as_deref(),
        )
        .await?;

        (
            next_status.to_string(),
            Some((row.status.as_str(), next_status)),
        )
    } else {
        (row.status.clone(), None)
    };

    emit_ticket_notifications(
        &mut tx,
        &schema,
        &TicketNotificationContext {
            ticket_id,
            tenant_id: requester.tenant_id,
            ticket_key: &row.ticket_key,
            ticket_type,
            title: &row.title,
            description: "",
            actor_id: requester.user_id,
            current_assignee_id: row.assignee_id,
            current_assignee_group_id: row.assignee_group_id,
            current_requester_id: row.requester_id,
            app_base_url: state.config.app_base_url.as_deref(),
            email_config: &state.config.email_worker,
            max_recipients_per_event: state.config.notification_max_recipients_per_event,
        },
        &TicketNotificationChange {
            ticket_created: false,
            newly_assigned_user_id: None,
            newly_assigned_group_id: None,
            comment_added: Some((CommentVisibility::Public, &body)),
            priority_escalated: None,
            status_changed,
        },
    )
    .await?;

    let ctx = ApprovalContext {
        schema: &schema,
        config: &state.config,
        actor_id: requester.user_id,
        request_id: request_id.as_deref(),
    };
    approvals::after_status_write(
        &mut tx,
        &ctx,
        requester.tenant_id,
        ticket_id,
        status_changed.is_some(),
        false,
    )
    .await?;

    tx.commit().await?;

    Ok((
        StatusCode::CREATED,
        ApiOk(PortalCommentResponse {
            comment,
            ticket_status,
        }),
    ))
}

/// Cancel a requester's own `inquiry`/`request` ticket while its status is still `new`.
#[utoipa::path(
    post,
    path = "/api/v1/portal/tickets/{id}/cancel",
    operation_id = "portal_cancel_ticket",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID")
    ),
    responses(
        (status = 200, description = "Cancelled ticket record", body = ApiResponse<PortalTicketRecord>),
        (status = 400, description = "Ticket cannot be cancelled in its current status", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found or not accessible to the requester", body = ErrorResponse),
    )
)]
pub async fn cancel_ticket(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path(ticket_id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let request_id = extract_request_id(&headers);

    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, requester.tenant_id).await?;
    let row = lock_own_portal_ticket(&mut *tx, ticket_id, requester.user_id).await?;
    let ticket_type = TicketType::parse(&row.ticket_type)?;
    if !schema.is_initial_status(ticket_type, &row.status) {
        let initial = schema.default_initial_status(ticket_type).unwrap_or("new");
        return Err(ApiError::Validation(format!(
            "only tickets in '{initial}' status can be cancelled (current status: '{}')",
            row.status
        )));
    }

    let cancel_status = schema.cancel_target_status(ticket_type)?.to_string();
    let update_sql = format!(
        "UPDATE tickets
         SET status = $2,
             closed_at = NOW(),
             version = version + 1,
             updated_at = NOW()
         WHERE id = $1
         RETURNING {PORTAL_TICKET_COLUMNS}"
    );
    let mut updated_ticket: PortalTicketRecord = sqlx::query_as(&update_sql)
        .bind(ticket_id)
        .bind(&cancel_status)
        .fetch_one(&mut *tx)
        .await?;

    let diffs = json!({
        "status": { "before": row.status, "after": cancel_status }
    });
    crate::tickets::insert_ticket_audit_log(
        &mut tx,
        ticket_id,
        requester.user_id,
        "status_changed",
        &diffs,
        request_id.as_deref(),
    )
    .await?;

    emit_ticket_notifications(
        &mut tx,
        &schema,
        &TicketNotificationContext {
            ticket_id,
            tenant_id: requester.tenant_id,
            ticket_key: &row.ticket_key,
            ticket_type,
            title: &row.title,
            description: "",
            actor_id: requester.user_id,
            current_assignee_id: row.assignee_id,
            current_assignee_group_id: row.assignee_group_id,
            current_requester_id: row.requester_id,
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
            status_changed: Some((&row.status, &cancel_status)),
        },
    )
    .await?;

    let ctx = ApprovalContext {
        schema: &schema,
        config: &state.config,
        actor_id: requester.user_id,
        request_id: request_id.as_deref(),
    };
    approvals::after_status_write(&mut tx, &ctx, requester.tenant_id, ticket_id, true, false)
        .await?;

    tx.commit().await?;

    updated_ticket.details = schema.filter_portal_details(ticket_type, &updated_ticket.details);
    Ok(ApiOk(updated_ticket))
}

/// List the participants of one of the requester's own portal tickets, oldest first by default.
///
/// Fields: `id`, `email`, `created_at`.
#[utoipa::path(
    get,
    path = "/api/v1/portal/tickets/{id}/participants",
    operation_id = "portal_list_participants",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID"),
        PageParams
    ),
    responses(
        (status = 200, description = "Participants of the ticket", body = ApiResponse<Page<PortalParticipant>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found or not owned by requester", body = ErrorResponse),
    )
)]
pub async fn list_participants(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path(ticket_id): Path<Uuid>,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<PortalParticipant>>, ApiError> {
    lock_own_portal_ticket(&state.pool, ticket_id, requester.user_id).await?;
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        PARTICIPANT_LIST,
        "created_at",
        "id, email, created_at",
        |qb| {
            qb.push(" FROM ticket_watchers WHERE role = 'participant' AND ticket_id = ");
            qb.push_bind(ticket_id);
        },
    )
    .await
    .map(ApiOk)
}

/// Share one of the requester's own portal tickets with an email address.
///
/// The response is the same whether or not an account uses the address.
#[utoipa::path(
    post,
    path = "/api/v1/portal/tickets/{id}/participants",
    operation_id = "portal_add_participant",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID")
    ),
    request_body = AddPortalParticipantRequest,
    responses(
        (status = 201, description = "Added (or already present) participant", body = ApiResponse<PortalParticipant>),
        (status = 400, description = "Validation error, e.g. an invalid email or the requester's own email", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found or not owned by requester", body = ErrorResponse),
    )
)]
pub async fn add_participant(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path(ticket_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<AddPortalParticipantRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let email = validate_and_normalize_email(&req.email)?;
    let request_id = extract_request_id(&headers);

    let mut tx = state.pool.begin().await?;
    let ticket = lock_own_portal_ticket(&mut *tx, ticket_id, requester.user_id).await?;
    let own_email: String =
        sqlx::query_scalar("SELECT lower(trim(email)) FROM users WHERE id = $1")
            .bind(requester.user_id)
            .fetch_one(&mut *tx)
            .await?;
    if email == own_email {
        return Err(ApiError::Validation(
            "you cannot add your own email as a participant".to_string(),
        ));
    }

    let id = crate::tickets::watchers::add_ticket_participant(
        &mut tx,
        ticket_id,
        ticket.is_archived,
        &email,
        requester.user_id,
        request_id.as_deref(),
    )
    .await?;
    let participant: PortalParticipant =
        sqlx::query_as("SELECT id, email, created_at FROM ticket_watchers WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;

    Ok((StatusCode::CREATED, ApiOk(participant)))
}

/// Stop sharing one of the requester's own portal tickets with a participant.
#[utoipa::path(
    delete,
    path = "/api/v1/portal/tickets/{id}/participants/{participant_id}",
    operation_id = "portal_remove_participant",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID"),
        ("participant_id" = Uuid, Path, description = "Participant ID")
    ),
    responses(
        (status = 204, description = "Participant removed"),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Ticket not owned by requester, or no such participant", body = ErrorResponse),
    )
)]
pub async fn remove_participant(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path((ticket_id, participant_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let request_id = extract_request_id(&headers);

    let mut tx = state.pool.begin().await?;
    lock_own_portal_ticket(&mut *tx, ticket_id, requester.user_id).await?;
    let found: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM ticket_watchers
             WHERE id = $1 AND ticket_id = $2 AND role = 'participant'
         )",
    )
    .bind(participant_id)
    .bind(ticket_id)
    .fetch_one(&mut *tx)
    .await?;
    if !found {
        return Err(ApiError::NotFound);
    }
    crate::tickets::watchers::delete_ticket_watcher(
        &mut tx,
        participant_id,
        requester.user_id,
        request_id.as_deref(),
    )
    .await?;
    tx.commit().await?;

    Ok(StatusCode::NO_CONTENT)
}

fn parse_portal_ticket_type(raw: &str) -> Result<TicketType, ApiError> {
    let parsed = TicketType::parse(raw)?;
    if parsed.is_portal() {
        Ok(parsed)
    } else {
        Err(ApiError::Validation(format!(
            "portal tickets must be 'inquiry' or 'request' (got '{}')",
            parsed.as_str()
        )))
    }
}

fn normalize_and_validate_details(
    schema: &TicketSchemaSnapshot,
    ticket_type: TicketType,
    raw_details: Option<Value>,
) -> Result<Value, ApiError> {
    let raw_map = match raw_details {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(map)) => map,
        Some(_) => {
            return Err(ApiError::Validation(format!(
                "invalid details for ticket type '{}': details must be a JSON object",
                ticket_type.as_str()
            )));
        }
    };

    let mut normalized =
        schema.normalize_and_validate_details_for_create(ticket_type, &raw_map, true)?;

    if ticket_type == TicketType::Inquiry
        && !normalized.contains_key("channel")
        && schema.has_active_detail_option(TicketType::Inquiry, "channel", "portal")
    {
        normalized.insert("channel".to_string(), json!("portal"));
    }

    Ok(Value::Object(normalized))
}

/// Fetch a portal ticket the requester owns or participates in, else [`ApiError::NotFound`].
/// This is the single portal access check for writes; owner-only actions go through
/// [`lock_own_portal_ticket`].
///
/// The row is locked `FOR UPDATE` when `executor` is a transaction; on a pool the lock is
/// released immediately, so it doubles as a plain access check.
pub(crate) async fn lock_portal_ticket<'e>(
    executor: impl PgExecutor<'e>,
    ticket_id: Uuid,
    requester_id: Uuid,
) -> Result<PortalTicketLockRow, ApiError> {
    let sql = format!(
        "SELECT ticket_key, title, requester_id, assignee_id, assignee_group_id,
                ticket_type, status, details, is_archived
         FROM tickets
         WHERE id = $1
           AND {}
         FOR UPDATE",
        portal_access_predicate("tickets", 2)
    );
    sqlx::query_as(&sql)
        .bind(ticket_id)
        .bind(requester_id)
        .fetch_optional(executor)
        .await?
        .ok_or(ApiError::NotFound)
}

/// Answer `404` unless the requester can reach the portal ticket. Takes no lock, unlike
/// [`lock_portal_ticket`], so that reads never wait for each other.
pub(crate) async fn ensure_portal_ticket(
    pool: &PgPool,
    ticket_id: Uuid,
    requester_id: Uuid,
) -> Result<(), ApiError> {
    let sql = format!(
        "SELECT 1 FROM tickets WHERE id = $1 AND {}",
        portal_access_predicate("tickets", 2)
    );
    sqlx::query(&sql)
        .bind(ticket_id)
        .bind(requester_id)
        .fetch_optional(pool)
        .await?
        .map(|_| ())
        .ok_or(ApiError::NotFound)
}

/// [`lock_portal_ticket`] limited to the ticket's own requester (cancelling and managing
/// participants); participants get [`ApiError::NotFound`] like any other stranger.
async fn lock_own_portal_ticket<'e>(
    executor: impl PgExecutor<'e>,
    ticket_id: Uuid,
    requester_id: Uuid,
) -> Result<PortalTicketLockRow, ApiError> {
    let row = lock_portal_ticket(executor, ticket_id, requester_id).await?;
    if row.requester_id == Some(requester_id) {
        Ok(row)
    } else {
        Err(ApiError::NotFound)
    }
}

fn extract_request_id(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}
