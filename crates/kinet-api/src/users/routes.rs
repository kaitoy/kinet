use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, QueryBuilder};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::routes::{
    duplicate_email_conflict, is_unique_violation, revoke_all_active_tokens,
};
use crate::auth::{
    link_shadow_tickets_tx, normalize_email, password, AdminUser, AvatarStyle, OperatorReader, Role,
};
use crate::error::{ApiError, ErrorResponse};
use crate::query::{validate_resolve_ids, ResolveIdsRequest};
use crate::response::{ApiOk, ApiResponse};
use crate::tickets::search::escape_ilike_pattern;
use crate::AppState;

const DEFAULT_LIST_LIMIT: i64 = 25;
const MAX_LIST_LIMIT: i64 = 100;
const MAX_DISPLAY_NAME_CHARS: usize = 200;
const USER_COLUMNS: &str =
    "id, display_name, email, role, is_active, avatar_style, avatar_updated_at, created_at, updated_at";

/// Build the router for user management and operator name-resolution endpoints (`/api/v1/users*`).
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/users", get(list_users).post(create_user))
        .route("/api/v1/users/resolve-names", post(resolve_user_names))
        .route("/api/v1/users/{id}", patch(update_user))
        .route(
            "/api/v1/users/{id}/reset-password",
            post(reset_user_password),
        )
}

/// Resolved user ID, display name, and avatar metadata returned by `POST /api/v1/users/resolve-names`.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct ResolvedUserName {
    /// User UUID.
    pub id: Uuid,
    /// User display name (includes inactive accounts so historical references stay readable).
    pub display_name: String,
    /// Persisted seed-avatar variant (`"emblem"` or `"critter"`).
    pub avatar_style: String,
    /// Timestamp when the user's custom avatar image was last updated (`None` when unset).
    pub avatar_updated_at: Option<DateTime<Utc>>,
}

/// User record returned by admin user management endpoints.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ManagedUserResponse {
    /// Unique user identifier (UUIDv7).
    pub id: Uuid,
    /// User display name.
    pub display_name: String,
    /// Normalized email address.
    pub email: String,
    /// Assigned authorization role (`"admin"`, `"operator"`, or `"requester"`).
    pub role: &'static str,
    /// Whether the account is enabled for authentication and active operations.
    pub is_active: bool,
    /// Persisted seed-avatar variant (`"emblem"` or `"critter"`).
    pub avatar_style: &'static str,
    /// Timestamp when the user's custom avatar image was last updated (`None` when unset).
    pub avatar_updated_at: Option<DateTime<Utc>>,
    /// Timestamp when the user account was created.
    pub created_at: DateTime<Utc>,
    /// Timestamp when the user account was last updated.
    pub updated_at: DateTime<Utc>,
}

/// Query parameters for `GET /api/v1/users`.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListUsersQuery {
    /// Optional case-insensitive search substring matched against `display_name` and `email`.
    #[serde(default)]
    pub q: Option<String>,
    /// Optional case-insensitive substring filter for `display_name`.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Optional case-insensitive substring filter for `email`.
    #[serde(default)]
    pub email: Option<String>,
    /// Optional role filter (`"admin"`, `"operator"`, or `"requester"`).
    #[serde(default)]
    pub role: Option<String>,
    /// Optional active status filter (`true` or `false`).
    #[serde(default)]
    pub is_active: Option<bool>,
    /// Optional sort column (`"display_name"`, `"email"`, `"role"`, `"is_active"`, `"created_at"`, `"updated_at"`).
    #[serde(default)]
    pub sort_by: Option<String>,
    /// Optional sort direction (`"asc"` or `"desc"`).
    #[serde(default)]
    pub sort_dir: Option<String>,
    /// Maximum number of records to return (`1..=100`, defaults to `25`).
    #[serde(default)]
    pub limit: Option<i64>,
    /// Number of matching records to skip (`>= 0`, defaults to `0`).
    #[serde(default)]
    pub offset: Option<i64>,
}

/// Paginated user list response returned by `GET /api/v1/users`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ListUsersResponse {
    /// Page of matching user accounts ordered newest-first.
    pub items: Vec<ManagedUserResponse>,
    /// Total number of users matching the filter criteria.
    pub total: i64,
    /// Effective page size limit.
    pub limit: i64,
    /// Effective zero-based record offset.
    pub offset: i64,
}

/// Request payload for `POST /api/v1/users`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateManagedUserRequest {
    /// User display name (trimmed, 1..=200 characters).
    pub display_name: String,
    /// User email address (trimmed and lowercased; must be unique).
    pub email: String,
    /// Assigned authorization role (`"admin"`, `"operator"`, or `"requester"`).
    pub role: String,
    /// Initial plaintext password (8..=1024 UTF-8 bytes, at least 8 characters).
    pub password: String,
    /// Optional seed-avatar variant (`"emblem"` or `"critter"`; defaults to `"emblem"`).
    #[serde(default)]
    pub avatar_style: Option<String>,
}

/// Request payload for `PATCH /api/v1/users/{id}`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateUserRequest {
    /// Updated display name (trimmed, 1..=200 characters).
    #[serde(default)]
    pub display_name: Option<String>,
    /// Updated email address (trimmed and lowercased; must be unique).
    #[serde(default)]
    pub email: Option<String>,
    /// Updated authorization role (`"admin"`, `"operator"`, or `"requester"`).
    #[serde(default)]
    pub role: Option<String>,
    /// Updated active status (`true` or `false`).
    #[serde(default)]
    pub is_active: Option<bool>,
    /// Updated seed-avatar variant (`"emblem"` or `"critter"`).
    #[serde(default)]
    pub avatar_style: Option<String>,
}

/// Request payload for `POST /api/v1/users/{id}/reset-password`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ResetUserPasswordRequest {
    /// Replacement plaintext password (8..=1024 UTF-8 bytes, at least 8 characters).
    pub password: String,
}

#[derive(Debug, sqlx::FromRow)]
struct UserRow {
    id: Uuid,
    display_name: String,
    email: String,
    role: String,
    is_active: bool,
    avatar_style: String,
    avatar_updated_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl UserRow {
    fn into_response(self) -> Result<ManagedUserResponse, ApiError> {
        let role = Role::parse(&self.role)?;
        let avatar_style = AvatarStyle::parse(&self.avatar_style)?;
        Ok(ManagedUserResponse {
            id: self.id,
            display_name: self.display_name,
            email: self.email,
            role: role.as_str(),
            is_active: self.is_active,
            avatar_style: avatar_style.as_str(),
            avatar_updated_at: self.avatar_updated_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UserSortBy {
    DisplayName,
    Email,
    Role,
    IsActive,
    CreatedAt,
    UpdatedAt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UserSortDir {
    Asc,
    Desc,
}

impl UserSortDir {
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

struct ParsedListFilters {
    tenant_id: Uuid,
    q_pattern: Option<String>,
    display_name_pattern: Option<String>,
    email_pattern: Option<String>,
    role: Option<Role>,
    is_active: Option<bool>,
    sort_by: UserSortBy,
    sort_dir: UserSortDir,
    limit: i64,
    offset: i64,
}

/// List local user accounts with optional search, role/status filters, and pagination.
#[utoipa::path(
    get,
    path = "/api/v1/users",
    operation_id = "users_list",
    tag = "users",
    security(("bearer_auth" = [])),
    params(ListUsersQuery),
    responses(
        (status = 200, description = "Paginated list of user accounts", body = ApiResponse<ListUsersResponse>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn list_users(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Query(params): Query<ListUsersQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let filters = parse_list_filters(admin.tenant_id, &params)?;

    let mut count_qb = QueryBuilder::<Postgres>::new("SELECT COUNT(*) FROM users");
    apply_list_filters(&mut count_qb, &filters);
    let total: i64 = count_qb.build_query_scalar().fetch_one(&state.pool).await?;

    let mut select_qb = QueryBuilder::<Postgres>::new(format!("SELECT {USER_COLUMNS} FROM users"));
    apply_list_filters(&mut select_qb, &filters);
    apply_list_order(&mut select_qb, &filters);
    select_qb.push(" LIMIT ");
    select_qb.push_bind(filters.limit);
    select_qb.push(" OFFSET ");
    select_qb.push_bind(filters.offset);

    let rows: Vec<UserRow> = select_qb.build_query_as().fetch_all(&state.pool).await?;
    let items = rows
        .into_iter()
        .map(UserRow::into_response)
        .collect::<Result<Vec<_>, _>>()?;

    Ok(ApiOk(ListUsersResponse {
        items,
        total,
        limit: filters.limit,
        offset: filters.offset,
    }))
}

/// Create a new local user account, set its initial password, and link any matching shadow tickets.
#[utoipa::path(
    post,
    path = "/api/v1/users",
    operation_id = "users_create",
    tag = "users",
    security(("bearer_auth" = [])),
    request_body = CreateManagedUserRequest,
    responses(
        (status = 201, description = "Created user account", body = ApiResponse<ManagedUserResponse>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 409, description = "Duplicate email conflict", body = ErrorResponse),
    )
)]
pub async fn create_user(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<CreateManagedUserRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let created = create_managed_user_tx(
        &state.pool,
        admin.tenant_id,
        &req.display_name,
        &req.email,
        &req.role,
        req.password,
        req.avatar_style.as_deref(),
    )
    .await?;

    Ok((StatusCode::CREATED, ApiOk(created)))
}

/// Update user metadata, role, or active status while guarding against last-admin lockout.
#[utoipa::path(
    patch,
    path = "/api/v1/users/{id}",
    operation_id = "users_update",
    tag = "users",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "User UUID")
    ),
    request_body = UpdateUserRequest,
    responses(
        (status = 200, description = "Updated user account", body = ApiResponse<ManagedUserResponse>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "User not found", body = ErrorResponse),
        (status = 409, description = "Duplicate email or last-active-admin conflict", body = ErrorResponse),
    )
)]
pub async fn update_user(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(user_id): Path<Uuid>,
    Json(req): Json<UpdateUserRequest>,
) -> Result<impl IntoResponse, ApiError> {
    if req.display_name.is_none()
        && req.email.is_none()
        && req.role.is_none()
        && req.is_active.is_none()
        && req.avatar_style.is_none()
    {
        return Err(ApiError::Validation(
            "at least one field must be provided".to_string(),
        ));
    }

    let next_display_name = req
        .display_name
        .as_deref()
        .map(validate_and_trim_display_name)
        .transpose()?;
    let next_email = req
        .email
        .as_deref()
        .map(validate_and_normalize_email)
        .transpose()?;
    let next_role = req
        .role
        .as_deref()
        .map(|raw| Role::parse_tenant_role(raw.trim()))
        .transpose()?;
    let next_is_active = req.is_active;
    let next_avatar_style = req
        .avatar_style
        .as_deref()
        .map(AvatarStyle::parse)
        .transpose()?;

    let mut tx = state.pool.begin().await?;

    if req.role.is_some() || req.is_active.is_some() {
        // Serialize role/active state transitions before locking the user row to avoid concurrent admin lockout races.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('kinet_admin_role_guard'))")
            .execute(&mut *tx)
            .await?;
    }

    let select_sql =
        format!("SELECT {USER_COLUMNS} FROM users WHERE id = $1 AND tenant_id = $2 FOR UPDATE");
    let current: UserRow = sqlx::query_as(&select_sql)
        .bind(user_id)
        .bind(admin.tenant_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::NotFound)?;

    let current_role = Role::parse(&current.role)?;
    let current_avatar_style = AvatarStyle::parse(&current.avatar_style)?;
    let final_display_name = next_display_name.unwrap_or_else(|| current.display_name.clone());
    let final_email = next_email.clone().unwrap_or_else(|| current.email.clone());
    let final_role = next_role.unwrap_or(current_role);
    let final_is_active = next_is_active.unwrap_or(current.is_active);
    let final_avatar_style = next_avatar_style.unwrap_or(current_avatar_style);

    let loses_active_admin = current_role == Role::Admin
        && current.is_active
        && (final_role != Role::Admin || !final_is_active);
    if loses_active_admin {
        let active_admin_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM users
             WHERE tenant_id = $1 AND role = 'admin' AND is_active = TRUE",
        )
        .bind(admin.tenant_id)
        .fetch_one(&mut *tx)
        .await?;
        if active_admin_count <= 1 {
            return Err(ApiError::BusinessConflict(
                "Cannot deactivate or demote the last active admin user".to_string(),
            ));
        }
    }

    if let Some(ref candidate_email) = next_email {
        let email_collision: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM users
                 WHERE tenant_id = $3 AND lower(trim(email)) = $1 AND id <> $2
             )",
        )
        .bind(candidate_email)
        .bind(user_id)
        .bind(admin.tenant_id)
        .fetch_one(&mut *tx)
        .await?;
        if email_collision {
            return Err(duplicate_email_conflict(candidate_email));
        }
    }

    let update_sql = format!(
        "UPDATE users
         SET display_name = $2,
             email = $3,
             role = $4,
             is_active = $5,
             avatar_style = $6,
             updated_at = NOW()
         WHERE id = $1
         RETURNING {USER_COLUMNS}"
    );
    let update_res: Result<UserRow, sqlx::Error> = sqlx::query_as(&update_sql)
        .bind(user_id)
        .bind(&final_display_name)
        .bind(&final_email)
        .bind(final_role.as_str())
        .bind(final_is_active)
        .bind(final_avatar_style.as_str())
        .fetch_one(&mut *tx)
        .await;

    let updated = match update_res {
        Ok(row) => row,
        Err(err) if is_unique_violation(&err) => {
            return Err(duplicate_email_conflict(&final_email));
        }
        Err(err) => return Err(err.into()),
    };

    if next_email.is_some() {
        link_shadow_tickets_tx(&mut tx, user_id, &final_email).await?;
    }

    if !final_role.is_workbench_role() {
        // User groups hold operators and admins only.
        sqlx::query("DELETE FROM user_group_members WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        // So are watchers. Participants are stored by email, not user, and stay.
        sqlx::query("DELETE FROM ticket_watchers WHERE user_id = $1 AND role = 'watcher'")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        // Remove workbench-only and non-portal notifications so demoted users cannot retain internal visibility.
        crate::notifications::emit::purge_workbench_notifications_for_demoted_user(
            &mut tx, user_id,
        )
        .await?;
    }

    let deactivated = current.is_active && !final_is_active;
    if deactivated {
        crate::notifications::emit::purge_pending_outbox_for_deactivated_user(&mut tx, user_id)
            .await?;
    }
    let downgraded = final_role.privilege_rank() < current_role.privilege_rank();
    if deactivated || downgraded {
        revoke_all_active_tokens(&mut tx, user_id).await?;
    }

    tx.commit().await?;

    Ok(ApiOk(updated.into_response()?))
}

/// Replace a user's password and revoke all active refresh sessions.
#[utoipa::path(
    post,
    path = "/api/v1/users/{id}/reset-password",
    operation_id = "users_reset_password",
    tag = "users",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "User UUID")
    ),
    request_body = ResetUserPasswordRequest,
    responses(
        (status = 204, description = "Password reset and active refresh sessions revoked"),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "User not found", body = ErrorResponse),
    )
)]
pub async fn reset_user_password(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(user_id): Path<Uuid>,
    Json(req): Json<ResetUserPasswordRequest>,
) -> Result<impl IntoResponse, ApiError> {
    // Perform Argon2id password hashing outside the database transaction.
    let password_hash = password::hash_password_async(req.password).await?;

    let mut tx = state.pool.begin().await?;
    let exists: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM users WHERE id = $1 AND tenant_id = $2 FOR UPDATE")
            .bind(user_id)
            .bind(admin.tenant_id)
            .fetch_optional(&mut *tx)
            .await?;
    if exists.is_none() {
        return Err(ApiError::NotFound);
    }

    sqlx::query(
        "INSERT INTO user_credentials (user_id, password_hash, updated_at)
         VALUES ($1, $2, NOW())
         ON CONFLICT (user_id) DO UPDATE
         SET password_hash = EXCLUDED.password_hash,
             updated_at = NOW()",
    )
    .bind(user_id)
    .bind(&password_hash)
    .execute(&mut *tx)
    .await?;

    sqlx::query("UPDATE users SET updated_at = NOW() WHERE id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;

    revoke_all_active_tokens(&mut tx, user_id).await?;
    tx.commit().await?;

    Ok(StatusCode::NO_CONTENT)
}

/// Validate inputs, hash the initial password, and atomically create a local user account
/// with credentials and shadow-ticket linking.
async fn create_managed_user_tx(
    pool: &PgPool,
    tenant_id: Uuid,
    display_name: &str,
    email: &str,
    role: &str,
    password_plain: String,
    avatar_style: Option<&str>,
) -> Result<ManagedUserResponse, ApiError> {
    let email = validate_and_normalize_email(email)?;
    let display_name = validate_and_trim_display_name(display_name)?;
    let role = Role::parse_tenant_role(role.trim())?;
    let avatar_style = avatar_style
        .map(AvatarStyle::parse)
        .transpose()?
        .unwrap_or_default();
    // Perform Argon2id password hashing before opening the database transaction.
    let password_hash = password::hash_password_async(password_plain).await?;

    let mut tx = pool.begin().await?;
    let user = insert_managed_user_tx(
        &mut tx,
        tenant_id,
        &display_name,
        &email,
        role,
        &password_hash,
        avatar_style,
    )
    .await?;
    tx.commit().await?;
    Ok(user)
}

/// Create a user of a tenant with credentials and shadow-ticket linking, inside a transaction.
pub(crate) async fn insert_managed_user_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    tenant_id: Uuid,
    display_name: &str,
    email: &str,
    role: Role,
    password_hash: &str,
    avatar_style: AvatarStyle,
) -> Result<ManagedUserResponse, ApiError> {
    let email = validate_and_normalize_email(email)?;
    let display_name = validate_and_trim_display_name(display_name)?;
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM users WHERE tenant_id = $2 AND lower(trim(email)) = $1)",
    )
    .bind(&email)
    .bind(tenant_id)
    .fetch_one(&mut **tx)
    .await?;
    if exists {
        return Err(duplicate_email_conflict(&email));
    }

    let user_id = Uuid::now_v7();
    let insert_sql = format!(
        "INSERT INTO users (id, display_name, email, role, is_active, avatar_style, tenant_id)
         VALUES ($1, $2, $3, $4, TRUE, $5, $6)
         RETURNING {USER_COLUMNS}"
    );
    let user_res: Result<UserRow, sqlx::Error> = sqlx::query_as(&insert_sql)
        .bind(user_id)
        .bind(&display_name)
        .bind(&email)
        .bind(role.as_str())
        .bind(avatar_style.as_str())
        .bind(tenant_id)
        .fetch_one(&mut **tx)
        .await;

    let user_row = match user_res {
        Ok(row) => row,
        Err(err) if is_unique_violation(&err) => {
            return Err(duplicate_email_conflict(&email));
        }
        Err(err) => return Err(err.into()),
    };

    sqlx::query(
        "INSERT INTO user_credentials (user_id, password_hash)
         VALUES ($1, $2)",
    )
    .bind(user_row.id)
    .bind(password_hash)
    .execute(&mut **tx)
    .await?;

    link_shadow_tickets_tx(tx, user_row.id, &email).await?;
    user_row.into_response()
}

fn validate_and_normalize_email(raw: &str) -> Result<String, ApiError> {
    let email = normalize_email(raw);
    if email.is_empty() || email.chars().any(char::is_whitespace) {
        return Err(ApiError::Validation(
            "a valid email address is required".to_string(),
        ));
    }
    match email.split_once('@') {
        Some((local, domain))
            if !local.is_empty() && !domain.is_empty() && !domain.contains('@') =>
        {
            Ok(email)
        }
        _ => Err(ApiError::Validation(
            "a valid email address is required".to_string(),
        )),
    }
}

fn validate_and_trim_display_name(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    let char_count = trimmed.chars().count();
    if char_count == 0 {
        return Err(ApiError::Validation(
            "display_name must not be empty".to_string(),
        ));
    }
    if char_count > MAX_DISPLAY_NAME_CHARS {
        return Err(ApiError::Validation(format!(
            "display_name must be at most {MAX_DISPLAY_NAME_CHARS} characters"
        )));
    }
    Ok(trimmed.to_string())
}

fn parse_list_filters(
    tenant_id: Uuid,
    params: &ListUsersQuery,
) -> Result<ParsedListFilters, ApiError> {
    let q_pattern = params
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(escape_ilike_pattern);
    let display_name_pattern = params
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(escape_ilike_pattern);
    let email_pattern = params
        .email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(escape_ilike_pattern);
    let role = params
        .role
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(Role::parse)
        .transpose()?;
    let parsed_sort_by = params
        .sort_by
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| match raw {
            "display_name" => Ok(UserSortBy::DisplayName),
            "email" => Ok(UserSortBy::Email),
            "role" => Ok(UserSortBy::Role),
            "is_active" => Ok(UserSortBy::IsActive),
            "created_at" => Ok(UserSortBy::CreatedAt),
            "updated_at" => Ok(UserSortBy::UpdatedAt),
            other => Err(ApiError::Validation(format!(
                "invalid sort_by column '{other}'"
            ))),
        })
        .transpose()?;
    let parsed_sort_dir = params
        .sort_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(UserSortDir::parse)
        .transpose()?;
    let (sort_by, sort_dir) = match parsed_sort_by {
        Some(col) => (col, parsed_sort_dir.unwrap_or(UserSortDir::Asc)),
        None => (
            UserSortBy::CreatedAt,
            parsed_sort_dir.unwrap_or(UserSortDir::Desc),
        ),
    };
    let limit = params.limit.unwrap_or(DEFAULT_LIST_LIMIT);
    if !(1..=MAX_LIST_LIMIT).contains(&limit) {
        return Err(ApiError::Validation(format!(
            "limit must be between 1 and {MAX_LIST_LIMIT}"
        )));
    }
    let offset = params.offset.unwrap_or(0);
    if offset < 0 {
        return Err(ApiError::Validation(
            "offset must be non-negative".to_string(),
        ));
    }

    Ok(ParsedListFilters {
        tenant_id,
        q_pattern,
        display_name_pattern,
        email_pattern,
        role,
        is_active: params.is_active,
        sort_by,
        sort_dir,
        limit,
        offset,
    })
}

fn apply_list_filters<'a>(qb: &mut QueryBuilder<'a, Postgres>, filters: &'a ParsedListFilters) {
    qb.push(" WHERE tenant_id = ");
    qb.push_bind(filters.tenant_id);
    if let Some(role) = filters.role {
        qb.push(" AND role = ");
        qb.push_bind(role.as_str());
    }
    if let Some(is_active) = filters.is_active {
        qb.push(" AND is_active = ");
        qb.push_bind(is_active);
    }
    if let Some(ref pattern) = filters.display_name_pattern {
        qb.push(" AND display_name ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\'");
    }
    if let Some(ref pattern) = filters.email_pattern {
        qb.push(" AND email ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\'");
    }
    if let Some(ref pattern) = filters.q_pattern {
        qb.push(" AND (display_name ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\' OR email ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\')");
    }
}

fn apply_list_order(qb: &mut QueryBuilder<'_, Postgres>, filters: &ParsedListFilters) {
    let dir = filters.sort_dir.as_sql();
    qb.push(" ORDER BY ");
    match filters.sort_by {
        UserSortBy::DisplayName => {
            qb.push("LOWER(display_name) ");
            qb.push(dir);
        }
        UserSortBy::Email => {
            qb.push("LOWER(email) ");
            qb.push(dir);
        }
        UserSortBy::Role => {
            qb.push("role ");
            qb.push(dir);
        }
        UserSortBy::IsActive => {
            qb.push("is_active ");
            qb.push(dir);
        }
        UserSortBy::CreatedAt => {
            qb.push("created_at ");
            qb.push(dir);
        }
        UserSortBy::UpdatedAt => {
            qb.push("updated_at ");
            qb.push(dir);
        }
    }
    qb.push(", id ");
    qb.push(dir);
}

/// Resolve a batch of user UUIDs to their display names (operator/admin only).
///
/// Includes inactive accounts so historical audit references remain readable.
/// Unknown IDs are silently omitted so callers can fall back to rendering the raw ID.
#[utoipa::path(
    post,
    path = "/api/v1/users/resolve-names",
    operation_id = "users_resolve_names",
    tag = "users",
    security(("bearer_auth" = [])),
    request_body = ResolveIdsRequest,
    responses(
        (status = 200, description = "Resolved user display names", body = ApiResponse<Vec<ResolvedUserName>>),
        (status = 400, description = "Validation error (e.g. more than 1000 IDs)", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
    )
)]
pub async fn resolve_user_names(
    State(state): State<AppState>,
    OperatorReader(operator): OperatorReader,
    Json(req): Json<ResolveIdsRequest>,
) -> Result<ApiOk<Vec<ResolvedUserName>>, ApiError> {
    let unique_ids = validate_resolve_ids(&req.ids)?;
    if unique_ids.is_empty() {
        return Ok(ApiOk(Vec::new()));
    }
    let rows: Vec<ResolvedUserName> = sqlx::query_as(
        "SELECT id, display_name, avatar_style, avatar_updated_at
         FROM users
         WHERE id = ANY($1) AND tenant_id = $2",
    )
    .bind(&unique_ids)
    .bind(operator.tenant_id)
    .fetch_all(&state.pool)
    .await?;
    Ok(ApiOk(rows))
}
