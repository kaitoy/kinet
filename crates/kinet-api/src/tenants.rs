//! Platform administration (`/api/v1/platform/*`) and tenant-wide settings (`/api/v1/tenant/settings`).

use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::routes::{is_unique_violation, revoke_all_active_tokens};
use crate::auth::{AdminUser, Role, SuperAdminUser};
use crate::error::{ApiError, ErrorResponse};
use crate::groups::{validate_name, validate_slug};
use crate::query::{fetch_page, ColumnKind, ListColumn, Page, PageParams};
use crate::response::{ApiOk, ApiResponse};
use crate::users::routes::{insert_managed_user_tx, USER_LIST};
use crate::AppState;

/// Longest DNS label, since the slug doubles as a subdomain.
const MAX_SLUG_CHARS: usize = 63;
/// Subdomains that commonly serve something other than a tenant.
/// ponytail: a fixed list; make it configurable if a deployment uses other aliases.
const RESERVED_SLUGS: [&str; 5] = ["admin", "api", "app", "staging", "www"];
const TENANT_COLUMNS: &str =
    "t.id, t.slug, t.display_name, t.is_active, t.require_mfa, t.created_at, t.updated_at,
     (SELECT COUNT(*) FROM users u WHERE u.tenant_id = t.id AND u.role <> 'service') AS user_count";
/// Whether an impersonation ended, is in progress, or ran out with its session.
const IMPERSONATION_STATE: &str = "(CASE
         WHEN e.ended_at IS NOT NULL THEN 'ended'
         WHEN EXISTS (
             SELECT 1 FROM refresh_tokens rt
             WHERE rt.impersonation_event_id = e.id
               AND rt.revoked_at IS NULL
               AND rt.expires_at > NOW()
         ) THEN 'in_progress'
         ELSE 'expired' END)";

const TENANT_LIST: &[ListColumn] = &[
    ListColumn::new("id", "t.id", ColumnKind::Uuid),
    ListColumn::new("slug", "t.slug", ColumnKind::Text),
    ListColumn::new("display_name", "t.display_name", ColumnKind::Text)
        .sorted_by("lower(t.display_name)"),
    ListColumn::new("is_active", "t.is_active", ColumnKind::Bool),
    ListColumn::new("require_mfa", "t.require_mfa", ColumnKind::Bool),
    ListColumn::new(
        "user_count",
        "(SELECT COUNT(*) FROM users u WHERE u.tenant_id = t.id AND u.role <> 'service')",
        ColumnKind::Int,
    ),
    ListColumn::new("created_at", "t.created_at", ColumnKind::Timestamp),
];

const IMPERSONATION_LIST: &[ListColumn] = &[
    ListColumn::new("id", "e.id", ColumnKind::Uuid),
    ListColumn::new("impersonator_name", "a.display_name", ColumnKind::Text)
        .sorted_by("lower(a.display_name)"),
    ListColumn::new(
        "target",
        "(u.display_name || ' ' || u.email)",
        ColumnKind::Text,
    )
    .sorted_by("lower(u.display_name || ' ' || u.email)"),
    ListColumn::new("tenant_name", "t.display_name", ColumnKind::Text)
        .sorted_by("lower(t.display_name)"),
    ListColumn::new("started_at", "e.started_at", ColumnKind::Timestamp),
    ListColumn::new("ended_at", "e.ended_at", ColumnKind::Timestamp),
    ListColumn::new(
        "state",
        IMPERSONATION_STATE,
        ColumnKind::Enum(&["ended", "in_progress", "expired"]),
    ),
];

/// Validate a tenant slug, which is also the tenant's subdomain. Reserved names are rejected.
pub(crate) fn validate_tenant_slug(raw: &str) -> Result<String, ApiError> {
    let slug = validate_slug(raw, MAX_SLUG_CHARS)?;
    if RESERVED_SLUGS.contains(&slug.as_str()) {
        return Err(ApiError::Validation(format!("slug '{slug}' is reserved")));
    }
    Ok(slug)
}

/// Build the router containing the super admin endpoints.
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/platform/tenants",
            get(list_tenants).post(create_tenant),
        )
        .route(
            "/api/v1/platform/tenants/{id}",
            get(get_tenant).patch(update_tenant),
        )
        .route(
            "/api/v1/platform/tenants/{id}/users",
            get(list_tenant_users),
        )
        .route("/api/v1/platform/impersonations", get(list_impersonations))
        .route(
            "/api/v1/tenant/settings",
            get(get_tenant_settings).patch(update_tenant_settings),
        )
}

/// Tenant as managed by super admins.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct TenantResponse {
    pub id: Uuid,
    /// Name typed at sign-in; fixed after creation.
    pub slug: String,
    pub display_name: String,
    /// Users of an inactive tenant cannot sign in or refresh their session.
    pub is_active: bool,
    /// Whether all members of this tenant must authenticate with TOTP MFA.
    pub require_mfa: bool,
    pub user_count: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Request payload for `POST /api/v1/platform/tenants`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateTenantRequest {
    pub slug: String,
    pub display_name: String,
    /// First admin of the tenant, who creates the other accounts.
    pub admin_email: String,
    pub admin_display_name: String,
    pub admin_password: String,
}

/// Request payload for `PATCH /api/v1/platform/tenants/{id}`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateTenantRequest {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub is_active: Option<bool>,
    /// Whether all members of this tenant must authenticate with TOTP MFA.
    #[serde(default)]
    pub require_mfa: Option<bool>,
}

/// Tenant-wide security settings returned by `GET` and `PATCH /api/v1/tenant/settings`.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct TenantSettingsResponse {
    /// Whether all members of the tenant must authenticate with TOTP MFA.
    pub require_mfa: bool,
    /// Timestamp when the tenant settings were last updated.
    pub updated_at: DateTime<Utc>,
}

/// Request payload for `PATCH /api/v1/tenant/settings`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateTenantSettingsRequest {
    /// Whether all members of the tenant must authenticate with TOTP MFA.
    #[serde(default)]
    pub require_mfa: Option<bool>,
}

/// User of a tenant, listed to pick whom to impersonate.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub struct TenantUserItem {
    pub id: Uuid,
    pub display_name: String,
    pub email: String,
    pub role: String,
    pub is_active: bool,
}

/// One impersonation session, newest first in the history.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub struct ImpersonationItem {
    pub id: Uuid,
    pub impersonator_name: String,
    pub target_user_id: Uuid,
    pub target_name: String,
    pub target_email: String,
    pub tenant_name: String,
    pub started_at: DateTime<Utc>,
    /// `None` while in progress, and when the session expired without being stopped.
    pub ended_at: Option<DateTime<Utc>>,
    /// Whether a live session still acts through this impersonation.
    pub in_progress: bool,
}

/// List tenants. Fields: `id`, `slug`, `display_name`, `is_active`, `require_mfa`, `user_count`, `created_at`.
#[utoipa::path(
    get,
    path = "/api/v1/platform/tenants",
    operation_id = "platform_list_tenants",
    tag = "platform",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "One page of the list", body = ApiResponse<Page<TenantResponse>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
    )
)]
pub async fn list_tenants(
    State(state): State<AppState>,
    _admin: SuperAdminUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<TenantResponse>>, ApiError> {
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        TENANT_LIST,
        "display_name",
        TENANT_COLUMNS,
        |qb| {
            qb.push(" FROM tenants t WHERE TRUE");
        },
    )
    .await
    .map(ApiOk)
}

/// Get one tenant.
#[utoipa::path(
    get,
    path = "/api/v1/platform/tenants/{id}",
    operation_id = "platform_get_tenant",
    tag = "platform",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Tenant UUID")),
    responses(
        (status = 200, description = "The tenant", body = ApiResponse<TenantResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
        (status = 404, description = "Tenant not found", body = ErrorResponse),
    )
)]
pub async fn get_tenant(
    State(state): State<AppState>,
    _admin: SuperAdminUser,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ApiOk(fetch_tenant(&state, id).await?))
}

/// Create a tenant with the built-in ticket fields and its first admin.
#[utoipa::path(
    post,
    path = "/api/v1/platform/tenants",
    operation_id = "platform_create_tenant",
    tag = "platform",
    security(("bearer_auth" = [])),
    request_body = CreateTenantRequest,
    responses(
        (status = 201, description = "Created tenant", body = ApiResponse<TenantResponse>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
        (status = 409, description = "The slug is taken, or the tenant limit is reached", body = ErrorResponse),
    )
)]
pub async fn create_tenant(
    State(state): State<AppState>,
    _admin: SuperAdminUser,
    Json(req): Json<CreateTenantRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let slug = validate_tenant_slug(&req.slug)?;
    let display_name = validate_name(&req.display_name)?;
    let password_hash = crate::auth::password::hash_password_async(req.admin_password).await?;

    let mut tx = state.pool.begin().await?;
    let created = create_tenant_tx(
        &mut tx,
        state.config.max_tenants,
        NewTenant {
            slug,
            display_name,
            admin_email: req.admin_email,
            admin_display_name: req.admin_display_name,
            admin_password_hash: password_hash,
        },
    )
    .await?;
    tx.commit().await?;

    Ok((
        StatusCode::CREATED,
        ApiOk(fetch_tenant(&state, created.id).await?),
    ))
}

/// Whether the deployment holds as many tenants as `max_tenants` allows.
pub(crate) async fn tenant_limit_reached<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    max_tenants: Option<i64>,
) -> Result<bool, sqlx::Error> {
    let Some(max_tenants) = max_tenants else {
        return Ok(false);
    };
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tenants")
        .fetch_one(executor)
        .await?;
    Ok(count >= max_tenants)
}

/// The conflict reported when `MAX_TENANTS` leaves no room for another tenant.
pub(crate) fn tenant_limit_error() -> ApiError {
    ApiError::BusinessConflict("the limit on the number of tenants is reached".to_string())
}

/// A validated tenant to create, with its first admin.
#[derive(sqlx::FromRow)]
pub(crate) struct NewTenant {
    pub(crate) slug: String,
    pub(crate) display_name: String,
    pub(crate) admin_email: String,
    pub(crate) admin_display_name: String,
    pub(crate) admin_password_hash: String,
}

/// IDs of what [`create_tenant_tx`] created.
pub(crate) struct CreatedTenant {
    pub(crate) id: Uuid,
    pub(crate) admin_id: Uuid,
}

/// Create a tenant with the built-in ticket fields and its first admin, inside a transaction.
pub(crate) async fn create_tenant_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    max_tenants: Option<i64>,
    new: NewTenant,
) -> Result<CreatedTenant, ApiError> {
    if max_tenants.is_some() {
        // Creations take turns, so parallel ones cannot exceed the limit together.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('tenants:create', 0))")
            .execute(&mut **tx)
            .await?;
        if tenant_limit_reached(&mut **tx, max_tenants).await? {
            return Err(tenant_limit_error());
        }
    }
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO tenants (id, slug, display_name) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(&new.slug)
        .bind(&new.display_name)
        .execute(&mut **tx)
        .await
        .map_err(|err| {
            if is_unique_violation(&err) {
                ApiError::BusinessConflict(format!("a tenant named '{}' already exists", new.slug))
            } else {
                err.into()
            }
        })?;
    sqlx::query("SELECT seed_tenant_ticket_fields($1)")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    let admin = insert_managed_user_tx(
        tx,
        id,
        &new.admin_display_name,
        &new.admin_email,
        Role::Admin,
        &new.admin_password_hash,
        Default::default(),
        true,
    )
    .await?;
    Ok(CreatedTenant {
        id,
        admin_id: admin.id,
    })
}

/// Rename, disable, re-enable, or change MFA enforcement for a tenant.
#[utoipa::path(
    patch,
    path = "/api/v1/platform/tenants/{id}",
    operation_id = "platform_update_tenant",
    tag = "platform",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Tenant UUID")),
    request_body = UpdateTenantRequest,
    responses(
        (status = 200, description = "Updated tenant", body = ApiResponse<TenantResponse>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
        (status = 404, description = "Tenant not found", body = ErrorResponse),
    )
)]
pub async fn update_tenant(
    State(state): State<AppState>,
    _admin: SuperAdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateTenantRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let display_name = req.display_name.as_deref().map(validate_name).transpose()?;
    let mut tx = state.pool.begin().await?;

    let was_active: Option<bool> =
        sqlx::query_scalar("SELECT is_active FROM tenants WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(was_active) = was_active else {
        return Err(ApiError::NotFound);
    };

    let tenant: TenantResponse = sqlx::query_as(&format!(
        "UPDATE tenants t
         SET display_name = COALESCE($2, display_name),
             is_active = COALESCE($3, is_active),
             require_mfa = COALESCE($4, require_mfa),
             updated_at = NOW()
         WHERE t.id = $1
         RETURNING {TENANT_COLUMNS}"
    ))
    .bind(id)
    .bind(&display_name)
    .bind(req.is_active)
    .bind(req.require_mfa)
    .fetch_one(&mut *tx)
    .await?;

    if was_active && !tenant.is_active {
        // The tenant row lock above keeps users from being added meanwhile.
        let user_ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM users WHERE tenant_id = $1")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
        revoke_all_active_tokens(&mut tx, &user_ids).await?;
        // Detach the impersonations this ended (and any read-only browse selection of this
        // tenant) from active super-admin tokens.
        sqlx::query(
            "UPDATE refresh_tokens
             SET impersonation_event_id = NULL
             WHERE revoked_at IS NULL
               AND impersonation_event_id IN (
                   SELECT id FROM impersonation_events WHERE target_user_id = ANY($1)
               )",
        )
        .bind(&user_ids)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE refresh_tokens
             SET selected_tenant_id = NULL
             WHERE revoked_at IS NULL
               AND selected_tenant_id = $1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(ApiOk(tenant))
}

/// Get the current tenant's security settings.
#[utoipa::path(
    get,
    path = "/api/v1/tenant/settings",
    operation_id = "tenant_get_settings",
    tag = "tenant",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Tenant security settings", body = ApiResponse<TenantSettingsResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn get_tenant_settings(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
) -> Result<ApiOk<TenantSettingsResponse>, ApiError> {
    let settings: TenantSettingsResponse =
        sqlx::query_as("SELECT require_mfa, updated_at FROM tenants WHERE id = $1")
            .bind(admin.tenant_id)
            .fetch_optional(&state.pool)
            .await?
            .ok_or(ApiError::NotFound)?;
    Ok(ApiOk(settings))
}

/// Update the current tenant's security settings without revoking active sessions.
#[utoipa::path(
    patch,
    path = "/api/v1/tenant/settings",
    operation_id = "tenant_update_settings",
    tag = "tenant",
    security(("bearer_auth" = [])),
    request_body = UpdateTenantSettingsRequest,
    responses(
        (status = 200, description = "Updated tenant security settings", body = ApiResponse<TenantSettingsResponse>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn update_tenant_settings(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<UpdateTenantSettingsRequest>,
) -> Result<ApiOk<TenantSettingsResponse>, ApiError> {
    if req.require_mfa.is_none() {
        return Err(ApiError::Validation(
            "at least one field must be provided".to_string(),
        ));
    }

    let settings: TenantSettingsResponse = sqlx::query_as(
        "UPDATE tenants
         SET require_mfa = COALESCE($2, require_mfa),
             updated_at = NOW()
         WHERE id = $1
         RETURNING require_mfa, updated_at",
    )
    .bind(admin.tenant_id)
    .bind(req.require_mfa)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    Ok(ApiOk(settings))
}

/// List a tenant's users, to choose whom to impersonate.
///
/// Fields: `id`, `display_name`, `email`, `name_or_email`, `role`, `is_active`, `totp_enabled`,
/// `totp_enrolled`, `created_at`, `updated_at`.
#[utoipa::path(
    get,
    path = "/api/v1/platform/tenants/{id}/users",
    operation_id = "platform_list_tenant_users",
    tag = "platform",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Tenant UUID"), PageParams),
    responses(
        (status = 200, description = "One page of the list", body = ApiResponse<Page<TenantUserItem>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
        (status = 404, description = "Tenant not found", body = ErrorResponse),
    )
)]
pub async fn list_tenant_users(
    State(state): State<AppState>,
    _admin: SuperAdminUser,
    Path(id): Path<Uuid>,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<TenantUserItem>>, ApiError> {
    let page: Page<TenantUserItem> = fetch_page(
        &state.pool,
        raw_query.as_deref(),
        USER_LIST,
        "display_name",
        "id, display_name, email, role, is_active",
        |qb| {
            qb.push(" FROM users WHERE role <> 'service' AND tenant_id = ")
                .push_bind(id);
        },
    )
    .await?;
    if page.total == 0 {
        // Tell an unknown tenant from a search without matches.
        fetch_tenant(&state, id).await?;
    }
    Ok(ApiOk(page))
}

/// List impersonations, newest first by default.
///
/// Fields: `id`, `impersonator_name`, `target` (name and email), `tenant_name`, `started_at`,
/// `ended_at`, `state` (`ended`, `in_progress` or `expired`).
#[utoipa::path(
    get,
    path = "/api/v1/platform/impersonations",
    operation_id = "platform_list_impersonations",
    tag = "platform",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "One page of the list", body = ApiResponse<Page<ImpersonationItem>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
    )
)]
pub async fn list_impersonations(
    State(state): State<AppState>,
    _admin: SuperAdminUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<ImpersonationItem>>, ApiError> {
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        IMPERSONATION_LIST,
        "-started_at",
        &format!(
            "e.id, a.display_name AS impersonator_name, e.target_user_id,
             u.display_name AS target_name, u.email AS target_email,
             t.display_name AS tenant_name, e.started_at, e.ended_at,
             {IMPERSONATION_STATE} = 'in_progress' AS in_progress"
        ),
        |qb| {
            qb.push(
                " FROM impersonation_events e
                 JOIN users a ON a.id = e.impersonator_id
                 JOIN users u ON u.id = e.target_user_id
                 JOIN tenants t ON t.id = u.tenant_id
                 WHERE TRUE",
            );
        },
    )
    .await
    .map(ApiOk)
}

/// Lock a tenant's MFA policy until `tx` ends and return whether it requires MFA.
///
/// Call before locking a user row, in the same order as [`update_tenant`], to avoid a deadlock.
pub(crate) async fn lock_require_mfa(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant_id: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT require_mfa FROM tenants WHERE id = $1 FOR SHARE")
        .bind(tenant_id)
        .fetch_one(&mut **tx)
        .await
}

async fn fetch_tenant(state: &AppState, id: Uuid) -> Result<TenantResponse, ApiError> {
    sqlx::query_as(&format!(
        "SELECT {TENANT_COLUMNS} FROM tenants t WHERE t.id = $1"
    ))
    .bind(id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)
}
