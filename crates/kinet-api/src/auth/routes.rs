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

use crate::auth::{link_shadow_tickets_tx, normalize_email, password, AdminUser, AuthUser, Role};
use crate::error::{ApiError, ConflictErrorResponse, ErrorResponse, FieldConflict};
use crate::AppState;

pub const REFRESH_COOKIE_NAME: &str = "kinet_refresh";
pub const REFRESH_COOKIE_PATH: &str = "/api/v1/auth";

/// Build the router containing public JWKS, auth session endpoints, and admin user creation.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/.well-known/jwks.json", get(jwks))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/refresh", post(refresh))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/me", get(me))
        .route("/api/v1/admin/users", post(admin_create_user))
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
    pub email: String,
    pub password: String,
}

/// Request payload for `POST /api/v1/admin/users`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateUserRequest {
    pub email: String,
    pub display_name: String,
    pub password: String,
    pub role: String,
}

/// Authenticated user summary embedded in login and refresh responses.
#[derive(Debug, Serialize, ToSchema)]
pub struct AuthUserSummary {
    pub id: Uuid,
    pub display_name: String,
    pub email: String,
    pub role: &'static str,
}

/// Access token response returned by `POST /api/v1/auth/login` and `POST /api/v1/auth/refresh`.
#[derive(Debug, Serialize, ToSchema)]
pub struct AuthTokenResponse {
    pub access_token: String,
    pub token_type: &'static str,
    pub expires_in: u64,
    pub user: AuthUserSummary,
}

/// User profile returned by `GET /api/v1/auth/me` and `POST /api/v1/admin/users`.
#[derive(Debug, Serialize, ToSchema)]
pub struct UserProfileResponse {
    pub id: Uuid,
    pub display_name: String,
    pub email: String,
    pub role: &'static str,
    pub is_active: bool,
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
    expires_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
    display_name: String,
    email: String,
    role: String,
    is_active: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct UserRow {
    id: Uuid,
    display_name: String,
    email: String,
    role: String,
    is_active: bool,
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

/// Authenticate with email and password, issuing an RS256 access token and HttpOnly refresh cookie.
#[utoipa::path(
    post,
    path = "/api/v1/auth/login",
    operation_id = "auth_login",
    tag = "auth",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Authenticated session with Bearer access token", body = AuthTokenResponse),
        (status = 400, description = "Invalid input", body = ErrorResponse),
        (status = 401, description = "Invalid credentials", body = ErrorResponse),
        (status = 403, description = "Account is inactive", body = ErrorResponse),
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

    // Perform credential lookup and CPU-bound Argon2id verification before opening a DB transaction or locking rows.
    let creds: Option<LoginCredentialsRow> = sqlx::query_as(
        "SELECT u.id, c.password_hash
         FROM users u
         JOIN user_credentials c ON c.user_id = u.id
         WHERE lower(trim(u.email)) = $1",
    )
    .bind(&email)
    .fetch_optional(&state.pool)
    .await?;

    let Some(creds) = creds else {
        return Err(ApiError::Unauthorized);
    };

    let valid_password = password::verify_password_async(req.password, creds.password_hash).await?;
    if !valid_password {
        return Err(ApiError::Unauthorized);
    }

    let mut tx = state.pool.begin().await?;
    let user: Option<UserRow> = sqlx::query_as(
        "SELECT id, display_name, email, role, is_active
         FROM users
         WHERE id = $1
         FOR UPDATE",
    )
    .bind(creds.id)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(user) = user else {
        return Err(ApiError::Unauthorized);
    };

    if !user.is_active {
        return Err(ApiError::Forbidden);
    }

    let role = Role::parse(&user.role)?;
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
        },
        role,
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
        (status = 200, description = "Rotated session with fresh Bearer access token", body = AuthTokenResponse),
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
                u.display_name, u.email, u.role, u.is_active
         FROM refresh_tokens rt
         JOIN users u ON u.id = rt.user_id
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
        },
        role,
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
        (status = 200, description = "Authenticated user profile", body = UserProfileResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
    )
)]
pub async fn me(State(state): State<AppState>, auth: AuthUser) -> Result<impl IntoResponse, ApiError> {
    let row: Option<UserRow> = sqlx::query_as(
        "SELECT id, display_name, email, role, is_active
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
    Ok((
        StatusCode::OK,
        Json(UserProfileResponse {
            id: row.id,
            display_name: row.display_name,
            email: row.email,
            role: role.as_str(),
            is_active: row.is_active,
        }),
    ))
}

/// Create a new local user account (admin-only, deprecated alias for `POST /api/v1/users`).
#[utoipa::path(
    post,
    path = "/api/v1/admin/users",
    operation_id = "admin_create_user",
    tag = "admin",
    security(("bearer_auth" = [])),
    request_body = CreateUserRequest,
    responses(
        (status = 201, description = "Created user profile", body = UserProfileResponse),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 409, description = "Duplicate email conflict", body = ConflictErrorResponse),
    )
)]
pub async fn admin_create_user(
    State(state): State<AppState>,
    _admin: AdminUser,
    Json(req): Json<CreateUserRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let email = normalize_email(&req.email);
    let display_name = req.display_name.trim().to_string();
    if email.is_empty() || !email.contains('@') || email.chars().any(char::is_whitespace) {
        return Err(ApiError::Validation(
            "a valid email address is required".to_string(),
        ));
    }
    if display_name.is_empty() {
        return Err(ApiError::Validation(
            "display_name must not be empty".to_string(),
        ));
    }
    password::validate_new_password(&req.password)?;
    let role = Role::parse(req.role.trim())?;
    let password_hash = password::hash_new_password_async(req.password).await?;

    let mut tx = state.pool.begin().await?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE lower(trim(email)) = $1)")
            .bind(&email)
            .fetch_one(&mut *tx)
            .await?;

    if exists {
        return Err(duplicate_email_conflict(&email));
    }

    let user_id = Uuid::now_v7();
    let insert_res = sqlx::query(
        "INSERT INTO users (id, display_name, email, role, is_active)
         VALUES ($1, $2, $3, $4, TRUE)",
    )
    .bind(user_id)
    .bind(&display_name)
    .bind(&email)
    .bind(role.as_str())
    .execute(&mut *tx)
    .await;

    if let Err(err) = insert_res {
        if is_unique_violation(&err) {
            return Err(duplicate_email_conflict(&email));
        }
        return Err(err.into());
    }

    sqlx::query(
        "INSERT INTO user_credentials (user_id, password_hash)
         VALUES ($1, $2)",
    )
    .bind(user_id)
    .bind(&password_hash)
    .execute(&mut *tx)
    .await?;

    link_shadow_tickets_tx(&mut tx, user_id, &email).await?;
    tx.commit().await?;

    Ok((
        StatusCode::CREATED,
        Json(UserProfileResponse {
            id: user_id,
            display_name,
            email,
            role: role.as_str(),
            is_active: true,
        }),
    ))
}

fn issue_session_response(
    state: &AppState,
    user: AuthUserSummary,
    role: Role,
    raw_refresh_token: &str,
) -> Result<Response, ApiError> {
    let access_token = state.jwt.issue_access_token(user.id, role)?;
    let max_age_secs = state.config.refresh_ttl_days.saturating_mul(86_400);
    let cookie =
        build_refresh_cookie_header(raw_refresh_token, max_age_secs, state.config.cookie_secure)?;

    Ok((
        StatusCode::OK,
        [(header::SET_COOKIE, cookie)],
        Json(AuthTokenResponse {
            access_token,
            token_type: "Bearer",
            expires_in: state.config.jwt_access_ttl_secs,
            user,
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
