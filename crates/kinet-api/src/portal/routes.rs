use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::PgExecutor;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::RequesterUser;
use crate::domain::TicketType;
use crate::error::{ApiError, ErrorResponse};
use crate::response::{ApiOk, ApiResponse};
use crate::schema::TicketSchemaSnapshot;
use crate::tickets::search::TicketCommentItem;
use crate::tickets::{TicketRecord, TICKET_COLUMNS};
use crate::AppState;

/// Build the router for requester-only portal endpoints (`/api/v1/portal/*`).
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/portal/tickets",
            get(list_tickets).post(create_ticket),
        )
        .route("/api/v1/portal/tickets/{id}", get(get_ticket_detail))
        .route("/api/v1/portal/tickets/{id}/comments", post(add_comment))
        .route("/api/v1/portal/tickets/{id}/cancel", post(cancel_ticket))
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

/// List response returned by `GET /api/v1/portal/tickets`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PortalTicketListResponse {
    pub items: Vec<TicketRecord>,
}

/// Detail response returned by `GET /api/v1/portal/tickets/{id}` with public comments and attachments only.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PortalTicketDetailResponse {
    pub ticket: TicketRecord,
    pub comments: Vec<TicketCommentItem>,
    /// Public attachment metadata only; internal attachments are never exposed to requesters.
    pub attachments: Vec<crate::attachments::TicketAttachmentRecord>,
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

/// Ownership-checked ticket state returned by [`lock_own_portal_ticket`].
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct PortalTicketLockRow {
    pub(crate) ticket_type: String,
    pub(crate) status: String,
    pub(crate) is_archived: bool,
}

/// List the authenticated requester's own `inquiry` and `request` tickets newest-first.
#[utoipa::path(
    get,
    path = "/api/v1/portal/tickets",
    operation_id = "portal_list_tickets",
    tag = "portal",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Requester's own inquiry and request tickets", body = ApiResponse<PortalTicketListResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
    )
)]
pub async fn list_tickets(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
) -> Result<impl IntoResponse, ApiError> {
    let schema = TicketSchemaSnapshot::load(&state.pool).await?;
    let sql = format!(
        "SELECT {TICKET_COLUMNS}
         FROM tickets
         WHERE requester_id = $1
           AND {PORTAL_TICKET_TYPES}
         ORDER BY created_at DESC, id DESC"
    );
    let mut items: Vec<TicketRecord> = sqlx::query_as(&sql)
        .bind(requester.user_id)
        .fetch_all(&state.pool)
        .await?;
    for item in &mut items {
        if let Ok(tt) = TicketType::parse(&item.ticket_type) {
            item.details = schema.filter_portal_details(tt, &item.details);
        }
    }

    Ok((StatusCode::OK, ApiOk(PortalTicketListResponse { items })))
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
        (status = 201, description = "Created portal ticket", body = ApiResponse<TicketRecord>),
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
    let description = req.description.unwrap_or_default();
    let request_id = extract_request_id(&headers);

    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx).await?;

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

    let seq_sql = format!("SELECT nextval('{}')", ticket_type.sequence_name());
    let seq_num: i64 = sqlx::query_scalar(&seq_sql).fetch_one(&mut *tx).await?;
    let ticket_key = format!("{}{}", ticket_type.key_prefix(), seq_num);
    let ticket_id = Uuid::now_v7();

    let insert_sql = format!(
        "INSERT INTO tickets (
             id, ticket_key, ticket_type, title, description, status, priority,
             requester_id, requester_email, requester_name, details, version, is_archived
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, 1, FALSE)
         RETURNING {TICKET_COLUMNS}"
    );
    let mut ticket: TicketRecord = sqlx::query_as(&insert_sql)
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

    tx.commit().await?;

    ticket.details = schema.filter_portal_details(ticket_type, &ticket.details);
    Ok((StatusCode::CREATED, ApiOk(ticket)))
}

/// Fetch one of the requester's own `inquiry`/`request` tickets with `public` comments only.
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
        (status = 200, description = "Portal ticket detail with public comments only", body = ApiResponse<PortalTicketDetailResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found or not owned by requester", body = ErrorResponse),
    )
)]
pub async fn get_ticket_detail(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path(ticket_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let ticket_sql = format!(
        "SELECT {TICKET_COLUMNS}
         FROM tickets
         WHERE id = $1
           AND requester_id = $2
           AND {PORTAL_TICKET_TYPES}"
    );
    let (schema, ticket) = tokio::try_join!(TicketSchemaSnapshot::load(&state.pool), async {
        sqlx::query_as::<_, TicketRecord>(&ticket_sql)
            .bind(ticket_id)
            .bind(requester.user_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(ApiError::from)
    })?;
    let mut ticket = ticket.ok_or(ApiError::NotFound)?;
    if let Ok(tt) = TicketType::parse(&ticket.ticket_type) {
        ticket.details = schema.filter_portal_details(tt, &ticket.details);
    }

    // Enforce visibility = 'public' in SQL so internal comments never enter the portal handler.
    let (comments, attachments) = tokio::try_join!(
        sqlx::query_as::<_, TicketCommentItem>(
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
               AND c.visibility = 'public'
             ORDER BY c.created_at ASC, c.id ASC",
        )
        .bind(ticket.id)
        .fetch_all(&state.pool),
        crate::attachments::list_ticket_attachments(&state.pool, ticket.id, true),
    )?;

    Ok((
        StatusCode::OK,
        ApiOk(PortalTicketDetailResponse {
            ticket,
            comments,
            attachments,
        }),
    ))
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
        (status = 404, description = "Ticket not found or not owned by requester", body = ErrorResponse),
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
    let request_id = extract_request_id(&headers);

    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx).await?;
    let row = lock_own_portal_ticket(&mut *tx, ticket_id, requester.user_id).await?;
    let ticket_type = TicketType::parse(&row.ticket_type)?;
    if schema.is_closed_status(ticket_type, &row.status) {
        return Err(ApiError::Validation(format!(
            "cannot comment on ticket in closed status '{}'",
            row.status
        )));
    }

    let comment_id = Uuid::now_v7();
    let comment: TicketCommentItem = sqlx::query_as(
        "WITH inserted AS (
             INSERT INTO ticket_comments (id, ticket_id, author_id, visibility, body, is_archived)
             VALUES ($1, $2, $3, 'public', $4, $5)
             RETURNING id, ticket_id, author_id, visibility, body, is_archived, created_at, updated_at
         )
         SELECT
             i.id,
             i.ticket_id,
             i.author_id,
             u.display_name AS author_display_name,
             i.visibility,
             i.body,
             i.is_archived,
             i.created_at,
             i.updated_at
         FROM inserted i
         JOIN users u ON u.id = i.author_id",
    )
    .bind(comment_id)
    .bind(ticket_id)
    .bind(requester.user_id)
    .bind(&body)
    .bind(row.is_archived)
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

    let ticket_status = if row.status == "waiting_on_requester"
        && schema.has_active_open_status(ticket_type, "in_progress")
    {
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

        next_status.to_string()
    } else {
        row.status
    };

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
        (status = 200, description = "Cancelled ticket record", body = ApiResponse<TicketRecord>),
        (status = 400, description = "Ticket cannot be cancelled in its current status", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found or not owned by requester", body = ErrorResponse),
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
    let schema = TicketSchemaSnapshot::load_tx(&mut tx).await?;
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
         RETURNING {TICKET_COLUMNS}"
    );
    let mut updated_ticket: TicketRecord = sqlx::query_as(&update_sql)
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

    tx.commit().await?;

    updated_ticket.details = schema.filter_portal_details(ticket_type, &updated_ticket.details);
    Ok((StatusCode::OK, ApiOk(updated_ticket)))
}

fn parse_portal_ticket_type(raw: &str) -> Result<TicketType, ApiError> {
    let parsed = TicketType::parse(raw)?;
    if matches!(parsed, TicketType::Inquiry | TicketType::Request) {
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

/// Fetch a ticket only if it is the requester's own `inquiry`/`request`, else
/// [`ApiError::NotFound`]. This is the single portal ownership check.
///
/// The row is locked `FOR UPDATE` when `executor` is a transaction; on a pool the lock is
/// released immediately, so it doubles as a plain ownership check.
pub(crate) async fn lock_own_portal_ticket<'e>(
    executor: impl PgExecutor<'e>,
    ticket_id: Uuid,
    requester_id: Uuid,
) -> Result<PortalTicketLockRow, ApiError> {
    let sql = format!(
        "SELECT ticket_type, status, is_archived
         FROM tickets
         WHERE id = $1
           AND requester_id = $2
           AND {PORTAL_TICKET_TYPES}
         FOR UPDATE"
    );
    sqlx::query_as(&sql)
        .bind(ticket_id)
        .bind(requester_id)
        .fetch_optional(executor)
        .await?
        .ok_or(ApiError::NotFound)
}

fn extract_request_id(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}
