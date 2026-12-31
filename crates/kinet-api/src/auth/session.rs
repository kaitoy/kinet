use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::routes::{
    extract_cookie, generate_token, hash_token, issue_session_response, revoke_all_active_tokens,
    AuthTokenResponse, AuthUserSummary, UserRow, REFRESH_COOKIE_NAME,
};
use crate::auth::{AvatarStyle, Role};
use crate::error::{ApiError, ErrorResponse};
use crate::response::ApiResponse;
use crate::AppState;

/// Tenant shown to the signed-in client.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct TenantSummary {
    pub id: Uuid,
    /// Name typed at sign-in.
    pub slug: String,
    pub display_name: String,
}

/// The real super admin behind an impersonated session.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ImpersonatorSummary {
    pub id: Uuid,
    pub display_name: String,
}

/// Request payload for `POST /api/v1/auth/tenant`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct SelectTenantRequest {
    /// Tenant to browse read-only, or `null` to leave the current one.
    pub tenant_id: Option<Uuid>,
}

/// Request payload for `POST /api/v1/auth/impersonate`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ImpersonateRequest {
    /// Active user of an active tenant to act as.
    pub user_id: Uuid,
}

/// Who a session acts as, and in which tenant.
pub(crate) struct SessionIdentity {
    pub(crate) user: AuthUserSummary,
    pub(crate) role: Role,
    pub(crate) tenant: Option<TenantSummary>,
    pub(crate) impersonated_by: Option<ImpersonatorSummary>,
    pub(crate) impersonation_event_id: Option<Uuid>,
    pub(crate) token_version: i64,
}

impl SessionIdentity {
    /// Describe a session acting as `user`.
    pub(crate) fn new(
        user: UserRow,
        tenant: Option<TenantSummary>,
        impersonated_by: Option<ImpersonatorSummary>,
        impersonation_event_id: Option<Uuid>,
    ) -> Result<Self, ApiError> {
        let role = Role::parse(&user.role)?;
        Ok(Self {
            user: AuthUserSummary {
                id: user.id,
                display_name: user.display_name,
                email: user.email,
                role: role.as_str(),
                email_verified: user.email_verified_at.is_some(),
                email_verified_at: user.email_verified_at,
                avatar_style: AvatarStyle::parse(&user.avatar_style)?.as_str(),
                avatar_updated_at: user.avatar_updated_at,
                totp_enabled: user.totp_enabled,
                totp_enrolled: user.totp_enrolled,
                totp_required_by_tenant: user.totp_required_by_tenant,
            },
            role,
            tenant,
            impersonated_by,
            impersonation_event_id,
            token_version: user.token_version,
        })
    }
}

/// What a rotation does to a super admin's session.
enum SessionChange {
    /// Plain refresh: keep the selected tenant or the impersonation while it is still valid.
    Keep,
    SelectTenant(Option<Uuid>),
    Impersonate(Uuid),
    StopImpersonating,
}

#[derive(Debug, sqlx::FromRow)]
struct TokenRow {
    id: Uuid,
    user_id: Uuid,
    expires_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
    selected_tenant_id: Option<Uuid>,
    impersonation_event_id: Option<Uuid>,
}

/// Rotate the HttpOnly refresh cookie and issue a fresh RS256 access token.
#[utoipa::path(
    post,
    path = "/api/v1/auth/refresh",
    operation_id = "auth_refresh",
    tag = "auth",
    responses(
        (status = 200, description = "Rotated session with fresh Bearer access token", body = ApiResponse<AuthTokenResponse>),
        (status = 401, description = "Missing, expired, or revoked refresh cookie", body = ErrorResponse),
    )
)]
pub async fn refresh(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    rotate_session(&state, &headers, SessionChange::Keep).await
}

/// Select the tenant a super admin browses read-only, or clear the selection.
///
/// Authenticated by the refresh cookie, like `/auth/refresh`, because it changes that session.
#[utoipa::path(
    post,
    path = "/api/v1/auth/tenant",
    operation_id = "auth_select_tenant",
    tag = "auth",
    request_body = SelectTenantRequest,
    responses(
        (status = 200, description = "Rotated session scoped to the selected tenant", body = ApiResponse<AuthTokenResponse>),
        (status = 401, description = "Missing, expired, or revoked refresh cookie", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
        (status = 404, description = "Tenant not found", body = ErrorResponse),
    )
)]
pub async fn select_tenant(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SelectTenantRequest>,
) -> Result<impl IntoResponse, ApiError> {
    rotate_session(&state, &headers, SessionChange::SelectTenant(req.tenant_id)).await
}

/// Start acting as a tenant user, with that user's own permissions.
///
/// Authenticated by the refresh cookie, like `/auth/refresh`, because it changes that session.
#[utoipa::path(
    post,
    path = "/api/v1/auth/impersonate",
    operation_id = "auth_impersonate",
    tag = "auth",
    request_body = ImpersonateRequest,
    responses(
        (status = 200, description = "Rotated session acting as the user", body = ApiResponse<AuthTokenResponse>),
        (status = 401, description = "Missing, expired, or revoked refresh cookie", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
        (status = 404, description = "No active user of an active tenant has this ID", body = ErrorResponse),
    )
)]
pub async fn impersonate(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ImpersonateRequest>,
) -> Result<impl IntoResponse, ApiError> {
    rotate_session(&state, &headers, SessionChange::Impersonate(req.user_id)).await
}

/// Return from an impersonation to the super admin's own session.
#[utoipa::path(
    post,
    path = "/api/v1/auth/impersonate/stop",
    operation_id = "auth_stop_impersonating",
    tag = "auth",
    responses(
        (status = 200, description = "Rotated session of the super admin", body = ApiResponse<AuthTokenResponse>),
        (status = 401, description = "Missing, expired, or revoked refresh cookie", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
    )
)]
pub async fn stop_impersonating(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    rotate_session(&state, &headers, SessionChange::StopImpersonating).await
}

/// Load the client-facing summary of a tenant.
pub(crate) async fn load_tenant<'e>(
    executor: impl PgExecutor<'e>,
    tenant_id: Option<Uuid>,
) -> Result<Option<TenantSummary>, sqlx::Error> {
    sqlx::query_as("SELECT id, slug, display_name FROM tenants WHERE id = $1")
        .bind(tenant_id)
        .fetch_optional(executor)
        .await
}

/// Store a new refresh token for `user_id` and return its raw value for the cookie.
pub(crate) async fn insert_refresh_token(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    ttl_days: i64,
    selected_tenant_id: Option<Uuid>,
    impersonation_event_id: Option<Uuid>,
) -> Result<String, sqlx::Error> {
    let raw = generate_token();
    sqlx::query(
        "INSERT INTO refresh_tokens (
             id, user_id, token_hash, expires_at, selected_tenant_id, impersonation_event_id
         )
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(Uuid::now_v7())
    .bind(user_id)
    .bind(hash_token(&raw))
    .bind(Utc::now() + Duration::days(ttl_days))
    .bind(selected_tenant_id)
    .bind(impersonation_event_id)
    .execute(&mut **tx)
    .await?;
    Ok(raw)
}

/// Replace the refresh token in the cookie, applying `change` to the session it stands for.
async fn rotate_session(
    state: &AppState,
    headers: &HeaderMap,
    change: SessionChange,
) -> Result<Response, ApiError> {
    let raw_cookie = extract_cookie(headers, REFRESH_COOKIE_NAME).ok_or(ApiError::Unauthorized)?;
    let token_hash = hash_token(&raw_cookie);
    let mut tx = state.pool.begin().await?;

    // Look up the immutable owner first, then lock `users` before `refresh_tokens` so rotations
    // and revocations for one user are strictly serialized in a consistent lock order.
    let user_id: Uuid =
        sqlx::query_scalar("SELECT user_id FROM refresh_tokens WHERE token_hash = $1")
            .bind(&token_hash)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(ApiError::Unauthorized)?;
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;

    let token: TokenRow = sqlx::query_as(
        "SELECT id, user_id, expires_at, revoked_at, selected_tenant_id, impersonation_event_id
         FROM refresh_tokens
         WHERE token_hash = $1
         FOR UPDATE",
    )
    .bind(&token_hash)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::Unauthorized)?;

    // Reuse detection: presenting an already-revoked token compromises the family -> revoke all active tokens.
    if token.revoked_at.is_some() {
        revoke_all_active_tokens(&mut tx, &[token.user_id]).await?;
        tx.commit().await?;
        return Err(ApiError::Unauthorized);
    }
    if token.expires_at <= Utc::now() {
        return Err(ApiError::Unauthorized);
    }
    let Some(owner) = load_active_user(&mut tx, token.user_id).await? else {
        revoke_all_active_tokens(&mut tx, &[token.user_id]).await?;
        tx.commit().await?;
        return Err(ApiError::Unauthorized);
    };
    let is_super_admin = Role::parse(&owner.role)? == Role::SuperAdmin;
    if !is_super_admin && !matches!(change, SessionChange::Keep) {
        return Err(ApiError::Forbidden);
    }

    let mut selected_tenant_id = None;
    let mut impersonation: Option<(Uuid, UserRow)> = None;
    match change {
        // A demoted super admin keeps neither.
        SessionChange::Keep if is_super_admin => {
            selected_tenant_id = token.selected_tenant_id;
            if let Some(event_id) = token.impersonation_event_id {
                let target_id: Option<Uuid> = sqlx::query_scalar(
                    "SELECT target_user_id FROM impersonation_events WHERE id = $1 AND ended_at IS NULL",
                )
                .bind(event_id)
                .fetch_optional(&mut *tx)
                .await?;
                // An ended impersonation, or a target/tenant disabled meanwhile, ends the impersonation, not the session.
                impersonation = match target_id {
                    Some(target_id) => load_target(&mut tx, target_id)
                        .await?
                        .map(|t| (event_id, t)),
                    None => None,
                };
            }
        }
        SessionChange::Keep | SessionChange::StopImpersonating => {}
        SessionChange::SelectTenant(tenant_id) => {
            if tenant_id.is_some() && load_tenant(&mut *tx, tenant_id).await?.is_none() {
                return Err(ApiError::NotFound);
            }
            selected_tenant_id = tenant_id;
        }
        SessionChange::Impersonate(user_id) => {
            let target = load_target(&mut tx, user_id)
                .await?
                .ok_or(ApiError::NotFound)?;
            let event_id = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO impersonation_events (id, impersonator_id, target_user_id)
                 VALUES ($1, $2, $3)",
            )
            .bind(event_id)
            .bind(owner.id)
            .bind(target.id)
            .execute(&mut *tx)
            .await?;
            impersonation = Some((event_id, target));
        }
    }
    let event_id = impersonation.as_ref().map(|(id, _)| *id);
    if token.impersonation_event_id != event_id {
        sqlx::query(
            "UPDATE impersonation_events SET ended_at = NOW() WHERE id = $1 AND ended_at IS NULL",
        )
        .bind(token.impersonation_event_id)
        .execute(&mut *tx)
        .await?;
    }

    sqlx::query("UPDATE refresh_tokens SET revoked_at = NOW() WHERE id = $1")
        .bind(token.id)
        .execute(&mut *tx)
        .await?;
    let raw_refresh = insert_refresh_token(
        &mut tx,
        owner.id,
        state.config.refresh_ttl_days,
        selected_tenant_id,
        event_id,
    )
    .await?;

    let (user, impersonated_by) = match impersonation {
        Some((_, target)) => {
            let impersonator = ImpersonatorSummary {
                id: owner.id,
                display_name: owner.display_name,
            };
            (target, Some(impersonator))
        }
        None => (owner, None),
    };
    let tenant = load_tenant(&mut *tx, user.tenant_id.or(selected_tenant_id)).await?;
    let session = SessionIdentity::new(user, tenant, impersonated_by, event_id)?;
    tx.commit().await?;

    issue_session_response(state, session, &raw_refresh)
}

/// Load a user who may hold a session: active, and in an active tenant unless a super admin.
async fn load_active_user(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> Result<Option<UserRow>, sqlx::Error> {
    let user: Option<UserRow> = sqlx::query_as(
        "SELECT u.id, u.tenant_id, u.display_name, u.email, u.role,
                u.is_active AND COALESCE(t.is_active, TRUE) AS is_active,
                u.email_verified_at, u.avatar_style, u.avatar_updated_at, u.token_version,
                u.totp_enabled, (u.totp_secret IS NOT NULL) AS totp_enrolled,
                COALESCE(t.require_mfa, FALSE) AS totp_required_by_tenant
         FROM users u
         LEFT JOIN tenants t ON t.id = u.tenant_id
         WHERE u.id = $1",
    )
    .bind(user_id)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(user.filter(|u| u.is_active))
}

/// Load a user who may be impersonated: like [`load_active_user`], but never a super admin.
async fn load_target(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> Result<Option<UserRow>, sqlx::Error> {
    let user = load_active_user(tx, user_id).await?;
    Ok(user.filter(|u| u.tenant_id.is_some()))
}
