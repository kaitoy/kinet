//! Email address verification workflow for outbound notification emails.
//!
//! Accounts created by a tenant admin (`POST /api/v1/users`) or given a new email address
//! (`PATCH /api/v1/users/{id}`) start with `email_verified_at = NULL` and do not receive outbound
//! ticket notification emails until the mailbox owner confirms the address via
//! `POST /api/v1/auth/verify-email`. Verification emails themselves contain only fixed prose (no
//! user- or tenant-supplied text) and are rate-limited per user, per recipient, and per tenant.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::routes::{generate_token, hash_token};
use crate::auth::{normalize_email, AuthUser};
use crate::error::{ApiError, ErrorResponse};
use crate::notifications::resolve_message_id_domain;
use crate::notifications::smtp::{
    resolve_smtp_config, OutboundEmailMessage, ResolvedSmtpConfig, SmtpResolveState,
};
use crate::response::{ApiOk, ApiResponse};
use crate::AppState;

/// How long an email verification link stays valid in hours.
pub const VERIFICATION_TOKEN_TTL_HOURS: i32 = 24;

/// Minimum cooldown in seconds between two verification emails for the same user account.
pub const RESEND_COOLDOWN_SECS: i32 = 60;

/// Maximum verification emails sent to a single recipient address in any 24-hour window.
pub const MAX_VERIFICATION_PER_EMAIL_PER_DAY: i64 = 5;

const VERIFICATION_EMAIL_SUBJECT: &str = "Verify your email address for kinet";

/// Build the router for email verification endpoints (`/api/v1/auth/verify-email` and
/// `/api/v1/auth/me/resend-verification`).
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/verify-email", post(verify_email))
        .route(
            "/api/v1/auth/me/resend-verification",
            post(resend_verification),
        )
}

/// Request payload for `POST /api/v1/auth/verify-email`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct VerifyEmailRequest {
    /// Opaque verification token from the emailed confirmation link.
    pub token: String,
}

/// Response payload returned after confirming an email address via `POST /api/v1/auth/verify-email`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct VerifyEmailResponse {
    /// Always `true` once verification succeeds.
    pub email_verified: bool,
    /// UTC timestamp recorded in `users.email_verified_at`.
    pub email_verified_at: DateTime<Utc>,
}

/// Outcome of attempting to issue and send a verification email.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VerificationSendOutcome {
    /// A verification token was stored and the email was accepted by the SMTP relay.
    Sent,
    /// SMTP delivery or `APP_BASE_URL` is not configured; nothing was sent.
    NotConfigured,
    /// Sending was skipped because a cooldown or daily quota was reached.
    RateLimited(String),
    /// The SMTP relay rejected or failed to deliver the verification email.
    DeliveryFailed,
}

#[derive(Debug, sqlx::FromRow)]
struct VerificationTokenRow {
    id: Uuid,
    tenant_id: Uuid,
    user_id: Uuid,
    email: String,
    expires_at: DateTime<Utc>,
    consumed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, sqlx::FromRow)]
struct VerifyUserRow {
    email: String,
    active: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct ResendUserRow {
    id: Uuid,
    tenant_id: Option<Uuid>,
    email: String,
    active: bool,
    email_verified_at: Option<DateTime<Utc>>,
}

async fn mail_setup(state: &AppState) -> Result<Option<(ResolvedSmtpConfig, &str)>, ApiError> {
    let Some(base_url) = state.config.app_base_url.as_deref() else {
        return Ok(None);
    };
    Ok(
        match resolve_smtp_config(&state.pool, &state.cipher).await? {
            SmtpResolveState::Ready(smtp) => Some((smtp, base_url)),
            SmtpResolveState::Disabled | SmtpResolveState::Undecryptable => None,
        },
    )
}

/// Render fixed-prose verification email text containing no user- or tenant-supplied strings.
///
/// The token goes in the URL fragment, which browsers never send, so it stays out of access logs.
fn verification_email_body(base_url: &str, token: &str) -> String {
    format!(
        "Please verify this email address to receive notification emails from kinet.\n\n\
         Open this link within {VERIFICATION_TOKEN_TTL_HOURS} hours to confirm your address:\n\n\
         {base_url}/verify-email#{token}\n\n\
         If you did not expect this email, you can ignore it. No notification emails will be \
         sent to this address until it is verified.\n"
    )
}

fn invalid_token_error() -> ApiError {
    ApiError::Validation("this verification link is invalid, already used, or expired".to_string())
}

/// Issue a single-use verification token and send a fixed-prose confirmation email if SMTP and
/// `APP_BASE_URL` are configured and within cooldown and daily rate limits.
pub(crate) async fn send_verification_email(
    state: &AppState,
    tenant_id: Uuid,
    user_id: Uuid,
    raw_email: &str,
) -> Result<VerificationSendOutcome, ApiError> {
    let Some((smtp, base_url)) = mail_setup(state).await? else {
        return Ok(VerificationSendOutcome::NotConfigured);
    };

    let email = normalize_email(raw_email);
    if email.is_empty() {
        return Ok(VerificationSendOutcome::NotConfigured);
    }

    let id = Uuid::now_v7();
    let token = generate_token();
    let token_hash = hash_token(&token);
    let max_per_email_day =
        MAX_VERIFICATION_PER_EMAIL_PER_DAY.min(state.config.email_worker.max_per_recipient_per_day);
    let max_per_tenant_day = state.config.email_worker.max_per_tenant_per_day;

    let mut tx = state.pool.begin().await?;
    // Acquire tenant then email advisory locks in a fixed order to serialize concurrent checks.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('email_verify_tenant:' || $1, 0))")
        .bind(tenant_id.to_string())
        .execute(&mut *tx)
        .await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('email_verify_email:' || $1, 0))")
        .bind(&email)
        .execute(&mut *tx)
        .await?;

    let sent_recently: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1
             FROM email_verification_tokens
             WHERE tenant_id = $1
               AND lower(trim(email)) = $2
               AND created_at > NOW() - make_interval(secs => $3)
         )",
    )
    .bind(tenant_id)
    .bind(&email)
    .bind(RESEND_COOLDOWN_SECS)
    .fetch_one(&mut *tx)
    .await?;
    if sent_recently {
        return Ok(VerificationSendOutcome::RateLimited(
            "a verification email was just sent; please wait a minute before requesting another"
                .to_string(),
        ));
    }

    let recipient_daily: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)
         FROM email_verification_tokens
         WHERE lower(trim(email)) = $1
           AND created_at > NOW() - INTERVAL '24 hours'",
    )
    .bind(&email)
    .fetch_one(&mut *tx)
    .await?;
    if recipient_daily >= max_per_email_day {
        return Ok(VerificationSendOutcome::RateLimited(
            "too many verification emails were sent to this address today; try again later"
                .to_string(),
        ));
    }

    let tenant_daily: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)
         FROM email_verification_tokens
         WHERE tenant_id = $1
           AND created_at > NOW() - INTERVAL '24 hours'",
    )
    .bind(tenant_id)
    .fetch_one(&mut *tx)
    .await?;
    if tenant_daily >= max_per_tenant_day {
        return Ok(VerificationSendOutcome::RateLimited(
            "daily verification email limit for this tenant has been reached; try again later"
                .to_string(),
        ));
    }

    sqlx::query(
        "INSERT INTO email_verification_tokens (
             id, tenant_id, user_id, email, token_hash, expires_at
         )
         VALUES ($1, $2, $3, $4, $5, NOW() + make_interval(hours => $6))",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(user_id)
    .bind(&email)
    .bind(&token_hash)
    .bind(VERIFICATION_TOKEN_TTL_HOURS)
    .execute(&mut *tx)
    .await?;

    // Commit before contacting the SMTP relay so slow relays never hold a DB connection.
    tx.commit().await?;

    let domain = resolve_message_id_domain(Some(base_url), Some(smtp.from_email.as_str()));
    let message = OutboundEmailMessage {
        to: email,
        subject: VERIFICATION_EMAIL_SUBJECT.to_string(),
        body: verification_email_body(base_url, &token),
        message_id: Some(format!("<verify-email-{id}@{domain}>")),
        in_reply_to: None,
        references: Vec::new(),
    };

    if let Err(err) = state.email_sender.send_one(&smtp, &message).await {
        tracing::warn!(
            user_id = %user_id,
            tenant_id = %tenant_id,
            error = %err,
            permanent = err.permanent,
            "failed to send email verification message"
        );
        if err.permanent {
            let _ = sqlx::query("DELETE FROM email_verification_tokens WHERE id = $1")
                .bind(id)
                .execute(&state.pool)
                .await;
        } else {
            let _ = sqlx::query(
                "UPDATE email_verification_tokens
                 SET created_at = created_at - make_interval(secs => $2)
                 WHERE id = $1",
            )
            .bind(id)
            .bind(RESEND_COOLDOWN_SECS)
            .execute(&state.pool)
            .await;
        }
        return Ok(VerificationSendOutcome::DeliveryFailed);
    }

    Ok(VerificationSendOutcome::Sent)
}

/// Attempt to send a verification email after admin user creation or email change without failing
/// the calling admin operation if SMTP is disabled, rate-limited, or temporarily unavailable.
pub(crate) async fn send_verification_email_best_effort(
    state: &AppState,
    tenant_id: Uuid,
    user_id: Uuid,
    email: &str,
) {
    match send_verification_email(state, tenant_id, user_id, email).await {
        Ok(VerificationSendOutcome::Sent | VerificationSendOutcome::NotConfigured) => {}
        Ok(VerificationSendOutcome::RateLimited(reason)) => {
            tracing::warn!(
                user_id = %user_id,
                tenant_id = %tenant_id,
                reason = %reason,
                "skipped verification email due to rate limit"
            );
        }
        Ok(VerificationSendOutcome::DeliveryFailed) => {}
        Err(err) => {
            tracing::warn!(
                user_id = %user_id,
                tenant_id = %tenant_id,
                error = %err,
                "error while issuing verification email"
            );
        }
    }
}

/// Confirm a user's email address using a single-use verification token.
#[utoipa::path(
    post,
    path = "/api/v1/auth/verify-email",
    operation_id = "auth_verify_email",
    tag = "auth",
    request_body = VerifyEmailRequest,
    responses(
        (status = 200, description = "Email address verified", body = ApiResponse<VerifyEmailResponse>),
        (status = 400, description = "Token is missing, invalid, already used, expired, or no longer matches the account", body = ErrorResponse),
    )
)]
pub async fn verify_email(
    State(state): State<AppState>,
    Json(req): Json<VerifyEmailRequest>,
) -> Result<ApiOk<VerifyEmailResponse>, ApiError> {
    let raw_token = req.token.trim();
    if raw_token.is_empty() {
        return Err(invalid_token_error());
    }
    let token_hash = hash_token(raw_token);

    let mut tx = state.pool.begin().await?;
    let token_row: VerificationTokenRow = sqlx::query_as(
        "SELECT id, tenant_id, user_id, email, expires_at, consumed_at
         FROM email_verification_tokens
         WHERE token_hash = $1
         FOR UPDATE",
    )
    .bind(&token_hash)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(invalid_token_error)?;

    if token_row.consumed_at.is_some() || token_row.expires_at <= Utc::now() {
        return Err(invalid_token_error());
    }

    let user: VerifyUserRow = sqlx::query_as(
        "SELECT u.email, u.is_active AND tn.is_active AS active
         FROM users u
         JOIN tenants tn ON tn.id = u.tenant_id
         WHERE u.id = $1
           AND u.tenant_id = $2
         FOR UPDATE OF u",
    )
    .bind(token_row.user_id)
    .bind(token_row.tenant_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(invalid_token_error)?;

    if !user.active || normalize_email(&user.email) != normalize_email(&token_row.email) {
        return Err(invalid_token_error());
    }

    let verified_at: DateTime<Utc> = sqlx::query_scalar(
        "UPDATE users
         SET email_verified_at = NOW(),
             updated_at = NOW()
         WHERE id = $1
         RETURNING email_verified_at",
    )
    .bind(token_row.user_id)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        "UPDATE email_verification_tokens
         SET consumed_at = NOW()
         WHERE id = $1",
    )
    .bind(token_row.id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(ApiOk(VerifyEmailResponse {
        email_verified: true,
        email_verified_at: verified_at,
    }))
}

/// Request a fresh email verification link for the authenticated user's own unverified address.
#[utoipa::path(
    post,
    path = "/api/v1/auth/me/resend-verification",
    operation_id = "auth_resend_verification",
    tag = "auth",
    security(("bearer_auth" = [])),
    responses(
        (status = 204, description = "Verification email sent"),
        (status = 400, description = "Outbound email verification is not configured", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Account or tenant is inactive", body = ErrorResponse),
        (status = 409, description = "Email address is already verified", body = ErrorResponse),
        (status = 429, description = "Verification email cooldown or daily limit reached", body = ErrorResponse),
        (status = 502, description = "SMTP relay failed to send the verification email", body = ErrorResponse),
    )
)]
pub async fn resend_verification(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<impl IntoResponse, ApiError> {
    let user: ResendUserRow = sqlx::query_as(
        "SELECT u.id,
                u.tenant_id,
                u.email,
                u.is_active AND COALESCE(tn.is_active, TRUE) AS active,
                u.email_verified_at
         FROM users u
         LEFT JOIN tenants tn ON tn.id = u.tenant_id
         WHERE u.id = $1",
    )
    .bind(auth.user_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::Unauthorized)?;

    if !user.active {
        return Err(ApiError::Forbidden);
    }
    if user.email_verified_at.is_some() {
        return Err(ApiError::BusinessConflict(
            "email address is already verified".to_string(),
        ));
    }
    let Some(tenant_id) = user.tenant_id else {
        return Err(ApiError::Validation(
            "account does not belong to a tenant".to_string(),
        ));
    };

    match send_verification_email(&state, tenant_id, user.id, &user.email).await? {
        VerificationSendOutcome::Sent => Ok(StatusCode::NO_CONTENT),
        VerificationSendOutcome::NotConfigured => Err(ApiError::Validation(
            "outbound email verification is not configured on this server".to_string(),
        )),
        VerificationSendOutcome::RateLimited(msg) => Err(ApiError::TooManyRequests(msg)),
        VerificationSendOutcome::DeliveryFailed => Err(ApiError::BadGateway(
            "the verification email could not be sent".to_string(),
        )),
    }
}
