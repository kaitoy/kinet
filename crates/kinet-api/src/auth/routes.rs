use std::net::IpAddr;

use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Utc};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::rate_limit::{self, ClientIp};
use crate::auth::totp::{self, TotpChallengeMode, TotpChallengePayload, TotpDevicePayload};
use crate::auth::{
    link_shadow_tickets_tx, normalize_email, password, session, AuthUser, AvatarStyle, Role,
};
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
        .route("/api/v1/auth/login/totp", post(login_totp))
        .route("/api/v1/auth/login-options", get(login_options))
        .route("/api/v1/auth/refresh", post(session::refresh))
        .route("/api/v1/auth/tenant", post(session::select_tenant))
        .route("/api/v1/auth/impersonate", post(session::impersonate))
        .route(
            "/api/v1/auth/impersonate/stop",
            post(session::stop_impersonating),
        )
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/me", get(me).patch(update_me))
        .route("/api/v1/auth/me/totp", patch(update_my_totp))
        .route("/api/v1/auth/me/password", post(change_my_password))
        .merge(crate::auth::email_verification::router())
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
    /// Name (slug) of the tenant the account belongs to; empty for a super admin.
    /// Ignored on a tenant's own subdomain, which always signs in to that tenant.
    #[serde(default)]
    pub tenant: Option<String>,
    pub email: String,
    pub password: String,
}

/// What the sign-in page needs to know about the address it was opened at.
#[derive(Debug, Serialize, ToSchema)]
pub struct LoginOptionsResponse {
    /// Tenant named by the subdomain, whether or not it exists; `None` on the main address.
    pub tenant: Option<String>,
    /// Whether the page may offer to create a tenant (`POST /api/v1/auth/signup`).
    pub signup: bool,
    /// Public CAPTCHA configuration when sign-up is offered and a CAPTCHA provider is active.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captcha: Option<crate::captcha::PublicCaptchaConfig>,
}

/// Authenticated user summary embedded in login and refresh responses.
#[derive(Debug, Serialize, ToSchema)]
pub struct AuthUserSummary {
    pub id: Uuid,
    pub display_name: String,
    pub email: String,
    pub role: &'static str,
    /// Whether the user's current email address has been verified for outbound notification emails.
    pub email_verified: bool,
    /// Timestamp when the user's current email address was verified (`None` when unverified).
    pub email_verified_at: Option<DateTime<Utc>>,
    /// Persisted seed-avatar variant (`"emblem"` or `"critter"`).
    pub avatar_style: &'static str,
    /// Timestamp when the user's custom avatar image was last updated (`None` when using a generated avatar).
    pub avatar_updated_at: Option<DateTime<Utc>>,
    /// Whether TOTP multi-factor authentication is enabled for this user.
    pub totp_enabled: bool,
    /// Whether the user has completed TOTP authenticator enrollment.
    pub totp_enrolled: bool,
    /// Whether the user's tenant requires TOTP multi-factor authentication (always `false` for super admins).
    pub totp_required_by_tenant: bool,
}

/// Access token response returned by `POST /api/v1/auth/login` and `POST /api/v1/auth/refresh`.
#[derive(Debug, Serialize, ToSchema)]
pub struct AuthTokenResponse {
    pub access_token: String,
    pub token_type: &'static str,
    pub expires_in: u64,
    /// The effective user: the impersonated one while an impersonation is active.
    pub user: AuthUserSummary,
    /// The user's tenant, or the one a super admin is browsing read-only.
    pub tenant: Option<session::TenantSummary>,
    /// Origin of the tenant's own subdomain address, or `None` when none applies.
    pub tenant_url: Option<String>,
    /// The super admin acting as `user`, if any.
    pub impersonated_by: Option<session::ImpersonatorSummary>,
    /// Attachment availability and size limit for the signed-in client.
    pub attachments: crate::attachments::AttachmentSettings,
}

/// Challenge payload returned by `POST /api/v1/auth/login` when a second TOTP step is required.
#[derive(Debug, Serialize, ToSchema)]
pub struct TotpChallengeResponse {
    /// Always `true` when the caller must complete `POST /api/v1/auth/login/totp`.
    pub totp_required: bool,
    /// Whether the caller must enroll a new authenticator (`"enroll"`) or verify an existing one (`"verify"`).
    pub mode: TotpChallengeMode,
    /// Provisioning URI for authenticator apps during [`TotpChallengeMode::Enroll`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub otpauth_uri: Option<String>,
    /// Base32 TOTP secret for manual entry during [`TotpChallengeMode::Enroll`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// Seconds until the pending challenge cookie expires.
    pub expires_in: u64,
}

/// Untagged response payload returned by `POST /api/v1/auth/login`.
#[derive(Debug, Serialize, ToSchema)]
#[serde(untagged)]
pub enum LoginResponse {
    /// Completed authentication session (when MFA is not required or the device is remembered).
    Session(Box<AuthTokenResponse>),
    /// Pending TOTP enrollment or verification challenge.
    Challenge(TotpChallengeResponse),
}

/// Request payload for `POST /api/v1/auth/login/totp`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct VerifyLoginTotpRequest {
    /// Six-digit RFC 6238 verification code (ASCII whitespace is ignored).
    pub code: String,
    /// When `true`, issues a 30-day remembered-device cookie scoped to this user.
    #[serde(default)]
    pub remember_device: bool,
}

/// User profile returned by `GET /api/v1/auth/me`, `PATCH /api/v1/auth/me`, and avatar endpoints.
#[derive(Debug, Serialize, ToSchema)]
pub struct UserProfileResponse {
    pub id: Uuid,
    pub display_name: String,
    pub email: String,
    pub role: &'static str,
    pub is_active: bool,
    /// Whether the user's current email address has been verified for outbound notification emails.
    pub email_verified: bool,
    /// Timestamp when the user's current email address was verified (`None` when unverified).
    pub email_verified_at: Option<DateTime<Utc>>,
    /// Persisted seed-avatar variant (`"emblem"` or `"critter"`).
    pub avatar_style: &'static str,
    /// Timestamp when the user's custom avatar image was last updated (`None` when using a generated avatar).
    pub avatar_updated_at: Option<DateTime<Utc>>,
    /// Whether TOTP multi-factor authentication is enabled for this user.
    pub totp_enabled: bool,
    /// Whether the user has completed TOTP authenticator enrollment.
    pub totp_enrolled: bool,
    /// Whether the user's tenant requires TOTP multi-factor authentication (always `false` for super admins).
    pub totp_required_by_tenant: bool,
}

/// Request payload for `PATCH /api/v1/auth/me`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateMyProfileRequest {
    /// Selected seed-avatar variant (`"emblem"` or `"critter"`).
    pub avatar_style: String,
}

/// Request payload for `PATCH /api/v1/auth/me/totp`.
#[derive(Deserialize, ToSchema)]
pub struct UpdateMyTotpRequest {
    /// Whether TOTP multi-factor authentication should be enabled for the account.
    pub enabled: bool,
    /// Current account password required to confirm the change.
    pub current_password: String,
}

/// Request payload for `POST /api/v1/auth/me/password`.
#[derive(Deserialize, ToSchema)]
pub struct ChangeMyPasswordRequest {
    /// The password the account has now.
    pub current_password: String,
    /// Replacement password (at least 12 characters, at most 1024 UTF-8 bytes).
    pub new_password: String,
}

#[derive(sqlx::FromRow)]
struct OwnCredentialsRow {
    email: String,
    tenant_slug: String,
    password_hash: String,
}

#[derive(Debug, sqlx::FromRow)]
struct LoginCredentialsRow {
    id: Uuid,
    password_hash: String,
}

#[derive(Debug, sqlx::FromRow)]
struct LoginLockedUserRow {
    id: Uuid,
    password_hash: String,
    is_active: bool,
    totp_enabled: bool,
    totp_enrolled: bool,
    totp_device_epoch: i64,
    tenant_require_mfa: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct LoginTotpUserRow {
    id: Uuid,
    is_active: bool,
    totp_enabled: bool,
    totp_secret: Option<String>,
    totp_last_step: Option<i64>,
    totp_device_epoch: i64,
    tenant_require_mfa: bool,
    password_hash: String,
}

/// Account columns behind a session or a profile.
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct UserRow {
    pub(crate) id: Uuid,
    pub(crate) tenant_id: Option<Uuid>,
    pub(crate) display_name: String,
    pub(crate) email: String,
    pub(crate) role: String,
    pub(crate) is_active: bool,
    pub(crate) email_verified_at: Option<DateTime<Utc>>,
    pub(crate) avatar_style: String,
    pub(crate) avatar_updated_at: Option<DateTime<Utc>>,
    pub(crate) token_version: i64,
    pub(crate) totp_enabled: bool,
    pub(crate) totp_enrolled: bool,
    pub(crate) totp_required_by_tenant: bool,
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

/// Report which tenant the address of the sign-in page stands for.
#[utoipa::path(
    get,
    path = "/api/v1/auth/login-options",
    operation_id = "auth_login_options",
    tag = "auth",
    responses(
        (status = 200, description = "Sign-in options of this address", body = ApiResponse<LoginOptionsResponse>),
    )
)]
pub async fn login_options(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let signup = crate::signup::is_available(&state, &headers).await?;
    let captcha = if signup {
        crate::captcha::get_public_captcha_config(&state.pool).await?
    } else {
        None
    };
    Ok(ApiOk(LoginOptionsResponse {
        tenant: tenant_of_host(&state, &headers),
        signup,
        captcha,
    }))
}

pub(crate) fn tenant_of_host(state: &AppState, headers: &HeaderMap) -> Option<String> {
    let host = headers.get(header::HOST)?.to_str().ok()?;
    state.config.tenant_from_host(host)
}

/// Authenticate with tenant name, email, and password, issuing an RS256 access token and HttpOnly refresh cookie.
#[utoipa::path(
    post,
    path = "/api/v1/auth/login",
    operation_id = "auth_login",
    tag = "auth",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Authenticated session or pending TOTP challenge", body = ApiResponse<LoginResponse>),
        (status = 400, description = "Invalid input", body = ErrorResponse),
        (status = 401, description = "Invalid credentials", body = ErrorResponse),
        (status = 403, description = "Account or tenant is inactive", body = ErrorResponse),
        (status = 429, description = "Too many failed sign-in attempts; see Retry-After header", body = ErrorResponse),
        (status = 503, description = "Authentication capacity temporarily exhausted; see Retry-After header", body = ErrorResponse),
    )
)]
pub async fn login(
    State(state): State<AppState>,
    ClientIp(client_ip): ClientIp,
    headers: HeaderMap,
    Json(req): Json<LoginRequest>,
) -> Result<Response, ApiError> {
    let email = normalize_email(&req.email);
    if email.is_empty() {
        return Err(ApiError::Validation("email must not be empty".to_string()));
    }

    // A missing or unknown tenant fails like a wrong password, so names cannot be probed.
    let tenant = tenant_of_host(&state, &headers)
        .unwrap_or_else(|| req.tenant.unwrap_or_default().trim().to_lowercase());

    // Enforce account and client-IP lockout before user lookup or Argon2id work so locked
    // attempts neither consume hashing capacity nor reveal whether an account exists.
    rate_limit::check_login_allowed(&state.pool, &tenant, &email, client_ip).await?;

    // Perform credential lookup and CPU-bound Argon2id verification before opening a DB transaction or locking rows.
    let creds: Option<LoginCredentialsRow> = sqlx::query_as(
        "SELECT u.id, c.password_hash
         FROM users u
         JOIN user_credentials c ON c.user_id = u.id
         LEFT JOIN tenants t ON t.id = u.tenant_id
         WHERE lower(trim(u.email)) = $1
           AND COALESCE(t.slug, '') = $2",
    )
    .bind(&email)
    .bind(&tenant)
    .fetch_optional(&state.pool)
    .await?;

    let valid_password = verify_password_counting_failures(
        &state,
        &tenant,
        &email,
        client_ip,
        req.password,
        creds.as_ref().map(|creds| creds.password_hash.as_str()),
    )
    .await?;
    let Some(creds) = creds.filter(|_| valid_password) else {
        return Err(ApiError::Unauthorized);
    };

    // Re-read active status, password hash, and MFA state under the user row lock so concurrent
    // password changes, resets, deactivations, or MFA toggles during Argon2id cannot be bypassed.
    let mut tx = state.pool.begin().await?;
    let live: Option<LoginLockedUserRow> = sqlx::query_as(
        "SELECT u.id, c.password_hash,
                u.is_active AND COALESCE(t.is_active, TRUE) AS is_active,
                u.totp_enabled, (u.totp_secret IS NOT NULL) AS totp_enrolled,
                u.totp_device_epoch,
                COALESCE(t.require_mfa, FALSE) AS tenant_require_mfa
         FROM users u
         JOIN user_credentials c ON c.user_id = u.id
         LEFT JOIN tenants t ON t.id = u.tenant_id
         WHERE u.id = $1
         FOR UPDATE OF u",
    )
    .bind(creds.id)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(live) = live else {
        drop(tx);
        return Err(ApiError::Unauthorized);
    };
    if live.password_hash != creds.password_hash {
        drop(tx);
        return Err(ApiError::Unauthorized);
    }
    if !live.is_active {
        drop(tx);
        return Err(ApiError::Forbidden);
    }

    let now_unix = Utc::now().timestamp();
    let mfa_required = live.totp_enabled || live.tenant_require_mfa;
    let device_remembered = totp::decode_device_cookie(&state.cipher, &headers, now_unix)
        .is_some_and(|payload| {
            payload.user_id == live.id
                && payload.device_epoch == live.totp_device_epoch
                && live.totp_enrolled
        });

    if mfa_required && !device_remembered {
        drop(tx);
        let (mode, pending_secret, otpauth_uri, secret) = if live.totp_enrolled {
            (TotpChallengeMode::Verify, None, None, None)
        } else {
            let generated = totp::generate_secret_base32();
            let uri = totp::build_otpauth_uri(&tenant, &email, &generated);
            (
                TotpChallengeMode::Enroll,
                Some(generated.clone()),
                Some(uri),
                Some(generated),
            )
        };

        let payload = TotpChallengePayload {
            user_id: live.id,
            tenant_slug: tenant,
            email,
            mode,
            pending_secret,
            expected_password_hash: live.password_hash,
            expected_device_epoch: live.totp_device_epoch,
            exp: now_unix + totp::TOTP_CHALLENGE_TTL_SECS,
        };
        let challenge_cookie =
            totp::encode_challenge_cookie(&state.cipher, &payload, state.config.cookie_secure)?;

        let mut resp = (
            StatusCode::OK,
            ApiOk(LoginResponse::Challenge(TotpChallengeResponse {
                totp_required: true,
                mode,
                otpauth_uri,
                secret,
                expires_in: totp::TOTP_CHALLENGE_TTL_SECS as u64,
            })),
        )
            .into_response();
        resp.headers_mut()
            .append(header::SET_COOKIE, challenge_cookie);
        return Ok(resp);
    }

    rate_limit::clear_account_failures_tx(&mut tx, &tenant, &email).await?;
    let mut resp = open_session(&state, tx, live.id, Some(&creds.password_hash), None).await?;
    resp.headers_mut().append(
        header::SET_COOKIE,
        totp::clear_challenge_cookie(state.config.cookie_secure)?,
    );
    Ok(resp)
}

/// Complete a pending two-step TOTP enrollment or verification challenge and issue a session.
#[utoipa::path(
    post,
    path = "/api/v1/auth/login/totp",
    operation_id = "auth_login_totp",
    tag = "auth",
    request_body = VerifyLoginTotpRequest,
    responses(
        (status = 200, description = "Authenticated session with Bearer access token", body = ApiResponse<AuthTokenResponse>),
        (status = 400, description = "Malformed verification code", body = ErrorResponse),
        (status = 401, description = "Invalid code or expired/invalid challenge", body = ErrorResponse),
        (status = 403, description = "Account or tenant is inactive", body = ErrorResponse),
        (status = 429, description = "Too many failed sign-in attempts; see Retry-After header", body = ErrorResponse),
    )
)]
pub async fn login_totp(
    State(state): State<AppState>,
    ClientIp(client_ip): ClientIp,
    headers: HeaderMap,
    Json(req): Json<VerifyLoginTotpRequest>,
) -> Result<Response, ApiError> {
    let now_unix = Utc::now().timestamp();
    let Some(challenge) = totp::decode_challenge_cookie(&state.cipher, &headers, now_unix) else {
        return totp_challenge_expired_response(state.config.cookie_secure);
    };

    rate_limit::check_login_allowed(
        &state.pool,
        &challenge.tenant_slug,
        &challenge.email,
        client_ip,
    )
    .await?;

    let normalized_code = totp::normalize_totp_code(&req.code)?;

    let mut tx = state.pool.begin().await?;
    let user: Option<LoginTotpUserRow> = sqlx::query_as(
        "SELECT u.id,
                u.is_active AND COALESCE(t.is_active, TRUE) AS is_active,
                u.totp_enabled, u.totp_secret, u.totp_last_step, u.totp_device_epoch,
                COALESCE(t.require_mfa, FALSE) AS tenant_require_mfa,
                c.password_hash
         FROM users u
         JOIN user_credentials c ON c.user_id = u.id
         LEFT JOIN tenants t ON t.id = u.tenant_id
         WHERE u.id = $1
         FOR UPDATE OF u",
    )
    .bind(challenge.user_id)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(user) = user else {
        drop(tx);
        return totp_challenge_expired_response(state.config.cookie_secure);
    };
    if user.password_hash != challenge.expected_password_hash
        || user.totp_device_epoch != challenge.expected_device_epoch
    {
        drop(tx);
        return totp_challenge_expired_response(state.config.cookie_secure);
    }
    if !user.is_active {
        drop(tx);
        return forbidden_clearing_challenge(state.config.cookie_secure);
    }

    let secret_plain = match challenge.mode {
        TotpChallengeMode::Enroll => {
            if !(user.totp_enabled || user.tenant_require_mfa) || user.totp_secret.is_some() {
                drop(tx);
                return totp_challenge_expired_response(state.config.cookie_secure);
            }
            let Some(pending) = challenge.pending_secret else {
                drop(tx);
                return totp_challenge_expired_response(state.config.cookie_secure);
            };
            pending
        }
        TotpChallengeMode::Verify => {
            let Some(encrypted) = user.totp_secret.as_deref() else {
                drop(tx);
                return totp_challenge_expired_response(state.config.cookie_secure);
            };
            state
                .cipher
                .decrypt(encrypted)
                .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))?
        }
    };

    let Some(matched_step) = totp::verify_totp_code(
        &secret_plain,
        &normalized_code,
        now_unix,
        user.totp_last_step,
    )?
    else {
        drop(tx);
        rate_limit::record_login_failure(
            &state.pool,
            &state.config.login_rate_limit,
            &challenge.tenant_slug,
            &challenge.email,
            client_ip,
        )
        .await?;
        return Ok(totp_invalid_error().into_response());
    };

    let next_device_epoch = match challenge.mode {
        TotpChallengeMode::Enroll => {
            let encrypted = state
                .cipher
                .encrypt(&secret_plain)
                .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))?;
            sqlx::query(
                "UPDATE users
                 SET totp_enabled = TRUE,
                     totp_secret = $1,
                     totp_last_step = $2,
                     totp_device_epoch = totp_device_epoch + 1,
                     updated_at = NOW()
                 WHERE id = $3",
            )
            .bind(encrypted)
            .bind(matched_step)
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
            user.totp_device_epoch + 1
        }
        TotpChallengeMode::Verify => {
            sqlx::query(
                "UPDATE users
                 SET totp_last_step = $1,
                     updated_at = NOW()
                 WHERE id = $2",
            )
            .bind(matched_step)
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
            user.totp_device_epoch
        }
    };

    rate_limit::clear_account_failures_tx(&mut tx, &challenge.tenant_slug, &challenge.email)
        .await?;

    let mut resp = open_session(
        &state,
        tx,
        user.id,
        Some(&challenge.expected_password_hash),
        None,
    )
    .await?;
    resp.headers_mut().append(
        header::SET_COOKIE,
        totp::clear_challenge_cookie(state.config.cookie_secure)?,
    );
    if req.remember_device {
        let device_cookie = totp::encode_device_cookie(
            &state.cipher,
            &TotpDevicePayload {
                user_id: user.id,
                device_epoch: next_device_epoch,
                exp: now_unix + totp::TOTP_DEVICE_TTL_SECS,
            },
            state.config.cookie_secure,
        )?;
        resp.headers_mut().append(header::SET_COOKIE, device_cookie);
    }
    Ok(resp)
}

fn totp_challenge_expired_response(secure: bool) -> Result<Response, ApiError> {
    let cleared = totp::clear_challenge_cookie(secure)?;
    let mut resp = ApiError::UnauthorizedCode {
        code: "totp_challenge_expired",
        message: "Your verification session expired. Please sign in again.".to_string(),
    }
    .into_response();
    resp.headers_mut().append(header::SET_COOKIE, cleared);
    Ok(resp)
}

fn forbidden_clearing_challenge(secure: bool) -> Result<Response, ApiError> {
    let cleared = totp::clear_challenge_cookie(secure)?;
    let mut resp = ApiError::Forbidden.into_response();
    resp.headers_mut().append(header::SET_COOKIE, cleared);
    Ok(resp)
}

fn totp_invalid_error() -> ApiError {
    ApiError::UnauthorizedCode {
        code: "totp_invalid",
        message: "Invalid verification code.".to_string(),
    }
}

/// Verify `password`, recording a failed sign-in for the account and client IP when it is wrong.
/// Call `rate_limit::check_login_allowed` first.
///
/// Without an account (`password_hash` is `None`) it still spends the time of a verification, or
/// the faster response would reveal that there is none, and always fails.
async fn verify_password_counting_failures(
    state: &AppState,
    tenant: &str,
    email: &str,
    client_ip: Option<IpAddr>,
    password: String,
    password_hash: Option<&str>,
) -> Result<bool, ApiError> {
    let matches = password::verify_password_async_with_limiter(
        password,
        password_hash
            .unwrap_or_else(|| password::dummy_password_hash())
            .to_string(),
        &state.password_limiter,
    )
    .await?;
    let valid = matches && password_hash.is_some();
    if !valid {
        rate_limit::record_login_failure(
            &state.pool,
            &state.config.login_rate_limit,
            tenant,
            email,
            client_ip,
        )
        .await?;
    }
    Ok(valid)
}

/// Sign `user_id` in, commit `tx`, and return the session response with its refresh cookie.
///
/// When `expected_password_hash` is provided, re-verifies under the user's `FOR UPDATE` row lock
/// that `user_credentials.password_hash` has not changed since password verification ran.
/// `selected_tenant_id` is the tenant a super admin keeps browsing; it is ignored for other users.
pub(crate) async fn open_session(
    state: &AppState,
    mut tx: Transaction<'_, Postgres>,
    user_id: Uuid,
    expected_password_hash: Option<&str>,
    selected_tenant_id: Option<Uuid>,
) -> Result<Response, ApiError> {
    let user: Option<UserRow> = sqlx::query_as(
        "SELECT u.id, u.display_name, u.email, u.role, u.is_active AND COALESCE(t.is_active, TRUE) AS is_active,
                u.email_verified_at, u.avatar_style, u.avatar_updated_at, u.tenant_id, u.token_version,
                u.totp_enabled, (u.totp_secret IS NOT NULL) AS totp_enrolled,
                COALESCE(t.require_mfa, FALSE) AS totp_required_by_tenant
         FROM users u
         LEFT JOIN tenants t ON t.id = u.tenant_id
         WHERE u.id = $1
         FOR UPDATE OF u",
    )
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(user) = user else {
        return Err(ApiError::Unauthorized);
    };

    if let Some(expected_hash) = expected_password_hash {
        let current_hash: Option<String> =
            sqlx::query_scalar("SELECT password_hash FROM user_credentials WHERE user_id = $1")
                .bind(user.id)
                .fetch_optional(&mut *tx)
                .await?;
        if current_hash.as_deref() != Some(expected_hash) {
            return Err(ApiError::Unauthorized);
        }
    }

    if !user.is_active {
        return Err(ApiError::Forbidden);
    }

    link_shadow_tickets_tx(&mut tx, user.id, &normalize_email(&user.email)).await?;
    let selected_tenant_id = selected_tenant_id.filter(|_| user.tenant_id.is_none());
    let raw_refresh = session::insert_refresh_token(
        &mut tx,
        user.id,
        state.config.refresh_ttl_days,
        selected_tenant_id,
        None,
    )
    .await?;
    let tenant = session::load_tenant(&mut *tx, user.tenant_id.or(selected_tenant_id)).await?;
    let session = session::SessionIdentity::new(user, tenant, None, None)?;
    tx.commit().await?;

    issue_session_response(state, session, &raw_refresh)
}

/// Revoke the current refresh token (if present) and clear the HttpOnly refresh cookie.
///
/// Sends the clearing `Set-Cookie` header even if server-side revocation fails so the browser
/// drops the cookie immediately while still reporting the error to the client.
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
) -> Result<Response, ApiError> {
    let cleared = build_refresh_cookie_header("", 0, state.config.cookie_secure)?;
    let cleared_challenge = totp::clear_challenge_cookie(state.config.cookie_secure)?;

    if let Some(raw_cookie) = extract_cookie(&headers, REFRESH_COOKIE_NAME) {
        let revoke_result = async {
            let mut tx = state.pool.begin().await?;
            revoke_token(&mut tx, &raw_cookie).await?;
            tx.commit().await
        }
        .await;
        if let Err(err) = revoke_result {
            let mut resp = ApiError::from(err).into_response();
            resp.headers_mut().append(header::SET_COOKIE, cleared);
            resp.headers_mut()
                .append(header::SET_COOKIE, cleared_challenge);
            return Ok(resp);
        }
    }

    let mut resp = StatusCode::NO_CONTENT.into_response();
    resp.headers_mut().append(header::SET_COOKIE, cleared);
    resp.headers_mut()
        .append(header::SET_COOKIE, cleared_challenge);
    Ok(resp)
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
        "SELECT u.id, u.tenant_id, u.display_name, u.email, u.role, u.is_active, u.email_verified_at,
                u.avatar_style, u.avatar_updated_at, u.token_version,
                u.totp_enabled, (u.totp_secret IS NOT NULL) AS totp_enrolled,
                COALESCE(t.require_mfa, FALSE) AS totp_required_by_tenant
         FROM users u
         LEFT JOIN tenants t ON t.id = u.tenant_id
         WHERE u.id = $1",
    )
    .bind(auth.user_id)
    .fetch_optional(&state.pool)
    .await?;

    let Some(row) = row else {
        return Err(ApiError::Unauthorized);
    };

    Ok(ApiOk(user_row_to_profile(row)?))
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
         RETURNING id, tenant_id, display_name, email, role, is_active, email_verified_at,
                   avatar_style, avatar_updated_at, token_version,
                   totp_enabled, (totp_secret IS NOT NULL) AS totp_enrolled,
                   COALESCE((SELECT t.require_mfa FROM tenants t WHERE t.id = users.tenant_id), FALSE) AS totp_required_by_tenant",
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

    Ok(ApiOk(user_row_to_profile(row)?))
}

#[derive(sqlx::FromRow)]
struct UpdateMyTotpAccountRow {
    tenant_id: Option<Uuid>,
    email: String,
    tenant_slug: String,
    password_hash: String,
}

#[derive(Debug, sqlx::FromRow)]
struct UpdateMyTotpLockedRow {
    password_hash: String,
    is_active: bool,
    tenant_require_mfa: bool,
}

fn user_row_to_profile(row: UserRow) -> Result<UserProfileResponse, ApiError> {
    let role = Role::parse(&row.role)?;
    let avatar_style = AvatarStyle::parse(&row.avatar_style)?;
    Ok(UserProfileResponse {
        id: row.id,
        display_name: row.display_name,
        email: row.email,
        role: role.as_str(),
        is_active: row.is_active,
        email_verified: row.email_verified_at.is_some(),
        email_verified_at: row.email_verified_at,
        avatar_style: avatar_style.as_str(),
        avatar_updated_at: row.avatar_updated_at,
        totp_enabled: row.totp_enabled,
        totp_enrolled: row.totp_enrolled,
        totp_required_by_tenant: row.totp_required_by_tenant,
    })
}

/// Enable or disable TOTP multi-factor authentication for the authenticated user.
///
/// Requires the current account password. Wrong current passwords count as failed sign-ins and
/// return `400`, because `401` tells clients that the session itself is invalid. Active sessions
/// remain signed in; disabling MFA clears the stored secret, invalidates remembered devices, and
/// sends a clearing `kinet_totp_device` cookie.
#[utoipa::path(
    patch,
    path = "/api/v1/auth/me/totp",
    operation_id = "auth_update_my_totp",
    tag = "auth",
    security(("bearer_auth" = [])),
    request_body = UpdateMyTotpRequest,
    responses(
        (status = 200, description = "Updated authenticated user profile", body = ApiResponse<UserProfileResponse>),
        (status = 400, description = "Current password is incorrect", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Account or tenant is inactive, or not allowed while impersonating", body = ErrorResponse),
        (status = 409, description = "Two-factor authentication is required by the tenant", body = ErrorResponse),
        (status = 429, description = "Too many failed attempts; see Retry-After header", body = ErrorResponse),
        (status = 503, description = "Password hashing capacity temporarily exhausted; see Retry-After header", body = ErrorResponse),
    )
)]
pub async fn update_my_totp(
    State(state): State<AppState>,
    auth: AuthUser,
    ClientIp(client_ip): ClientIp,
    Json(req): Json<UpdateMyTotpRequest>,
) -> Result<Response, ApiError> {
    if auth.impersonation_event_id.is_some() {
        return Err(ApiError::Forbidden);
    }

    let account: UpdateMyTotpAccountRow = sqlx::query_as(
        "SELECT u.tenant_id, u.email, COALESCE(t.slug, '') AS tenant_slug, c.password_hash
         FROM users u
         JOIN user_credentials c ON c.user_id = u.id
         LEFT JOIN tenants t ON t.id = u.tenant_id
         WHERE u.id = $1",
    )
    .bind(auth.user_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::Unauthorized)?;
    let email = normalize_email(&account.email);

    rate_limit::check_login_allowed(&state.pool, &account.tenant_slug, &email, client_ip).await?;
    let valid_password = verify_password_counting_failures(
        &state,
        &account.tenant_slug,
        &email,
        client_ip,
        req.current_password,
        Some(&account.password_hash),
    )
    .await?;
    if !valid_password {
        return Err(ApiError::Validation(
            "current password is incorrect".to_string(),
        ));
    }

    let mut tx = state.pool.begin().await?;
    let locked_tenant_require_mfa = if !req.enabled {
        if let Some(tenant_id) = account.tenant_id {
            // Lock the tenant row before the user row (matching `tenants::update_tenant`) so
            // concurrent MFA enforcement updates serialize without risking a deadlock.
            Some(
                sqlx::query_scalar::<_, bool>(
                    "SELECT require_mfa FROM tenants WHERE id = $1 FOR SHARE",
                )
                .bind(tenant_id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(ApiError::Unauthorized)?,
            )
        } else {
            None
        }
    } else {
        None
    };

    let live: UpdateMyTotpLockedRow = sqlx::query_as(
        "SELECT c.password_hash,
                u.is_active AND COALESCE(t.is_active, TRUE) AS is_active,
                COALESCE(t.require_mfa, FALSE) AS tenant_require_mfa
         FROM users u
         JOIN user_credentials c ON c.user_id = u.id
         LEFT JOIN tenants t ON t.id = u.tenant_id
         WHERE u.id = $1
         FOR UPDATE OF u",
    )
    .bind(auth.user_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::Unauthorized)?;

    if live.password_hash != account.password_hash {
        return Err(ApiError::Unauthorized);
    }
    if !live.is_active {
        return Err(ApiError::Forbidden);
    }
    let tenant_require_mfa = locked_tenant_require_mfa.unwrap_or(live.tenant_require_mfa);
    if !req.enabled && tenant_require_mfa {
        return Err(ApiError::BusinessConflict(
            "two-factor authentication is required by your tenant".to_string(),
        ));
    }

    let row: UserRow = if req.enabled {
        sqlx::query_as(
            "UPDATE users
             SET totp_enabled = TRUE,
                 updated_at = NOW()
             WHERE id = $1
             RETURNING id, tenant_id, display_name, email, role, is_active, email_verified_at,
                       avatar_style, avatar_updated_at, token_version,
                       totp_enabled, (totp_secret IS NOT NULL) AS totp_enrolled,
                       $2 AS totp_required_by_tenant",
        )
        .bind(auth.user_id)
        .bind(tenant_require_mfa)
        .fetch_one(&mut *tx)
        .await?
    } else {
        sqlx::query_as(
            "UPDATE users
             SET totp_enabled = FALSE,
                 totp_secret = NULL,
                 totp_last_step = NULL,
                 totp_device_epoch = totp_device_epoch + 1,
                 updated_at = NOW()
             WHERE id = $1
             RETURNING id, tenant_id, display_name, email, role, is_active, email_verified_at,
                       avatar_style, avatar_updated_at, token_version,
                       totp_enabled, (totp_secret IS NOT NULL) AS totp_enrolled,
                       $2 AS totp_required_by_tenant",
        )
        .bind(auth.user_id)
        .bind(tenant_require_mfa)
        .fetch_one(&mut *tx)
        .await?
    };

    rate_limit::clear_account_failures_tx(&mut tx, &account.tenant_slug, &email).await?;
    tx.commit().await?;

    let mut resp = ApiOk(user_row_to_profile(row)?).into_response();
    if !req.enabled {
        resp.headers_mut().append(
            header::SET_COOKIE,
            totp::clear_device_cookie(state.config.cookie_secure)?,
        );
    }
    Ok(resp)
}

/// Change the caller's own password, end all their sessions, and start a new one for this client.
///
/// Wrong current passwords count as failed sign-ins, so a stolen session cannot be used to guess
/// the password. They yield `400`, because `401` tells clients that the session itself is invalid.
#[utoipa::path(
    post,
    path = "/api/v1/auth/me/password",
    operation_id = "auth_change_my_password",
    tag = "auth",
    security(("bearer_auth" = [])),
    request_body = ChangeMyPasswordRequest,
    responses(
        (status = 200, description = "Password changed; all earlier sessions are revoked and replaced by this one", body = ApiResponse<AuthTokenResponse>),
        (status = 400, description = "Current password is incorrect or new password is invalid", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Not allowed while impersonating", body = ErrorResponse),
        (status = 429, description = "Too many failed attempts; see Retry-After header", body = ErrorResponse),
        (status = 503, description = "Password hashing capacity temporarily exhausted; see Retry-After header", body = ErrorResponse),
    )
)]
pub async fn change_my_password(
    State(state): State<AppState>,
    auth: AuthUser,
    ClientIp(client_ip): ClientIp,
    Json(req): Json<ChangeMyPasswordRequest>,
) -> Result<impl IntoResponse, ApiError> {
    if auth.impersonation_event_id.is_some() {
        return Err(ApiError::Forbidden);
    }
    password::validate_password_input(&req.new_password)?;

    let account: OwnCredentialsRow = sqlx::query_as(
        "SELECT u.email, COALESCE(t.slug, '') AS tenant_slug, c.password_hash
         FROM users u
         JOIN user_credentials c ON c.user_id = u.id
         LEFT JOIN tenants t ON t.id = u.tenant_id
         WHERE u.id = $1",
    )
    .bind(auth.user_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::Unauthorized)?;
    let email = normalize_email(&account.email);

    rate_limit::check_login_allowed(&state.pool, &account.tenant_slug, &email, client_ip).await?;
    let valid_password = verify_password_counting_failures(
        &state,
        &account.tenant_slug,
        &email,
        client_ip,
        req.current_password,
        Some(&account.password_hash),
    )
    .await?;
    if !valid_password {
        return Err(ApiError::Validation(
            "current password is incorrect".to_string(),
        ));
    }
    let new_hash =
        password::hash_password_async_with_limiter(req.new_password, &state.password_limiter)
            .await?;

    let mut tx = state.pool.begin().await?;
    rate_limit::clear_account_failures_tx(&mut tx, &account.tenant_slug, &email).await?;
    // Locks the user row, so the password cannot change between the check below and the commit.
    revoke_all_active_tokens(&mut tx, &[auth.user_id]).await?;
    let updated = sqlx::query(
        "UPDATE user_credentials SET password_hash = $1, updated_at = NOW()
         WHERE user_id = $2 AND password_hash = $3",
    )
    .bind(&new_hash)
    .bind(auth.user_id)
    .bind(&account.password_hash)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        // The password was reset after it was verified above, which also ended this session.
        return Err(ApiError::Unauthorized);
    }
    sqlx::query(
        "UPDATE users
         SET totp_device_epoch = totp_device_epoch + 1,
             updated_at = NOW()
         WHERE id = $1",
    )
    .bind(auth.user_id)
    .execute(&mut *tx)
    .await?;
    open_session(&state, tx, auth.user_id, None, auth.tenant_id).await
}

pub(crate) fn issue_session_response(
    state: &AppState,
    session: session::SessionIdentity,
    raw_refresh_token: &str,
) -> Result<Response, ApiError> {
    let access_token = state.jwt.issue_session_token(
        session.user.id,
        session.role,
        session.tenant.as_ref().map(|tenant| tenant.id),
        session.impersonation_event_id,
        session.token_version,
    )?;
    let max_age_secs = state.config.refresh_ttl_days.saturating_mul(86_400);
    let cookie =
        build_refresh_cookie_header(raw_refresh_token, max_age_secs, state.config.cookie_secure)?;

    let tenant_url = session
        .tenant
        .as_ref()
        .and_then(|tenant| state.config.tenant_origin(&tenant.slug));

    Ok((
        StatusCode::OK,
        [(header::SET_COOKIE, cookie)],
        ApiOk(AuthTokenResponse {
            access_token,
            token_type: "Bearer",
            expires_in: state.config.jwt_access_ttl_secs,
            user: session.user,
            tenant: session.tenant,
            tenant_url,
            impersonated_by: session.impersonated_by,
            attachments: crate::attachments::AttachmentSettings::from_state(state),
        }),
    )
        .into_response())
}

/// Revoke the session of one raw refresh token, ending any impersonation it was carrying out.
///
/// Acquires locks in `users` -> `refresh_tokens` order to serialize with concurrent rotations.
/// If the presented token was already revoked (for example, a stolen cookie was rotated before
/// sign-out), treats it as token reuse and revokes every active session of that user.
pub(crate) async fn revoke_token(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    raw: &str,
) -> Result<(), sqlx::Error> {
    let token_hash = hash_token(raw);
    let user_id: Option<Uuid> =
        sqlx::query_scalar("SELECT user_id FROM refresh_tokens WHERE token_hash = $1")
            .bind(&token_hash)
            .fetch_optional(&mut **tx)
            .await?;
    let Some(user_id) = user_id else {
        return Ok(());
    };

    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(user_id)
        .execute(&mut **tx)
        .await?;

    let revoked_at: Option<Option<DateTime<Utc>>> = sqlx::query_scalar(
        "SELECT revoked_at FROM refresh_tokens WHERE token_hash = $1 FOR UPDATE",
    )
    .bind(&token_hash)
    .fetch_optional(&mut **tx)
    .await?;

    let Some(revoked_at) = revoked_at else {
        return Ok(());
    };

    if revoked_at.is_some() {
        revoke_all_active_tokens(tx, &[user_id]).await?;
    } else {
        sqlx::query(
            "WITH revoked AS (
                 UPDATE refresh_tokens SET revoked_at = NOW()
                 WHERE token_hash = $1 AND revoked_at IS NULL
                 RETURNING impersonation_event_id
             )
             UPDATE impersonation_events SET ended_at = NOW()
             WHERE ended_at IS NULL AND id IN (SELECT impersonation_event_id FROM revoked)",
        )
        .bind(&token_hash)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Revoke every active session of the given users, bump `users.token_version` so existing access
/// tokens are rejected immediately, disconnect their MCP apps, and end any impersonations they were
/// carrying out or targeted by.
///
/// Locks the users in id order, so that concurrent calls cannot deadlock.
///
/// Deletes the refresh tokens instead of marking them revoked: presenting a revoked one counts as
/// token theft, so a browser signed out here would later end the sessions the user starts next.
pub(crate) async fn revoke_all_active_tokens(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_ids: &[Uuid],
) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT id FROM users WHERE id = ANY($1) ORDER BY id FOR UPDATE")
        .bind(user_ids)
        .execute(&mut **tx)
        .await?;
    sqlx::query("UPDATE users SET token_version = token_version + 1 WHERE id = ANY($1)")
        .bind(user_ids)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM oauth_connections WHERE user_id = ANY($1)")
        .bind(user_ids)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "WITH deleted AS (
             DELETE FROM refresh_tokens WHERE user_id = ANY($1)
             RETURNING impersonation_event_id
         )
         UPDATE impersonation_events SET ended_at = NOW()
         WHERE ended_at IS NULL AND id IN (SELECT impersonation_event_id FROM deleted)",
    )
    .bind(user_ids)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE impersonation_events SET ended_at = NOW()
         WHERE ended_at IS NULL AND target_user_id = ANY($1)",
    )
    .bind(user_ids)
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

/// Generate an opaque secret, for a refresh cookie or an emailed link.
pub(crate) fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Hash a token from [`generate_token`] into the form the database stores.
pub(crate) fn hash_token(raw: &str) -> String {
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
