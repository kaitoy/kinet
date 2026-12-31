//! Admin management of custom ticket queues (`/api/v1/ticket-queues*`).
//!
//! A queue is a named, saved subset of the Operator Workbench list filters. Queues are replicated
//! to the workbench through PowerSync and evaluated locally; these endpoints are the only write
//! path. Queues with a `group_id` are shown only to members of that group.

use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, patch};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::AdminUser;
use crate::domain::ticket::TicketType;
use crate::error::{ApiError, ErrorResponse};
use crate::groups::{validate_description, validate_name};
use crate::query::{fetch_page, ColumnKind, ListColumn, Page, PageParams};
use crate::response::{ApiOk, ApiResponse};
use crate::AppState;

const MAX_FILTER_VALUE_CHARS: usize = 100;
const QUEUE_COLUMNS: &str = "id, name, description, group_id, filter_definition, \
                             display_order, is_active, created_at, updated_at";

/// Fields clients can filter and sort the list by.
const QUEUE_LIST: &[ListColumn] = &[
    ListColumn::new("id", "id", ColumnKind::Uuid),
    ListColumn::new("name", "name", ColumnKind::Text).sorted_by("lower(name)"),
    ListColumn::new("group_id", "group_id", ColumnKind::Uuid),
    ListColumn::new("display_order", "display_order", ColumnKind::Int),
    ListColumn::new("is_active", "is_active", ColumnKind::Bool),
];

/// Build the router for admin ticket queue management endpoints.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/ticket-queues", get(list_queues).post(create_queue))
        .route(
            "/api/v1/ticket-queues/{id}",
            patch(update_queue).delete(delete_queue),
        )
}

/// Ticket queue record returned by admin queue endpoints.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct TicketQueueResponse {
    /// Queue UUID.
    pub id: Uuid,
    /// Display name.
    pub name: String,
    /// Free-form description.
    pub description: String,
    /// User group whose members see the queue; `null` shows it to every operator.
    pub group_id: Option<Uuid>,
    /// Saved list filters: any of `ticketType`, `status`, `priority`, `assigneeId`,
    /// `assigneeGroupId`, each a string (`assigneeId`/`assigneeGroupId` accept `unassigned`).
    #[schema(value_type = Object)]
    pub filter_definition: Value,
    /// Ascending sidebar position; ties are ordered by name.
    pub display_order: i32,
    /// Whether the queue is shown in the sidebar.
    pub is_active: bool,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Last update timestamp.
    pub updated_at: DateTime<Utc>,
}

/// Request payload for `POST /api/v1/ticket-queues`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateTicketQueueRequest {
    /// Display name (trimmed, 1..=200 characters).
    pub name: String,
    /// Optional description (up to 2000 characters).
    #[serde(default)]
    pub description: Option<String>,
    /// User group whose members see the queue; omit or `null` to show it to every operator.
    #[serde(default)]
    pub group_id: Option<Uuid>,
    /// Saved list filters (see [`TicketQueueResponse::filter_definition`]); defaults to `{}`.
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub filter_definition: Option<Value>,
    /// Sidebar position (default 0).
    #[serde(default)]
    pub display_order: Option<i32>,
}

/// Request payload for `PATCH /api/v1/ticket-queues/{id}`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateTicketQueueRequest {
    /// Updated display name.
    #[serde(default)]
    pub name: Option<String>,
    /// Updated description.
    #[serde(default)]
    pub description: Option<String>,
    /// Updated visibility group; `null` shows the queue to every operator, omit to keep it.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<Uuid>, nullable)]
    pub group_id: Option<Option<Uuid>>,
    /// Replacement saved list filters.
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub filter_definition: Option<Value>,
    /// Updated sidebar position.
    #[serde(default)]
    pub display_order: Option<i32>,
    /// Updated active status; inactive queues are hidden from the sidebar.
    #[serde(default)]
    pub is_active: Option<bool>,
}

/// List ticket queues, in sidebar order by default. Fields: `id`, `name`, `group_id`, `display_order`, `is_active`.
#[utoipa::path(
    get,
    path = "/api/v1/ticket-queues",
    operation_id = "ticket_queues_list",
    tag = "queues",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "One page of the list", body = ApiResponse<Page<TicketQueueResponse>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn list_queues(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<TicketQueueResponse>>, ApiError> {
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        QUEUE_LIST,
        "display_order,name",
        QUEUE_COLUMNS,
        |qb| {
            qb.push(" FROM ticket_queues WHERE tenant_id = ");
            qb.push_bind(admin.tenant_id);
        },
    )
    .await
    .map(ApiOk)
}

/// Create a ticket queue.
#[utoipa::path(
    post,
    path = "/api/v1/ticket-queues",
    operation_id = "ticket_queues_create",
    tag = "queues",
    security(("bearer_auth" = [])),
    request_body = CreateTicketQueueRequest,
    responses(
        (status = 201, description = "Created ticket queue", body = ApiResponse<TicketQueueResponse>),
        (status = 400, description = "Validation error or unknown group", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn create_queue(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<CreateTicketQueueRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let name = validate_name(&req.name)?;
    let description = validate_description(req.description.as_deref().unwrap_or(""))?;
    let filter = validate_filter(
        req.filter_definition
            .unwrap_or_else(|| Value::Object(Default::default())),
    )?;

    let queue: TicketQueueResponse = sqlx::query_as(&format!(
        "INSERT INTO ticket_queues
             (id, name, description, group_id, filter_definition, display_order, tenant_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         RETURNING {QUEUE_COLUMNS}"
    ))
    .bind(Uuid::now_v7())
    .bind(&name)
    .bind(&description)
    .bind(req.group_id)
    .bind(&filter)
    .bind(req.display_order.unwrap_or(0))
    .bind(admin.tenant_id)
    .fetch_one(&state.pool)
    .await
    .map_err(map_group_fk)?;

    Ok((StatusCode::CREATED, ApiOk(queue)))
}

/// Update a ticket queue's name, description, visibility group, filters, order, or active status.
#[utoipa::path(
    patch,
    path = "/api/v1/ticket-queues/{id}",
    operation_id = "ticket_queues_update",
    tag = "queues",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Queue UUID")),
    request_body = UpdateTicketQueueRequest,
    responses(
        (status = 200, description = "Updated ticket queue", body = ApiResponse<TicketQueueResponse>),
        (status = 400, description = "Validation error or unknown group", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Queue not found", body = ErrorResponse),
    )
)]
pub async fn update_queue(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(queue_id): Path<Uuid>,
    Json(req): Json<UpdateTicketQueueRequest>,
) -> Result<impl IntoResponse, ApiError> {
    if req.name.is_none()
        && req.description.is_none()
        && req.group_id.is_none()
        && req.filter_definition.is_none()
        && req.display_order.is_none()
        && req.is_active.is_none()
    {
        return Err(ApiError::Validation(
            "at least one field must be provided".to_string(),
        ));
    }
    let name = req.name.as_deref().map(validate_name).transpose()?;
    let description = req
        .description
        .as_deref()
        .map(validate_description)
        .transpose()?;
    let filter = req.filter_definition.map(validate_filter).transpose()?;

    let queue: Option<TicketQueueResponse> = sqlx::query_as(&format!(
        "UPDATE ticket_queues
         SET name = COALESCE($2, name),
             description = COALESCE($3, description),
             group_id = CASE WHEN $4 THEN $5 ELSE group_id END,
             filter_definition = COALESCE($6, filter_definition),
             display_order = COALESCE($7, display_order),
             is_active = COALESCE($8, is_active),
             updated_at = NOW()
         WHERE id = $1 AND tenant_id = $9
         RETURNING {QUEUE_COLUMNS}"
    ))
    .bind(queue_id)
    .bind(&name)
    .bind(&description)
    .bind(req.group_id.is_some())
    .bind(req.group_id.flatten())
    .bind(&filter)
    .bind(req.display_order)
    .bind(req.is_active)
    .bind(admin.tenant_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(map_group_fk)?;

    Ok(ApiOk(queue.ok_or(ApiError::NotFound)?))
}

/// Delete a ticket queue.
#[utoipa::path(
    delete,
    path = "/api/v1/ticket-queues/{id}",
    operation_id = "ticket_queues_delete",
    tag = "queues",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Queue UUID")),
    responses(
        (status = 204, description = "Queue deleted"),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Queue not found", body = ErrorResponse),
    )
)]
pub async fn delete_queue(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(queue_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let result = sqlx::query("DELETE FROM ticket_queues WHERE id = $1 AND tenant_id = $2")
        .bind(queue_id)
        .bind(admin.tenant_id)
        .execute(&state.pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

fn map_group_fk(err: sqlx::Error) -> ApiError {
    match &err {
        sqlx::Error::Database(db_err) if db_err.code().as_deref() == Some("23503") => {
            ApiError::Validation("group_id does not reference an existing user group".to_string())
        }
        _ => err.into(),
    }
}

/// Deserialize a field that is present as `Some`, so `#[serde(default)]` leaves an absent field as
/// `None`. `null` is a value if `T` is an `Option`, and an error otherwise.
pub(crate) fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// Accept only the allow-listed list filter keys, each with a non-empty string value.
fn validate_filter(filter: Value) -> Result<Value, ApiError> {
    let invalid = |msg: String| Err(ApiError::Validation(msg));
    let Value::Object(map) = &filter else {
        return invalid("filter_definition must be an object".to_string());
    };
    for (key, value) in map {
        let Some(text) = value
            .as_str()
            .filter(|s| !s.is_empty() && s.chars().count() <= MAX_FILTER_VALUE_CHARS)
        else {
            return invalid(format!(
                "filter_definition.{key} must be a 1..={MAX_FILTER_VALUE_CHARS} character string"
            ));
        };
        let ok = match key.as_str() {
            "ticketType" => TicketType::parse(text).is_ok(),
            "assigneeId" | "assigneeGroupId" => {
                text == "unassigned" || Uuid::parse_str(text).is_ok()
            }
            "status" | "priority" => true,
            _ => return invalid(format!("filter_definition.{key} is not a supported filter")),
        };
        if !ok {
            return invalid(format!("filter_definition.{key} has an invalid value"));
        }
    }
    Ok(filter)
}

#[cfg(test)]
mod tests {
    use super::validate_filter;
    use serde_json::json;

    #[test]
    fn filter_validation() {
        for ok in [
            json!({}),
            json!({ "ticketType": "incident", "status": "new", "priority": "high" }),
            json!({ "assigneeId": "unassigned", "assigneeGroupId": "01950000-0000-7000-8000-0000000000a1" }),
        ] {
            assert!(
                validate_filter(ok.clone()).is_ok(),
                "{ok} should be accepted"
            );
        }
        for bad in [
            json!([]),
            json!({ "sort": "x" }),
            json!({ "ticketType": "bug" }),
            json!({ "status": "" }),
            json!({ "status": 1 }),
            json!({ "assigneeId": "me" }),
        ] {
            assert!(
                validate_filter(bad.clone()).is_err(),
                "{bad} should be rejected"
            );
        }
    }
}
