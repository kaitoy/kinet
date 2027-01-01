//! Authenticated REST endpoints for listing, updating, and deleting in-app user notifications.

use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;
use sqlx::{Postgres, QueryBuilder};
use utoipa::IntoParams;
use uuid::Uuid;

use crate::auth::{AuthUser, Role};
use crate::error::{ApiError, ErrorResponse};
use crate::notifications::{
    notification_path, MarkAllReadResponse, NotificationListResponse, NotificationRecord,
    NotificationType, UpdateNotificationRequest,
};
use crate::query::{parse_list_query, FilterOp, FilterSpec, SortSpec};
use crate::response::{ApiOk, ApiResponse};
use crate::tickets::search::escape_ilike_pattern;
use crate::AppState;

/// Columns of `notifications` that a [`NotificationRow`] is read from.
pub(crate) const NOTIFICATION_COLUMNS: &str =
    "id, ticket_id, actor_id, notification_type, title, body, payload, read, created_at";

/// Build the router for authenticated notification endpoints (`/api/v1/notifications*`).
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/notifications", get(list_notifications))
        .route("/api/v1/notifications/read-all", post(mark_all_read))
        .route(
            "/api/v1/notifications/{id}",
            patch(update_notification).delete(delete_notification),
        )
}

/// Query parameters for `GET /api/v1/notifications`.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct NotificationListQuery {
    /// Page size (`1..=1000`, defaults to `20`).
    #[serde(default)]
    pub limit: Option<i64>,
    /// Number of matching records to skip (`>= 0`, defaults to `0`).
    #[serde(default)]
    pub offset: Option<i64>,
    /// Comma-separated sort fields (`id`, `ticket_id`, `notification_type`, `title`, `read`, `created_at` and camelCase aliases); prefix `-` for descending (defaults to `-created_at`).
    #[serde(default)]
    pub s: Option<String>,
    /// Repeatable `field:op:value` filters.
    #[serde(default)]
    pub q: Option<Vec<String>>,
}

/// A stored notification, selected with [`NOTIFICATION_COLUMNS`].
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct NotificationRow {
    pub(crate) id: Uuid,
    ticket_id: Uuid,
    actor_id: Option<Uuid>,
    notification_type: String,
    title: String,
    body: Option<String>,
    payload: Value,
    read: bool,
    pub(crate) created_at: DateTime<Utc>,
}

impl NotificationRow {
    /// The notification as its recipient, who has `role`, gets to see it.
    pub(crate) fn into_record(self, role: Role) -> Result<NotificationRecord, ApiError> {
        let notification_type = NotificationType::parse(&self.notification_type)?;
        Ok(NotificationRecord {
            id: self.id,
            ticket_id: self.ticket_id,
            path: notification_path(notification_type, role, self.ticket_id),
            actor_id: self.actor_id,
            notification_type,
            title: self.title,
            body: self.body,
            payload: self.payload,
            read: self.read,
            created_at: self.created_at,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotificationColumn {
    Id,
    TicketId,
    NotificationType,
    Title,
    Read,
    CreatedAt,
}

impl NotificationColumn {
    fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw {
            "id" => Ok(Self::Id),
            "ticket_id" | "ticketId" => Ok(Self::TicketId),
            "notification_type" | "notificationType" => Ok(Self::NotificationType),
            "title" => Ok(Self::Title),
            "read" => Ok(Self::Read),
            "created_at" | "createdAt" => Ok(Self::CreatedAt),
            other => Err(ApiError::Validation(format!("unknown field '{other}'"))),
        }
    }

    const fn sql_column(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::TicketId => "ticket_id",
            Self::NotificationType => "notification_type",
            Self::Title => "title",
            Self::Read => "read",
            Self::CreatedAt => "created_at",
        }
    }
}

/// List notifications for the authenticated user with optional filtering, sorting, and pagination.
#[utoipa::path(
    get,
    path = "/api/v1/notifications",
    operation_id = "notifications_list",
    tag = "notifications",
    security(("bearer_auth" = [])),
    params(NotificationListQuery),
    responses(
        (status = 200, description = "Paginated list of notifications for the authenticated user", body = ApiResponse<NotificationListResponse>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
    )
)]
pub async fn list_notifications(
    State(state): State<AppState>,
    auth_user: AuthUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<NotificationListResponse>, ApiError> {
    let list_query = parse_list_query(raw_query.as_deref())?;
    if !list_query.fields.is_empty() {
        return Err(ApiError::Validation(
            "unsupported query parameter 'field'".to_string(),
        ));
    }

    let parsed_filters: Vec<(NotificationColumn, &FilterSpec)> = list_query
        .filters
        .iter()
        .map(|spec| Ok((NotificationColumn::parse(&spec.field)?, spec)))
        .collect::<Result<_, ApiError>>()?;

    let parsed_sort: Vec<(NotificationColumn, &SortSpec)> = list_query
        .sort
        .iter()
        .map(|spec| Ok((NotificationColumn::parse(&spec.field)?, spec)))
        .collect::<Result<_, ApiError>>()?;

    let mut count_qb =
        QueryBuilder::<Postgres>::new("SELECT COUNT(*) FROM notifications WHERE user_id = ");
    count_qb.push_bind(auth_user.user_id);
    for &(col, spec) in &parsed_filters {
        apply_notification_filter(&mut count_qb, col, spec)?;
    }

    let mut select_qb = QueryBuilder::<Postgres>::new(format!(
        "SELECT {NOTIFICATION_COLUMNS} FROM notifications WHERE user_id = "
    ));
    select_qb.push_bind(auth_user.user_id);
    for &(col, spec) in &parsed_filters {
        apply_notification_filter(&mut select_qb, col, spec)?;
    }
    apply_notification_sort(&mut select_qb, &parsed_sort);
    select_qb.push(" LIMIT ");
    select_qb.push_bind(list_query.limit);
    select_qb.push(" OFFSET ");
    select_qb.push_bind(list_query.offset);

    let total: i64 = count_qb.build_query_scalar().fetch_one(&state.pool).await?;
    let unread_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications WHERE user_id = $1 AND read = FALSE",
    )
    .bind(auth_user.user_id)
    .fetch_one(&state.pool)
    .await?;

    let rows: Vec<NotificationRow> = select_qb.build_query_as().fetch_all(&state.pool).await?;
    let items = rows
        .into_iter()
        .map(|row| row.into_record(auth_user.role))
        .collect::<Result<Vec<_>, _>>()?;

    Ok(ApiOk(NotificationListResponse {
        items,
        total,
        unread_count,
        limit: list_query.limit,
        offset: list_query.offset,
    }))
}

/// Mark a single notification belonging to the authenticated user as read or unread.
#[utoipa::path(
    patch,
    path = "/api/v1/notifications/{id}",
    operation_id = "notifications_update",
    tag = "notifications",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Notification UUID"),
    ),
    request_body = UpdateNotificationRequest,
    responses(
        (status = 200, description = "Updated notification record", body = ApiResponse<NotificationRecord>),
        (status = 400, description = "Invalid request body", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 404, description = "Notification not found", body = ErrorResponse),
    )
)]
pub async fn update_notification(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateNotificationRequest>,
) -> Result<ApiOk<NotificationRecord>, ApiError> {
    let sql = format!(
        "UPDATE notifications
         SET read = $3
         WHERE id = $1 AND user_id = $2
         RETURNING {NOTIFICATION_COLUMNS}"
    );
    let row: NotificationRow = sqlx::query_as(&sql)
        .bind(id)
        .bind(auth_user.user_id)
        .bind(req.read)
        .fetch_optional(&state.pool)
        .await?
        .ok_or(ApiError::NotFound)?;

    Ok(ApiOk(row.into_record(auth_user.role)?))
}

/// Mark all unread notifications belonging to the authenticated user as read.
#[utoipa::path(
    post,
    path = "/api/v1/notifications/read-all",
    operation_id = "notifications_mark_all_read",
    tag = "notifications",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Count of notifications marked read", body = ApiResponse<MarkAllReadResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
    )
)]
pub async fn mark_all_read(
    State(state): State<AppState>,
    auth_user: AuthUser,
) -> Result<ApiOk<MarkAllReadResponse>, ApiError> {
    let result = sqlx::query(
        "UPDATE notifications
         SET read = TRUE
         WHERE user_id = $1 AND read = FALSE",
    )
    .bind(auth_user.user_id)
    .execute(&state.pool)
    .await?;

    Ok(ApiOk(MarkAllReadResponse {
        updated_count: result.rows_affected() as i64,
    }))
}

/// Delete a single notification belonging to the authenticated user.
#[utoipa::path(
    delete,
    path = "/api/v1/notifications/{id}",
    operation_id = "notifications_delete",
    tag = "notifications",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Notification UUID"),
    ),
    responses(
        (status = 204, description = "Notification deleted"),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 404, description = "Notification not found", body = ErrorResponse),
    )
)]
pub async fn delete_notification(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let result = sqlx::query(
        "DELETE FROM notifications
         WHERE id = $1 AND user_id = $2",
    )
    .bind(id)
    .bind(auth_user.user_id)
    .execute(&state.pool)
    .await?;

    if result.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }

    Ok(StatusCode::NO_CONTENT)
}

fn apply_notification_filter(
    qb: &mut QueryBuilder<'_, Postgres>,
    col: NotificationColumn,
    spec: &FilterSpec,
) -> Result<(), ApiError> {
    let expr = col.sql_column();
    match col {
        NotificationColumn::Id | NotificationColumn::TicketId => match spec.op {
            FilterOp::Eq | FilterOp::Ne => {
                let parsed = Uuid::parse_str(spec.value.trim()).map_err(|_| {
                    ApiError::Validation(format!(
                        "invalid UUID '{}' for field '{}'",
                        spec.value, spec.field
                    ))
                })?;
                qb.push(" AND ");
                qb.push(expr);
                qb.push(if spec.op == FilterOp::Eq {
                    " = "
                } else {
                    " <> "
                });
                qb.push_bind(parsed);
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
            other => {
                return Err(unsupported_op_error(&spec.field, other));
            }
        },
        NotificationColumn::NotificationType => match spec.op {
            FilterOp::Eq | FilterOp::Ne => {
                let parsed = NotificationType::parse(spec.value.trim())?;
                qb.push(" AND ");
                qb.push(expr);
                qb.push(if spec.op == FilterOp::Eq {
                    " = "
                } else {
                    " <> "
                });
                qb.push_bind(parsed.as_str().to_string());
            }
            FilterOp::In => {
                let values: Vec<String> = spec
                    .value
                    .split(',')
                    .map(|raw| NotificationType::parse(raw.trim()).map(|t| t.as_str().to_string()))
                    .collect::<Result<_, _>>()?;
                qb.push(" AND ");
                qb.push(expr);
                qb.push(" = ANY(");
                qb.push_bind(values);
                qb.push(")");
            }
            other => {
                return Err(unsupported_op_error(&spec.field, other));
            }
        },
        NotificationColumn::Title => match spec.op {
            FilterOp::Eq | FilterOp::Ne => {
                qb.push(" AND ");
                qb.push(expr);
                qb.push(if spec.op == FilterOp::Eq {
                    " = "
                } else {
                    " <> "
                });
                qb.push_bind(spec.value.clone());
            }
            FilterOp::Like => {
                qb.push(" AND ");
                qb.push(expr);
                qb.push(" ILIKE ");
                qb.push_bind(escape_ilike_pattern(&spec.value));
                qb.push(r" ESCAPE '\'");
            }
            other => {
                return Err(unsupported_op_error(&spec.field, other));
            }
        },
        NotificationColumn::Read => match spec.op {
            FilterOp::Eq | FilterOp::Ne => {
                let parsed = parse_bool_case_insensitive(&spec.value, &spec.field)?;
                qb.push(" AND ");
                qb.push(expr);
                qb.push(if spec.op == FilterOp::Eq {
                    " = "
                } else {
                    " <> "
                });
                qb.push_bind(parsed);
            }
            other => {
                return Err(unsupported_op_error(&spec.field, other));
            }
        },
        NotificationColumn::CreatedAt => match spec.op {
            FilterOp::Eq
            | FilterOp::Ne
            | FilterOp::Lt
            | FilterOp::Lte
            | FilterOp::Gt
            | FilterOp::Gte => {
                let ts = parse_rfc3339_utc(spec.value.trim(), &spec.field)?;
                qb.push(" AND ");
                qb.push(expr);
                qb.push(sql_comparison_op(spec.op));
                qb.push_bind(ts);
            }
            other => {
                return Err(unsupported_op_error(&spec.field, other));
            }
        },
    }

    Ok(())
}

fn apply_notification_sort(
    qb: &mut QueryBuilder<'_, Postgres>,
    parsed_sort: &[(NotificationColumn, &SortSpec)],
) {
    if parsed_sort.is_empty() {
        qb.push(" ORDER BY created_at DESC, id DESC");
        return;
    }

    qb.push(" ORDER BY ");
    let mut has_id = false;
    for (idx, (col, spec)) in parsed_sort.iter().enumerate() {
        if idx > 0 {
            qb.push(", ");
        }
        if *col == NotificationColumn::Id {
            has_id = true;
        }
        qb.push(col.sql_column());
        qb.push(if spec.descending { " DESC" } else { " ASC" });
    }
    if !has_id {
        let tie_dir = if parsed_sort.last().is_some_and(|(_, spec)| spec.descending) {
            " DESC"
        } else {
            " ASC"
        };
        qb.push(", id");
        qb.push(tie_dir);
    }
}

fn parse_bool_case_insensitive(raw: &str, field: &str) -> Result<bool, ApiError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(ApiError::Validation(format!(
            "invalid boolean '{raw}' for field '{field}'; expected 'true' or 'false'"
        ))),
    }
}

pub(super) fn parse_rfc3339_utc(raw: &str, field: &str) -> Result<DateTime<Utc>, ApiError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|_| {
            ApiError::Validation(format!(
                "invalid RFC 3339 timestamp '{raw}' for field '{field}'"
            ))
        })
}

pub(super) fn sql_comparison_op(op: FilterOp) -> &'static str {
    match op {
        FilterOp::Eq => " = ",
        FilterOp::Ne => " <> ",
        FilterOp::Lt => " < ",
        FilterOp::Lte => " <= ",
        FilterOp::Gt => " > ",
        FilterOp::Gte => " >= ",
        FilterOp::Like | FilterOp::In => unreachable!("handled explicitly by caller"),
    }
}

pub(super) fn unsupported_op_error(field: &str, op: FilterOp) -> ApiError {
    let op_name = match op {
        FilterOp::Eq => "eq",
        FilterOp::Ne => "ne",
        FilterOp::Lt => "lt",
        FilterOp::Lte => "lte",
        FilterOp::Gt => "gt",
        FilterOp::Gte => "gte",
        FilterOp::Like => "like",
        FilterOp::In => "in",
    };
    ApiError::Validation(format!(
        "unsupported operator '{op_name}' for field '{field}'"
    ))
}
