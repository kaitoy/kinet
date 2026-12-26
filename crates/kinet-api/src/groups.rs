//! Admin management of operator user groups (`/api/v1/user-groups*`).
//!
//! Groups are replicated to the Operator Workbench through PowerSync; these endpoints are the
//! only write path. Members must be `operator` or `admin` users.

use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, patch, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::routes::is_unique_violation;
use crate::auth::{AdminUser, Role};
use crate::error::{ApiError, ErrorResponse};
use crate::query::{fetch_page, ColumnKind, ListColumn, Page, PageParams};
use crate::response::{ApiOk, ApiResponse};
use crate::AppState;

const MAX_NAME_CHARS: usize = 200;
const MAX_SLUG_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 2000;
const GROUP_COLUMNS: &str =
    "g.id, g.name, g.slug, g.description, g.is_active, g.created_at, g.updated_at,
     COALESCE((SELECT array_agg(m.user_id ORDER BY m.created_at)
               FROM user_group_members m WHERE m.group_id = g.id), '{}') AS member_ids";

/// Fields clients can filter and sort the list by.
const GROUP_LIST: &[ListColumn] = &[
    ListColumn::new("id", "g.id", ColumnKind::Uuid),
    ListColumn::new("name", "g.name", ColumnKind::Text).sorted_by("lower(g.name)"),
    ListColumn::new("slug", "g.slug", ColumnKind::Text),
    ListColumn::new("is_active", "g.is_active", ColumnKind::Bool),
];

/// Build the router for admin user group management endpoints.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/user-groups", get(list_groups).post(create_group))
        .route("/api/v1/user-groups/{id}", patch(update_group))
        .route(
            "/api/v1/user-groups/{id}/members/{user_id}",
            put(add_member).delete(remove_member),
        )
}

/// User group record returned by admin group endpoints.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct UserGroupResponse {
    /// Group UUID.
    pub id: Uuid,
    /// Display name.
    pub name: String,
    /// Unique lowercase kebab-case identifier.
    pub slug: String,
    /// Free-form description.
    pub description: String,
    /// Whether the group can receive new ticket assignments.
    pub is_active: bool,
    /// Member user UUIDs in the order they were added.
    pub member_ids: Vec<Uuid>,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Last update timestamp.
    pub updated_at: DateTime<Utc>,
}

/// Request payload for `POST /api/v1/user-groups`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateUserGroupRequest {
    /// Display name (trimmed, 1..=200 characters).
    pub name: String,
    /// Unique lowercase kebab-case identifier (1..=64 characters).
    pub slug: String,
    /// Optional description (up to 2000 characters).
    #[serde(default)]
    pub description: Option<String>,
}

/// Request payload for `PATCH /api/v1/user-groups/{id}`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateUserGroupRequest {
    /// Updated display name.
    #[serde(default)]
    pub name: Option<String>,
    /// Updated slug.
    #[serde(default)]
    pub slug: Option<String>,
    /// Updated description.
    #[serde(default)]
    pub description: Option<String>,
    /// Updated active status; inactive groups keep existing assignments but accept no new ones.
    #[serde(default)]
    pub is_active: Option<bool>,
}

/// List user groups. Fields: `id`, `name`, `slug`, `is_active`.
#[utoipa::path(
    get,
    path = "/api/v1/user-groups",
    operation_id = "user_groups_list",
    tag = "users",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "One page of the list", body = ApiResponse<Page<UserGroupResponse>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn list_groups(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<UserGroupResponse>>, ApiError> {
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        GROUP_LIST,
        "name",
        GROUP_COLUMNS,
        |qb| {
            qb.push(" FROM user_groups g WHERE g.tenant_id = ");
            qb.push_bind(admin.tenant_id);
        },
    )
    .await
    .map(ApiOk)
}

/// Create a user group.
#[utoipa::path(
    post,
    path = "/api/v1/user-groups",
    operation_id = "user_groups_create",
    tag = "users",
    security(("bearer_auth" = [])),
    request_body = CreateUserGroupRequest,
    responses(
        (status = 201, description = "Created user group", body = ApiResponse<UserGroupResponse>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 409, description = "Duplicate slug", body = ErrorResponse),
    )
)]
pub async fn create_group(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<CreateUserGroupRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let name = validate_name(&req.name)?;
    let slug = validate_slug(&req.slug, MAX_SLUG_CHARS)?;
    let description = validate_description(req.description.as_deref().unwrap_or(""))?;
    let id = Uuid::now_v7();

    let group: UserGroupResponse = sqlx::query_as(&format!(
        "INSERT INTO user_groups AS g (id, name, slug, description, tenant_id) VALUES ($1, $2, $3, $4, $5)
         RETURNING {GROUP_COLUMNS}"
    ))
    .bind(id)
    .bind(&name)
    .bind(&slug)
    .bind(&description)
    .bind(admin.tenant_id)
    .fetch_one(&state.pool)
    .await
    .map_err(|err| map_slug_conflict(err, &slug))?;

    Ok((StatusCode::CREATED, ApiOk(group)))
}

/// Update a user group's name, slug, description, or active status.
#[utoipa::path(
    patch,
    path = "/api/v1/user-groups/{id}",
    operation_id = "user_groups_update",
    tag = "users",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Group UUID")),
    request_body = UpdateUserGroupRequest,
    responses(
        (status = 200, description = "Updated user group", body = ApiResponse<UserGroupResponse>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Group not found", body = ErrorResponse),
        (status = 409, description = "Duplicate slug", body = ErrorResponse),
    )
)]
pub async fn update_group(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(group_id): Path<Uuid>,
    Json(req): Json<UpdateUserGroupRequest>,
) -> Result<impl IntoResponse, ApiError> {
    if req.name.is_none()
        && req.slug.is_none()
        && req.description.is_none()
        && req.is_active.is_none()
    {
        return Err(ApiError::Validation(
            "at least one field must be provided".to_string(),
        ));
    }
    let name = req.name.as_deref().map(validate_name).transpose()?;
    let slug = req
        .slug
        .as_deref()
        .map(|slug| validate_slug(slug, MAX_SLUG_CHARS))
        .transpose()?;
    let description = req
        .description
        .as_deref()
        .map(validate_description)
        .transpose()?;

    let group: Option<UserGroupResponse> = sqlx::query_as(&format!(
        "UPDATE user_groups AS g
         SET name = COALESCE($2, name),
             slug = COALESCE($3, slug),
             description = COALESCE($4, description),
             is_active = COALESCE($5, is_active),
             updated_at = NOW()
         WHERE g.id = $1 AND g.tenant_id = $6
         RETURNING {GROUP_COLUMNS}"
    ))
    .bind(group_id)
    .bind(&name)
    .bind(&slug)
    .bind(&description)
    .bind(req.is_active)
    .bind(admin.tenant_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(|err| map_slug_conflict(err, slug.as_deref().unwrap_or_default()))?;

    Ok(ApiOk(group.ok_or(ApiError::NotFound)?))
}

/// Add an operator or admin user to a group. Adding an existing member is a no-op.
#[utoipa::path(
    put,
    path = "/api/v1/user-groups/{id}/members/{user_id}",
    operation_id = "user_groups_add_member",
    tag = "users",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Group UUID"),
        ("user_id" = Uuid, Path, description = "User UUID")
    ),
    responses(
        (status = 200, description = "Group after the change", body = ApiResponse<UserGroupResponse>),
        (status = 400, description = "User is a requester", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Group or user not found", body = ErrorResponse),
    )
)]
pub async fn add_member(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path((group_id, user_id)): Path<(Uuid, Uuid)>,
) -> Result<impl IntoResponse, ApiError> {
    let mut tx = state.pool.begin().await?;
    // Lock the user row so a concurrent demotion to requester cannot slip a requester into a group.
    let role: String =
        sqlx::query_scalar("SELECT role FROM users WHERE id = $1 AND tenant_id = $2 FOR SHARE")
            .bind(user_id)
            .bind(admin.tenant_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(ApiError::NotFound)?;
    if !Role::parse(&role)?.is_workbench_role() {
        return Err(ApiError::Validation(
            "only operator or admin users can be group members".to_string(),
        ));
    }
    let group_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM user_groups WHERE id = $1 AND tenant_id = $2)",
    )
    .bind(group_id)
    .bind(admin.tenant_id)
    .fetch_one(&mut *tx)
    .await?;
    if !group_exists {
        return Err(ApiError::NotFound);
    }
    sqlx::query(
        "INSERT INTO user_group_members (id, group_id, user_id, tenant_id) VALUES ($1, $2, $3, $4)
         ON CONFLICT (group_id, user_id) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(group_id)
    .bind(user_id)
    .bind(admin.tenant_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(ApiOk(fetch_group(&state, admin.tenant_id, group_id).await?))
}

/// Remove a user from a group. Removing a non-member is a no-op.
#[utoipa::path(
    delete,
    path = "/api/v1/user-groups/{id}/members/{user_id}",
    operation_id = "user_groups_remove_member",
    tag = "users",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Group UUID"),
        ("user_id" = Uuid, Path, description = "User UUID")
    ),
    responses(
        (status = 200, description = "Group after the change", body = ApiResponse<UserGroupResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Group not found", body = ErrorResponse),
    )
)]
pub async fn remove_member(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path((group_id, user_id)): Path<(Uuid, Uuid)>,
) -> Result<impl IntoResponse, ApiError> {
    sqlx::query(
        "DELETE FROM user_group_members WHERE group_id = $1 AND user_id = $2 AND tenant_id = $3",
    )
    .bind(group_id)
    .bind(user_id)
    .bind(admin.tenant_id)
    .execute(&state.pool)
    .await?;
    Ok(ApiOk(fetch_group(&state, admin.tenant_id, group_id).await?))
}

async fn fetch_group(
    state: &AppState,
    tenant_id: Uuid,
    group_id: Uuid,
) -> Result<UserGroupResponse, ApiError> {
    sqlx::query_as(&format!(
        "SELECT {GROUP_COLUMNS} FROM user_groups g WHERE g.id = $1 AND g.tenant_id = $2"
    ))
    .bind(group_id)
    .bind(tenant_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)
}

fn map_slug_conflict(err: sqlx::Error, slug: &str) -> ApiError {
    if is_unique_violation(&err) {
        ApiError::BusinessConflict(format!("a user group with slug '{slug}' already exists"))
    } else {
        err.into()
    }
}

pub(crate) fn validate_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();
    let len = name.chars().count();
    if len == 0 || len > MAX_NAME_CHARS {
        return Err(ApiError::Validation(format!(
            "name must be 1..={MAX_NAME_CHARS} characters"
        )));
    }
    Ok(name.to_string())
}

pub(crate) fn validate_slug(raw: &str, max_chars: usize) -> Result<String, ApiError> {
    let slug = raw.trim();
    let valid = !slug.is_empty()
        && slug.len() <= max_chars
        && slug.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        });
    if !valid {
        return Err(ApiError::Validation(format!(
            "slug must be 1..={max_chars} lowercase letters, digits, and single hyphens"
        )));
    }
    Ok(slug.to_string())
}

pub(crate) fn validate_description(raw: &str) -> Result<String, ApiError> {
    let description = raw.trim();
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(ApiError::Validation(format!(
            "description must be at most {MAX_DESCRIPTION_CHARS} characters"
        )));
    }
    Ok(description.to_string())
}

#[cfg(test)]
mod tests {
    use super::{validate_slug, MAX_SLUG_CHARS};

    #[test]
    fn slug_validation() {
        for ok in ["infra", "service-desk", "l2-network"] {
            assert_eq!(validate_slug(ok, MAX_SLUG_CHARS).unwrap(), ok);
        }
        for bad in ["", "Infra", "a--b", "-a", "a-", "a b", "ä"] {
            assert!(
                validate_slug(bad, MAX_SLUG_CHARS).is_err(),
                "{bad} should be rejected"
            );
        }
    }
}
