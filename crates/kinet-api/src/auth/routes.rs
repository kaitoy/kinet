use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{link_shadow_tickets_tx, normalize_email, password, AuthUser, AvatarStyle, Role};
use crate::error::{ApiError, ErrorResponse, FieldConflict};
use crate::response::{ApiOk, ApiResponse};
use crate::AppState;

pub const REFRESH_COOKIE_NAME: &str = "kinet_refresh";
pub const REFRESH_COOKIE_PATH: &str = "/api/v1/auth";

/// Build the router containing public JWKS and auth session endpoints.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/.well-known/jwks.json", get(jwks))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/refresh", post(refresh))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/me", get(me).patch(update_me))
}

/// Public RSA JSON Web Key entry (RFC 7517) published by `GET /.well-known/jwks.json`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct JwkKey {
    pub kty: String,
    #[serde(rename = "use")]
    pub r#use: String,
    pub alg: String,
    pub kid: String,
    pub n: String,
    pub e: String,
}

/// RFC 7517 JSON Web Key Set returned by `GET /.well-known/jwks.json`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct JwksResponse {
    pub keys: Vec<JwkKey>,
}

/// Request payload for `POST /api/v1/auth/login`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct LoginRequest {
    /// Name (slug) of the tenant the account belongs to.
    #[serde(default)]
    pub tenant: Option<String>,
    pub email: String,
    pub password: String,
}

/// Authenticated user summary embedded in login and refresh responses.
#[derive(Debug, Serialize, ToSchema)]
pub struct AuthUserSummary {
    pub id: Uuid,
    pub display_name: String,
    pub email: String,
    pub role: &'static str,
    /// Persisted seed-avatar variant (`"emblem"` or `"critter"`).
    pub avatar_style: &'static str,
    /// Timestamp when the user's custom avatar image was last updated (`None` when using a generated avatar).
    pub avatar_updated_at: Option<DateTime<Utc>>,
}

/// Access token response returned by `POST /api/v1/auth/login` and `POST /api/v1/auth/refresh`.
#[derive(Debug, Serialize, ToSchema)]
pub struct AuthTokenResponse {
    pub access_token: String,
    pub token_type: &'static str,
    pub expires_in: u64,
    pub user: AuthUserSummary,
    /// Attachment availability and size limit for the signed-in client.
    pub attachments: crate::attachments::AttachmentSettings,
}

/// User profile returned by `GET /api/v1/auth/me`, `PATCH /api/v1/auth/me`, and avatar endpoints.
#[derive(Debug, Serialize, ToSchema)]
pub struct UserProfileResponse {
    pub id: Uuid,
    pub display_name: String,
    pub email: String,
    pub role: &'static str,
    pub is_active: bool,
    /// Persisted seed-avatar variant (`"emblem"` or `"critter"`).
    pub avatar_style: &'static str,
    /// Timestamp when the user's custom avatar image was last updated (`None` when using a generated avatar).
    pub avatar_updated_at: Option<DateTime<Utc>>,
}

/// Request payload for `PATCH /api/v1/auth/me`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateMyProfileRequest {
    /// Selected seed-avatar variant (`"emblem"` or `"critter"`).
    pub avatar_style: String,
}

#[derive(Debug, sqlx::FromRow)]
struct LoginCredentialsRow {
    id: Uuid,
    password_hash: String,
}

#[derive(Debug, sqlx::FromRow)]
struct RefreshTokenRow {
    id: Uuid,
    user_id: Uuid,
    tenant_id: Uuid,
    expires_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
    display_name: String,
    email: String,
    role: String,
    is_active: bool,
    avatar_style: String,
    avatar_updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, sqlx::FromRow)]
struct UserRow {
    id: Uuid,
    tenant_id: Uuid,
    display_name: String,
    email: String,
    role: String,
    is_active: bool,
    avatar_style: String,
    avatar_updated_at: Option<DateTime<Utc>>,
}

/// Publish the active RS256 public key set for JWT verification.
#[utoipa::path(
    get,
    path = "/.well-known/jwks.json",
    operation_id = "auth_jwks",
    tag = "auth",
    responses(
        (status = 200, description = "RFC 7517 JSON Web Key Set", body = JwksResponse),
    )
)]
pub async fn jwks(State(state): State<AppState>) -> impl IntoResponse {
    (StatusCode::OK, Json(state.jwt.jwks_json()))
}

/// Authenticate with tenant name, email, and password, issuing an RS256 access token and HttpOnly refresh cookie.
#[utoipa::path(
    post,
    path = "/api/v1/auth/login",
    operation_id = "auth_login",
    tag = "auth",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Authenticated session with Bearer access token", body = ApiResponse<AuthTokenResponse>),
        (status = 400, description = "Invalid input", body = ErrorResponse),
        (status = 401, description = "Invalid credentials", body = ErrorResponse),
        (status = 403, description = "Account or tenant is inactive", body = ErrorResponse),
    )
)]
pub async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let email = normalize_email(&req.email);
    if email.is_empty() {
        return Err(ApiError::Validation("email must not be empty".to_string()));
    }

    // A missing or unknown tenant fails like a wrong password, so names cannot be probed.
    let tenant = req.tenant.unwrap_or_default().trim().to_lowercase();

    // Perform credential lookup and CPU-bound Argon2id verification before opening a DB transaction or locking rows.
    let creds: Option<LoginCredentialsRow> = sqlx::query_as(
        "SELECT u.id, c.password_hash
         FROM users u
         JOIN user_credentials c ON c.user_id = u.id
         JOIN tenants t ON t.id = u.tenant_id
         WHERE lower(trim(u.email)) = $1
           AND t.slug = $2",
    )
    .bind(&email)
    .bind(&tenant)
    .fetch_optional(&state.pool)
    .await?;

    // Verify even without an account, or the faster response would reveal that there is none.
    let (user_id, password_hash) = match creds {
        Some(creds) => (Some(creds.id), creds.password_hash),
        None => (None, password::dummy_password_hash().to_string()),
    };
    let valid_password = password::verify_password_async(req.password, password_hash).await?;
    let Some(user_id) = user_id.filter(|_| valid_password) else {
        return Err(ApiError::Unauthorized);
    };

    let mut tx = state.pool.begin().await?;
    let user: Option<UserRow> = sqlx::query_as(
        "SELECT u.id, u.display_name, u.email, u.role, u.is_active AND t.is_active AS is_active,
                u.avatar_style, u.avatar_updated_at, u.tenant_id
         FROM users u
         JOIN tenants t ON t.id = u.tenant_id
         WHERE u.id = $1
         FOR UPDATE OF u",
    )
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(user) = user else {
        return Err(ApiError::Unauthorized);
    };

    if !user.is_active {
        return Err(ApiError::Forbidden);
    }

    let role = Role::parse(&user.role)?;
    let avatar_style = AvatarStyle::parse(&user.avatar_style)?;
    link_shadow_tickets_tx(&mut tx, user.id, &email).await?;

    let raw_refresh = generate_refresh_token();
    let token_hash = hash_refresh_token(&raw_refresh);
    let expires_at = Utc::now() + Duration::days(state.config.refresh_ttl_days);

    sqlx::query(
        "INSERT INTO refresh_tokens (id, user_id, token_hash, expires_at)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(user.id)
    .bind(&token_hash)
    .bind(expires_at)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    issue_session_response(
        &state,
        AuthUserSummary {
            id: user.id,
            display_name: user.display_name,
            email: user.email,
            role: role.as_str(),
            avatar_style: avatar_style.as_str(),
            avatar_updated_at: user.avatar_updated_at,
        },
        role,
        user.tenant_id,
        &raw_refresh,
    )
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
    let raw_cookie = extract_cookie(&headers, REFRESH_COOKIE_NAME).ok_or(ApiError::Unauthorized)?;
    let token_hash = hash_refresh_token(&raw_cookie);

    let mut tx = state.pool.begin().await?;
    let row: Option<RefreshTokenRow> = sqlx::query_as(
        "SELECT rt.id, rt.user_id, rt.expires_at, rt.revoked_at,
                u.display_name, u.email, u.role, u.is_active AND t.is_active AS is_active,
                u.avatar_style, u.avatar_updated_at, u.tenant_id
         FROM refresh_tokens rt
         JOIN users u ON u.id = rt.user_id
         JOIN tenants t ON t.id = u.tenant_id
         WHERE rt.token_hash = $1
         FOR UPDATE OF rt",
    )
    .bind(&token_hash)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(row) = row else {
        return Err(ApiError::Unauthorized);
    };

    // Reuse detection: presenting an already-revoked token compromises the family -> revoke all active tokens.
    if row.revoked_at.is_some() {
        revoke_all_active_tokens(&mut tx, row.user_id).await?;
        tx.commit().await?;
        return Err(ApiError::Unauthorized);
    }

    if row.expires_at <= Utc::now() {
        return Err(ApiError::Unauthorized);
    }

    if !row.is_active {
        revoke_all_active_tokens(&mut tx, row.user_id).await?;
        tx.commit().await?;
        return Err(ApiError::Unauthorized);
    }

    let role = Role::parse(&row.role)?;
    let avatar_style = AvatarStyle::parse(&row.avatar_style)?;
    let revoked = sqlx::query(
        "UPDATE refresh_tokens SET revoked_at = NOW() WHERE id = $1 AND revoked_at IS NULL",
    )
    .bind(row.id)
    .execute(&mut *tx)
    .await?;
    if revoked.rows_affected() != 1 {
        return Err(ApiError::Unauthorized);
    }

    let new_raw_refresh = generate_refresh_token();
    let new_hash = hash_refresh_token(&new_raw_refresh);
    let expires_at = Utc::now() + Duration::days(state.config.refresh_ttl_days);

    sqlx::query(
        "INSERT INTO refresh_tokens (id, user_id, token_hash, expires_at)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(row.user_id)
    .bind(&new_hash)
    .bind(expires_at)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    issue_session_response(
        &state,
        AuthUserSummary {
            id: row.user_id,
            display_name: row.display_name,
            email: row.email,
            role: role.as_str(),
            avatar_style: avatar_style.as_str(),
            avatar_updated_at: row.avatar_updated_at,
        },
        role,
        row.tenant_id,
        &new_raw_refresh,
    )
}

/// Revoke the current refresh token (if present) and clear the HttpOnly refresh cookie.
#[utoipa::path(
    post,
    path = "/api/v1/auth/logout",
    operation_id = "auth_logout",
    tag = "auth",
    responses(
        (status = 204, description = "Logged out and refresh cookie cleared"),
    )
)]
pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    if let Some(raw_cookie) = extract_cookie(&headers, REFRESH_COOKIE_NAME) {
        let token_hash = hash_refresh_token(&raw_cookie);
        sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = NOW() WHERE token_hash = $1 AND revoked_at IS NULL",
        )
        .bind(&token_hash)
        .execute(&state.pool)
        .await?;
    }

    let cleared = build_refresh_cookie_header("", 0, state.config.cookie_secure)?;
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cleared)]))
}

/// Return the profile of the currently authenticated user.
#[utoipa::path(
    get,
    path = "/api/v1/auth/me",
    operation_id = "auth_me",
    tag = "auth",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Authenticated user profile", body = ApiResponse<UserProfileResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
    )
)]
pub async fn me(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<impl IntoResponse, ApiError> {
    let row: Option<UserRow> = sqlx::query_as(
        "SELECT id, tenant_id, display_name, email, role, is_active, avatar_style, avatar_updated_at
         FROM users
         WHERE id = $1",
    )
    .bind(auth.user_id)
    .fetch_optional(&state.pool)
    .await?;

    let Some(row) = row else {
        return Err(ApiError::Unauthorized);
    };

    let role = Role::parse(&row.role)?;
    let avatar_style = AvatarStyle::parse(&row.avatar_style)?;
    Ok(ApiOk(UserProfileResponse {
        id: row.id,
        display_name: row.display_name,
        email: row.email,
        role: role.as_str(),
        is_active: row.is_active,
        avatar_style: avatar_style.as_str(),
        avatar_updated_at: row.avatar_updated_at,
    }))
}

/// Update the authenticated user's own avatar style preference without revoking active sessions.
#[utoipa::path(
    patch,
    path = "/api/v1/auth/me",
    operation_id = "auth_update_me",
    tag = "auth",
    security(("bearer_auth" = [])),
    request_body = UpdateMyProfileRequest,
    responses(
        (status = 200, description = "Updated authenticated user profile", body = ApiResponse<UserProfileResponse>),
        (status = 400, description = "Invalid avatar_style value", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Account is inactive", body = ErrorResponse),
    )
)]
pub async fn update_me(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<UpdateMyProfileRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let next_style = AvatarStyle::parse(&req.avatar_style)?;

    let updated: Option<UserRow> = sqlx::query_as(
        "UPDATE users
         SET avatar_style = $1,
             updated_at = NOW()
         WHERE id = $2
           AND is_active = TRUE
         RETURNING id, tenant_id, display_name, email, role, is_active, avatar_style, avatar_updated_at",
    )
    .bind(next_style.as_str())
    .bind(auth.user_id)
    .fetch_optional(&state.pool)
    .await?;

    let Some(row) = updated else {
        let is_active: Option<bool> =
            sqlx::query_scalar("SELECT is_active FROM users WHERE id = $1")
                .bind(auth.user_id)
                .fetch_optional(&state.pool)
                .await?;
        return match is_active {
            Some(false) => Err(ApiError::Forbidden),
            _ => Err(ApiError::Unauthorized),
        };
    };

    let role = Role::parse(&row.role)?;
    let avatar_style = AvatarStyle::parse(&row.avatar_style)?;
    Ok(ApiOk(UserProfileResponse {
        id: row.id,
        display_name: row.display_name,
        email: row.email,
        role: role.as_str(),
        is_active: row.is_active,
        avatar_style: avatar_style.as_str(),
        avatar_updated_at: row.avatar_updated_at,
    }))
}

fn issue_session_response(
    state: &AppState,
    user: AuthUserSummary,
    role: Role,
    tenant_id: Uuid,
    raw_refresh_token: &str,
) -> Result<Response, ApiError> {
    let access_token = state.jwt.issue_access_token(user.id, role, tenant_id)?;
    let max_age_secs = state.config.refresh_ttl_days.saturating_mul(86_400);
    let cookie =
        build_refresh_cookie_header(raw_refresh_token, max_age_secs, state.config.cookie_secure)?;

    Ok((
        StatusCode::OK,
        [(header::SET_COOKIE, cookie)],
        ApiOk(AuthTokenResponse {
            access_token,
            token_type: "Bearer",
            expires_in: state.config.jwt_access_ttl_secs,
            user,
            attachments: crate::attachments::AttachmentSettings::from_state(state),
        }),
    )
        .into_response())
}

pub(crate) async fn revoke_all_active_tokens(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE refresh_tokens SET revoked_at = NOW() WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(crate) fn duplicate_email_conflict(email: &str) -> ApiError {
    ApiError::Conflict {
        fields: vec![FieldConflict {
            field: "email".to_string(),
            server_value: json!(email),
            client_value: json!(email),
        }],
    }
}

pub(crate) fn is_unique_violation(err: &sqlx::Error) -> bool {
    matches!(
        err,
        sqlx::Error::Database(db_err) if db_err.code().as_deref() == Some("23505")
    )
}

fn generate_refresh_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn hash_refresh_token(raw: &str) -> String {
    hex::encode(Sha256::digest(raw.as_bytes()))
}

pub(crate) fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    for raw_header in headers.get_all(header::COOKIE) {
        let Ok(cookie_str) = raw_header.to_str() else {
            continue;
        };
        for pair in cookie_str.split(';') {
            let Some((k, v)) = pair.trim().split_once('=') else {
                continue;
            };
            if k.trim() == name {
                let value = v.trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

fn build_refresh_cookie_header(
    value: &str,
    max_age_secs: i64,
    secure: bool,
) -> Result<HeaderValue, ApiError> {
    let secure_attr = if secure { "; Secure" } else { "" };
    let formatted = format!(
        "{REFRESH_COOKIE_NAME}={value}; HttpOnly; SameSite=Lax; Path={REFRESH_COOKIE_PATH}; Max-Age={max_age_secs}{secure_attr}"
    );
    HeaderValue::from_str(&formatted)
        .map_err(|err| ApiError::Internal(anyhow::anyhow!("invalid Set-Cookie header: {err}")))
}
