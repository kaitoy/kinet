use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Postgres;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::routes::{
    duplicate_email_conflict, is_unique_violation, revoke_all_active_tokens,
};
use crate::auth::{
    email_verification, link_shadow_tickets_tx, normalize_email, password,
    validate_and_normalize_email, AdminUser, AvatarStyle, OperatorReader, Role, TENANT_ROLES,
};
use crate::error::{ApiError, ErrorResponse};
use crate::query::{
    fetch_page, validate_resolve_ids, ColumnKind, ListColumn, Page, PageParams, ResolveIdsRequest,
};
use crate::response::{ApiOk, ApiResponse};
use crate::AppState;

const MAX_DISPLAY_NAME_CHARS: usize = 200;
const USER_COLUMNS: &str =
    "id, display_name, email, role, is_active, email_verified_at, avatar_style, avatar_updated_at, totp_enabled, (totp_secret IS NOT NULL) AS totp_enrolled, created_at, updated_at";

/// User fields that the tenant and platform user lists can filter and sort by.
pub(crate) const USER_LIST: &[ListColumn] = &[
    ListColumn::new("id", "id", ColumnKind::Uuid),
    ListColumn::new("display_name", "display_name", ColumnKind::Text)
        .sorted_by("lower(display_name)"),
    ListColumn::new("email", "email", ColumnKind::Text).sorted_by("lower(email)"),
    ListColumn::new(
        "name_or_email",
        "(display_name || ' ' || email)",
        ColumnKind::Text,
    ),
    ListColumn::new("role", "role", ColumnKind::Enum(TENANT_ROLES)),
    ListColumn::new("is_active", "is_active", ColumnKind::Bool),
    ListColumn::new("totp_enabled", "totp_enabled", ColumnKind::Bool),
    ListColumn::new(
        "totp_enrolled",
        "(totp_secret IS NOT NULL)",
        ColumnKind::Bool,
    ),
    ListColumn::new("created_at", "created_at", ColumnKind::Timestamp),
    ListColumn::new("updated_at", "updated_at", ColumnKind::Timestamp),
];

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
        .route("/api/v1/users/{id}/reset-totp", post(reset_user_totp))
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
    /// Whether the user's current email address has been verified for outbound notification emails.
    pub email_verified: bool,
    /// Timestamp when the user's current email address was verified (`None` when unverified).
    pub email_verified_at: Option<DateTime<Utc>>,
    /// Persisted seed-avatar variant (`"emblem"` or `"critter"`).
    pub avatar_style: &'static str,
    /// Timestamp when the user's custom avatar image was last updated (`None` when unset).
    pub avatar_updated_at: Option<DateTime<Utc>>,
    /// Whether TOTP multi-factor authentication is enabled for this user.
    pub totp_enabled: bool,
    /// Whether the user has completed TOTP authenticator enrollment.
    pub totp_enrolled: bool,
    /// Timestamp when the user account was created.
    pub created_at: DateTime<Utc>,
    /// Timestamp when the user account was last updated.
    pub updated_at: DateTime<Utc>,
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
    /// Initial plaintext password (12..=1024 UTF-8 bytes, at least 12 characters).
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
    /// Updated TOTP multi-factor authentication flag (`true` preserves enrollment; `false` clears it).
    #[serde(default)]
    pub totp_enabled: Option<bool>,
}

/// Request payload for `POST /api/v1/users/{id}/reset-password`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ResetUserPasswordRequest {
    /// Replacement plaintext password (12..=1024 UTF-8 bytes, at least 12 characters).
    pub password: String,
}

#[derive(Debug, sqlx::FromRow)]
struct UserRow {
    id: Uuid,
    display_name: String,
    email: String,
    role: String,
    is_active: bool,
    email_verified_at: Option<DateTime<Utc>>,
    avatar_style: String,
    avatar_updated_at: Option<DateTime<Utc>>,
    totp_enabled: bool,
    totp_enrolled: bool,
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
            email_verified: self.email_verified_at.is_some(),
            email_verified_at: self.email_verified_at,
            avatar_style: avatar_style.as_str(),
            avatar_updated_at: self.avatar_updated_at,
            totp_enabled: self.totp_enabled,
            totp_enrolled: self.totp_enrolled,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

/// List local user accounts, newest first by default.
///
/// Fields: `id`, `display_name`, `email`, `name_or_email`, `role`, `is_active`, `totp_enabled`,
/// `totp_enrolled`, `created_at`, `updated_at`.
#[utoipa::path(
    get,
    path = "/api/v1/users",
    operation_id = "users_list",
    tag = "users",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "Paginated list of user accounts", body = ApiResponse<Page<ManagedUserResponse>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn list_users(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<ManagedUserResponse>>, ApiError> {
    let page: Page<UserRow> = fetch_page(
        &state.pool,
        raw_query.as_deref(),
        USER_LIST,
        "-created_at",
        USER_COLUMNS,
        |qb| {
            qb.push(" FROM users WHERE tenant_id = ")
                .push_bind(admin.tenant_id);
        },
    )
    .await?;
    page.try_map(UserRow::into_response).map(ApiOk)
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
        (status = 503, description = "Password hashing capacity temporarily exhausted; see Retry-After header", body = ErrorResponse),
    )
)]
pub async fn create_user(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<CreateManagedUserRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let created = create_managed_user_tx(
        &state,
        admin.tenant_id,
        state.config.tenant_max_users,
        &req.display_name,
        &req.email,
        &req.role,
        req.password,
        req.avatar_style.as_deref(),
    )
    .await?;

    email_verification::send_verification_email_best_effort(
        &state,
        admin.tenant_id,
        created.id,
        &created.email,
    )
    .await;

    Ok((StatusCode::CREATED, ApiOk(created)))
}

/// Update user metadata, role, active status, or MFA flag while guarding against last-admin lockout.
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
        (status = 409, description = "Duplicate email, last-active-admin, or tenant MFA enforcement conflict", body = ErrorResponse),
        (status = 503, description = "User update timed out waiting for a concurrent lock", body = ErrorResponse),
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
        && req.totp_enabled.is_none()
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
    // Fail fast instead of holding a shared database connection indefinitely when a user row
    // or tenant advisory lock is contended by another transaction.
    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *tx)
        .await?;

    if req.role.is_some() || req.is_active.is_some() {
        // Serialize per-tenant role/active state transitions before locking the user row to avoid
        // concurrent admin lockout races without blocking unrelated tenants.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('admin_role_guard:' || $1, 0))")
            .bind(admin.tenant_id.to_string())
            .execute(&mut *tx)
            .await?;
    }

    let tenant_require_mfa = if req.totp_enabled == Some(false) {
        // Lock the tenant row before the user row (matching `tenants::update_tenant`) so
        // concurrent enforcement updates serialize without risking a deadlock.
        sqlx::query_scalar::<_, bool>("SELECT require_mfa FROM tenants WHERE id = $1 FOR SHARE")
            .bind(admin.tenant_id)
            .fetch_one(&mut *tx)
            .await?
    } else {
        false
    };

    let select_sql =
        format!("SELECT {USER_COLUMNS} FROM users WHERE id = $1 AND tenant_id = $2 FOR UPDATE");
    let current: UserRow = sqlx::query_as(&select_sql)
        .bind(user_id)
        .bind(admin.tenant_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::NotFound)?;

    if req.totp_enabled == Some(false) && tenant_require_mfa {
        return Err(ApiError::BusinessConflict(
            "Cannot disable MFA for individual users while tenant MFA enforcement is enabled; reset their authenticator instead".to_string(),
        ));
    }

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

    let email_changed = normalize_email(&current.email) != normalize_email(&final_email);

    let update_sql = format!(
        "UPDATE users
         SET display_name = $2,
             email = $3,
             role = $4,
             is_active = $5,
             avatar_style = $6,
             email_verified_at = CASE WHEN $7 THEN NULL ELSE email_verified_at END,
             totp_enabled = COALESCE($8, totp_enabled),
             totp_secret = CASE WHEN $8 = FALSE THEN NULL ELSE totp_secret END,
             totp_last_step = CASE WHEN $8 = FALSE THEN NULL ELSE totp_last_step END,
             totp_device_epoch = CASE WHEN $8 = FALSE THEN totp_device_epoch + 1 ELSE totp_device_epoch END,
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
        .bind(email_changed)
        .bind(req.totp_enabled)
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

    if email_changed {
        crate::notifications::emit::purge_pending_outbox_for_email_change(&mut tx, user_id).await?;
        sqlx::query(
            "UPDATE email_verification_tokens
             SET consumed_at = NOW()
             WHERE user_id = $1 AND consumed_at IS NULL",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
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
        revoke_all_active_tokens(&mut tx, &[user_id]).await?;
    }

    tx.commit().await?;

    if email_changed && final_is_active {
        email_verification::send_verification_email_best_effort(
            &state,
            admin.tenant_id,
            user_id,
            &final_email,
        )
        .await;
    }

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
        (status = 503, description = "Password hashing capacity temporarily exhausted; see Retry-After header", body = ErrorResponse),
    )
)]
pub async fn reset_user_password(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(user_id): Path<Uuid>,
    Json(req): Json<ResetUserPasswordRequest>,
) -> Result<impl IntoResponse, ApiError> {
    // Perform Argon2id password hashing outside the database transaction.
    let password_hash =
        password::hash_password_async_with_limiter(req.password, &state.password_limiter).await?;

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

    sqlx::query(
        "UPDATE users
         SET totp_device_epoch = totp_device_epoch + 1,
             updated_at = NOW()
         WHERE id = $1",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await?;

    revoke_all_active_tokens(&mut tx, &[user_id]).await?;
    tx.commit().await?;

    Ok(StatusCode::NO_CONTENT)
}

/// Clear a user's enrolled TOTP authenticator and revoke all active sessions.
///
/// Leaves `totp_enabled` unchanged so users who have MFA enabled (or belong to a tenant with MFA
/// enforcement) must enroll a new authenticator app at their next sign-in.
#[utoipa::path(
    post,
    path = "/api/v1/users/{id}/reset-totp",
    operation_id = "users_reset_totp",
    tag = "users",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "User UUID")
    ),
    responses(
        (status = 200, description = "Authenticator reset and active sessions revoked", body = ApiResponse<ManagedUserResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "User not found", body = ErrorResponse),
    )
)]
pub async fn reset_user_totp(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(user_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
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

    let update_sql = format!(
        "UPDATE users
         SET totp_secret = NULL,
             totp_last_step = NULL,
             totp_device_epoch = totp_device_epoch + 1,
             updated_at = NOW()
         WHERE id = $1
         RETURNING {USER_COLUMNS}"
    );
    let updated: UserRow = sqlx::query_as(&update_sql)
        .bind(user_id)
        .fetch_one(&mut *tx)
        .await?;

    revoke_all_active_tokens(&mut tx, &[user_id]).await?;
    tx.commit().await?;

    Ok(ApiOk(updated.into_response()?))
}

/// Validate inputs, hash the initial password, and atomically create a local user account
/// with credentials and shadow-ticket linking.
#[allow(clippy::too_many_arguments)]
async fn create_managed_user_tx(
    state: &AppState,
    tenant_id: Uuid,
    max_users: i64,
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
    let password_hash =
        password::hash_password_async_with_limiter(password_plain, &state.password_limiter).await?;

    let mut tx = state.pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('users:quota:' || $1::text, 0))")
        .bind(tenant_id)
        .execute(&mut *tx)
        .await?;
    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE tenant_id = $1")
        .bind(tenant_id)
        .fetch_one(&mut *tx)
        .await?;
    if user_count >= max_users {
        return Err(ApiError::BusinessConflict(format!(
            "tenant user limit ({max_users}) reached"
        )));
    }
    let user = insert_managed_user_tx(
        &mut tx,
        tenant_id,
        &display_name,
        &email,
        role,
        &password_hash,
        avatar_style,
        false,
    )
    .await?;
    tx.commit().await?;
    Ok(user)
}

/// Create a user of a tenant with credentials and shadow-ticket linking, inside a transaction.
///
/// Pass `email_verified = true` only when the address has already been proven or trusted (such as
/// self-service sign-up completion or platform tenant bootstrap). Admin-created tenant users pass
/// `false` so outbound notification emails remain suppressed until verified.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn insert_managed_user_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    tenant_id: Uuid,
    display_name: &str,
    email: &str,
    role: Role,
    password_hash: &str,
    avatar_style: AvatarStyle,
    email_verified: bool,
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
        "INSERT INTO users (id, display_name, email, role, is_active, avatar_style, tenant_id, email_verified_at)
         VALUES ($1, $2, $3, $4, TRUE, $5, $6, CASE WHEN $7 THEN NOW() ELSE NULL END)
         RETURNING {USER_COLUMNS}"
    );
    let user_res: Result<UserRow, sqlx::Error> = sqlx::query_as(&insert_sql)
        .bind(user_id)
        .bind(&display_name)
        .bind(&email)
        .bind(role.as_str())
        .bind(avatar_style.as_str())
        .bind(tenant_id)
        .bind(email_verified)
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

pub(crate) fn validate_and_trim_display_name(raw: &str) -> Result<String, ApiError> {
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
