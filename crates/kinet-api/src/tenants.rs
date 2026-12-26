//! Platform administration (`/api/v1/platform/*`), for super admins only.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::routes::is_unique_violation;
use crate::auth::{Role, SuperAdminUser};
use crate::error::{ApiError, ErrorResponse};
use crate::groups::{validate_name, validate_slug};
use crate::response::{ApiOk, ApiResponse};
use crate::tickets::search::escape_ilike_pattern;
use crate::users::routes::insert_managed_user_tx;
use crate::AppState;

/// Longest DNS label, since the slug doubles as a subdomain.
const MAX_SLUG_CHARS: usize = 63;
/// Subdomains that commonly serve something other than a tenant.
/// ponytail: a fixed list; make it configurable if a deployment uses other aliases.
const RESERVED_SLUGS: [&str; 5] = ["admin", "api", "app", "staging", "www"];
const TENANT_COLUMNS: &str =
    "t.id, t.slug, t.display_name, t.is_active, t.created_at, t.updated_at,
     (SELECT COUNT(*) FROM users u WHERE u.tenant_id = t.id) AS user_count";
/// ponytail: the newest rows only; add paging when someone needs older history or longer lists.
const MAX_ROWS: i64 = 200;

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
}

/// Query parameters for `GET /api/v1/platform/tenants/{id}/users`.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListTenantUsersQuery {
    /// Case-insensitive substring of the display name or email.
    pub q: Option<String>,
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

/// List every tenant ordered by display name.
#[utoipa::path(
    get,
    path = "/api/v1/platform/tenants",
    operation_id = "platform_list_tenants",
    tag = "platform",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "All tenants", body = ApiResponse<Vec<TenantResponse>>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
    )
)]
pub async fn list_tenants(
    State(state): State<AppState>,
    _admin: SuperAdminUser,
) -> Result<impl IntoResponse, ApiError> {
    let tenants: Vec<TenantResponse> = sqlx::query_as(&format!(
        "SELECT {TENANT_COLUMNS} FROM tenants t ORDER BY lower(t.display_name), t.id"
    ))
    .fetch_all(&state.pool)
    .await?;
    Ok(ApiOk(tenants))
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
        (status = 409, description = "The slug is taken", body = ErrorResponse),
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
    let id = Uuid::now_v7();

    let mut tx = state.pool.begin().await?;
    sqlx::query("INSERT INTO tenants (id, slug, display_name) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(&slug)
        .bind(&display_name)
        .execute(&mut *tx)
        .await
        .map_err(|err| {
            if is_unique_violation(&err) {
                ApiError::BusinessConflict(format!("a tenant named '{slug}' already exists"))
            } else {
                err.into()
            }
        })?;
    sqlx::query("SELECT seed_tenant_ticket_fields($1)")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    insert_managed_user_tx(
        &mut tx,
        id,
        &req.admin_display_name,
        &req.admin_email,
        Role::Admin,
        &password_hash,
        Default::default(),
    )
    .await?;
    tx.commit().await?;

    Ok((StatusCode::CREATED, ApiOk(fetch_tenant(&state, id).await?)))
}

/// Rename, disable, or re-enable a tenant.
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
    let tenant: TenantResponse = sqlx::query_as(&format!(
        "UPDATE tenants t
         SET display_name = COALESCE($2, display_name),
             is_active = COALESCE($3, is_active),
             updated_at = NOW()
         WHERE t.id = $1
         RETURNING {TENANT_COLUMNS}"
    ))
    .bind(id)
    .bind(&display_name)
    .bind(req.is_active)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    Ok(ApiOk(tenant))
}

/// List a tenant's users, to choose whom to impersonate.
#[utoipa::path(
    get,
    path = "/api/v1/platform/tenants/{id}/users",
    operation_id = "platform_list_tenant_users",
    tag = "platform",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Tenant UUID"), ListTenantUsersQuery),
    responses(
        (status = 200, description = "Up to 200 matching users", body = ApiResponse<Vec<TenantUserItem>>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
        (status = 404, description = "Tenant not found", body = ErrorResponse),
    )
)]
pub async fn list_tenant_users(
    State(state): State<AppState>,
    _admin: SuperAdminUser,
    Path(id): Path<Uuid>,
    Query(query): Query<ListTenantUsersQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let users: Vec<TenantUserItem> = sqlx::query_as(
        r"SELECT id, display_name, email, role, is_active
         FROM users
         WHERE tenant_id = $1
           AND (display_name ILIKE $2 ESCAPE '\' OR email ILIKE $2 ESCAPE '\')
         ORDER BY lower(display_name), id
         LIMIT $3",
    )
    .bind(id)
    .bind(escape_ilike_pattern(
        query.q.as_deref().unwrap_or("").trim(),
    ))
    .bind(MAX_ROWS)
    .fetch_all(&state.pool)
    .await?;
    if users.is_empty() {
        // Tell an unknown tenant from a search without matches.
        fetch_tenant(&state, id).await?;
    }
    Ok(ApiOk(users))
}

/// List the most recent impersonations.
#[utoipa::path(
    get,
    path = "/api/v1/platform/impersonations",
    operation_id = "platform_list_impersonations",
    tag = "platform",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "The 200 most recent impersonations", body = ApiResponse<Vec<ImpersonationItem>>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
    )
)]
pub async fn list_impersonations(
    State(state): State<AppState>,
    _admin: SuperAdminUser,
) -> Result<impl IntoResponse, ApiError> {
    let events: Vec<ImpersonationItem> = sqlx::query_as(
        "SELECT e.id, a.display_name AS impersonator_name, e.target_user_id,
                u.display_name AS target_name, u.email AS target_email,
                t.display_name AS tenant_name, e.started_at, e.ended_at,
                e.ended_at IS NULL AND EXISTS (
                    SELECT 1 FROM refresh_tokens rt
                    WHERE rt.impersonation_event_id = e.id
                      AND rt.revoked_at IS NULL
                      AND rt.expires_at > NOW()
                ) AS in_progress
         FROM impersonation_events e
         JOIN users a ON a.id = e.impersonator_id
         JOIN users u ON u.id = e.target_user_id
         JOIN tenants t ON t.id = u.tenant_id
         ORDER BY e.started_at DESC, e.id DESC
         LIMIT $1",
    )
    .bind(MAX_ROWS)
    .fetch_all(&state.pool)
    .await?;
    Ok(ApiOk(events))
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
