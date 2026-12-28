//! Self-service sign-up: a visitor creates a tenant of their own and becomes its admin.
//!
//! `POST /api/v1/auth/signup` stores the form and mails a confirmation link; nothing else is
//! created. `POST /api/v1/auth/signup/complete` turns the stored form into a tenant and its admin,
//! and signs the admin in. The password is chosen only there: the form may have been sent by
//! someone who does not own the address, and must not decide how its owner signs in. The link carries its token in the fragment, which browsers never send
//! to a server, so it stays out of access logs and `Referer` headers.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use rand::Rng;
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::routes::{
    extract_cookie, generate_token, hash_token, open_session, revoke_token, tenant_of_host,
    AuthTokenResponse, REFRESH_COOKIE_NAME,
};
use crate::auth::{password, validate_and_normalize_email};
use crate::error::{ApiError, ErrorResponse};
use crate::groups::validate_name;
use crate::notifications::resolve_message_id_domain;
use crate::notifications::smtp::{
    resolve_smtp_config, OutboundEmailMessage, ResolvedSmtpConfig, SmtpResolveState,
};
use crate::response::ApiResponse;
use crate::tenants::{create_tenant_tx, tenant_limit_error, tenant_limit_reached, NewTenant};
use crate::users::routes::validate_and_trim_display_name;
use crate::AppState;

/// How long a confirmation link stays usable.
const LINK_TTL_HOURS: i32 = 24;
/// Least time between two confirmation emails to one address.
const RESEND_INTERVAL_SECS: i32 = 60;
/// Most unexpired links per address, so the form cannot flood an inbox. As links last
/// [`LINK_TTL_HOURS`], this also bounds the unused emails sent in that time.
const MAX_PENDING_PER_EMAIL: i64 = 10;
/// Longest part of a tenant slug taken from the organization name.
const MAX_SLUG_BASE_CHARS: usize = 50;
const SUBJECT: &str = "Confirm your kinet sign-up";

/// Build the router containing the public sign-up endpoints.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/signup", post(request_signup))
        .route("/api/v1/auth/signup/complete", post(complete_signup))
}

/// Request payload for `POST /api/v1/auth/signup`.
#[derive(Deserialize, ToSchema)]
pub struct SignupRequest {
    /// Display name of the new tenant; its sign-in name is derived from this.
    pub organization_name: String,
    /// Name of the person signing up, who becomes the tenant's admin.
    pub display_name: String,
    pub email: String,
}

/// Request payload for `POST /api/v1/auth/signup/complete`.
#[derive(Deserialize, ToSchema)]
pub struct CompleteSignupRequest {
    /// Token from the confirmation link.
    pub token: String,
    /// Password of the new tenant's admin.
    pub password: String,
}

/// Whether this address takes sign-ups at all: they are enabled, and it is not a tenant's own.
fn is_offered_at(state: &AppState, headers: &HeaderMap) -> bool {
    state.config.signup_enabled && tenant_of_host(state, headers).is_none()
}

/// Return the relay and origin for confirmation emails, or `None` while either is not set up.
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

/// Whether the sign-in page at this address may offer sign-up: it is set up, and the tenant limit
/// leaves room.
pub(crate) async fn is_available(state: &AppState, headers: &HeaderMap) -> Result<bool, ApiError> {
    Ok(is_offered_at(state, headers)
        && mail_setup(state).await?.is_some()
        && !tenant_limit_reached(&state.pool, state.config.max_tenants).await?)
}

/// Derive a tenant slug from an organization name, e.g. `Acme, Inc.` to `acme-inc-3fa9c1`.
///
/// The random suffix keeps names apart without telling the visitor which are taken.
fn slug_for(organization_name: &str) -> String {
    let mut base = String::new();
    for c in organization_name.to_lowercase().chars() {
        if base.len() == MAX_SLUG_BASE_CHARS {
            break;
        }
        if c.is_ascii_alphanumeric() {
            base.push(c);
        } else if !base.is_empty() && !base.ends_with('-') {
            base.push('-');
        }
    }
    let base = match base.trim_end_matches('-') {
        "" => "tenant",
        base => base,
    };
    format!("{base}-{:06x}", rand::thread_rng().gen_range(0..0x100_0000))
}

/// Pick a slug for `organization_name` that no tenant or pending sign-up has.
async fn unused_slug(
    conn: &mut sqlx::PgConnection,
    organization_name: &str,
) -> Result<String, sqlx::Error> {
    loop {
        let slug = slug_for(organization_name);
        let taken: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM tenants WHERE slug = $1)
                 OR EXISTS (SELECT 1 FROM pending_signups WHERE tenant_slug = $1)",
        )
        .bind(&slug)
        .fetch_one(&mut *conn)
        .await?;
        if !taken {
            return Ok(slug);
        }
    }
}

// The email repeats nothing the visitor typed except the slug, so the form cannot be used to send
// text of someone's choosing to a stranger.
fn email_body(base_url: &str, token: &str, slug: &str) -> String {
    format!(
        "Someone, hopefully you, asked to create a kinet account with this address.\n\n\
         To finish signing up, open this link within {LINK_TTL_HOURS} hours and choose \
         a password:\n\n\
         {base_url}/signup/verify#{token}\n\n\
         Your tenant name will be:\n\n\
         {slug}\n\n\
         Keep this email: you need the tenant name each time you sign in.\n\n\
         If you did not ask for this, ignore this email. Nothing is created until the link is \
         used.\n"
    )
}

/// Store a sign-up form and mail its confirmation link. Nothing else is created yet.
#[utoipa::path(
    post,
    path = "/api/v1/auth/signup",
    operation_id = "auth_signup",
    tag = "auth",
    request_body = SignupRequest,
    responses(
        (status = 204, description = "Confirmation email sent"),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 403, description = "Sign-up is not available at this address", body = ErrorResponse),
        (status = 409, description = "The tenant limit is reached", body = ErrorResponse),
        (status = 429, description = "A confirmation was just sent to this address, or too many were", body = ErrorResponse),
        (status = 502, description = "The confirmation email could not be sent", body = ErrorResponse),
    )
)]
pub async fn request_signup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SignupRequest>,
) -> Result<impl IntoResponse, ApiError> {
    if !is_offered_at(&state, &headers) {
        return Err(ApiError::Forbidden);
    }
    let Some((smtp, base_url)) = mail_setup(&state).await? else {
        return Err(ApiError::Forbidden);
    };
    let organization_name = validate_name(&req.organization_name)?;
    let display_name = validate_and_trim_display_name(&req.display_name)?;
    let email = validate_and_normalize_email(&req.email)?;
    if tenant_limit_reached(&state.pool, state.config.max_tenants).await? {
        return Err(tenant_limit_error());
    }

    let id = Uuid::now_v7();
    let token = generate_token();
    let mut tx = state.pool.begin().await?;
    // Requests for one address take turns, so parallel ones cannot all pass the check below.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('signup:' || $1, 0))")
        .bind(&email)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM pending_signups WHERE expires_at <= NOW()")
        .execute(&mut *tx)
        .await?;
    let (pending, sent_recently): (i64, bool) = sqlx::query_as(
        "SELECT COUNT(*),
                COALESCE(BOOL_OR(created_at > NOW() - make_interval(secs => $2)), FALSE)
         FROM pending_signups
         WHERE email = $1",
    )
    .bind(&email)
    .bind(RESEND_INTERVAL_SECS)
    .fetch_one(&mut *tx)
    .await?;
    if sent_recently {
        return Err(ApiError::TooManyRequests(
            "a confirmation email was just sent to this address; try again in a minute".to_string(),
        ));
    }
    if pending >= MAX_PENDING_PER_EMAIL {
        return Err(ApiError::TooManyRequests(
            "too many confirmation emails were requested for this address; use the link in one of \
             them, or try again tomorrow"
                .to_string(),
        ));
    }
    let slug = unused_slug(&mut tx, &organization_name).await?;
    sqlx::query(
        "INSERT INTO pending_signups (
             id, tenant_slug, organization_name, display_name, email, token_hash, expires_at
         )
         VALUES ($1, $2, $3, $4, $5, $6, NOW() + make_interval(hours => $7))",
    )
    .bind(id)
    .bind(&slug)
    .bind(&organization_name)
    .bind(&display_name)
    .bind(&email)
    .bind(hash_token(&token))
    .bind(LINK_TTL_HOURS)
    .execute(&mut *tx)
    .await?;
    // Committed before sending, so a slow relay does not hold a database connection.
    tx.commit().await?;

    let domain = resolve_message_id_domain(Some(base_url), Some(smtp.from_email.as_str()));
    let message = OutboundEmailMessage {
        to: email,
        subject: SUBJECT.to_string(),
        body: email_body(base_url, &token, &slug),
        message_id: Some(format!("<signup-{id}@{domain}>")),
        in_reply_to: None,
        references: Vec::new(),
    };
    if let Err(err) = state.email_sender.send_one(&smtp, &message).await {
        tracing::warn!(error = %err, "failed to send sign-up confirmation email");
        // Let the visitor retry at once. Unless the relay refused the message for good, it may
        // still arrive (a timeout can follow its acceptance), so its link keeps working.
        if err.permanent {
            sqlx::query("DELETE FROM pending_signups WHERE id = $1")
                .bind(id)
                .execute(&state.pool)
                .await?;
        } else {
            sqlx::query(
                "UPDATE pending_signups SET created_at = created_at - make_interval(secs => $2)
                 WHERE id = $1",
            )
            .bind(id)
            .bind(RESEND_INTERVAL_SECS)
            .execute(&state.pool)
            .await?;
        }
        return Err(ApiError::BadGateway(
            "the confirmation email could not be sent".to_string(),
        ));
    }
    Ok(StatusCode::NO_CONTENT)
}

fn invalid_link() -> ApiError {
    ApiError::Validation("this sign-up link is invalid, already used, or expired".to_string())
}

/// Create the tenant and admin a confirmation link stands for, and sign the admin in.
///
/// Ends the session the request's refresh cookie stands for, as the new one replaces it.
#[utoipa::path(
    post,
    path = "/api/v1/auth/signup/complete",
    operation_id = "auth_complete_signup",
    tag = "auth",
    request_body = CompleteSignupRequest,
    responses(
        (status = 200, description = "Session of the new tenant's admin", body = ApiResponse<AuthTokenResponse>),
        (status = 400, description = "The link is unknown, used, or expired, or the password is not acceptable", body = ErrorResponse),
        (status = 403, description = "Sign-up is not available at this address", body = ErrorResponse),
        (status = 409, description = "The tenant limit is reached; the link stays valid", body = ErrorResponse),
        (status = 503, description = "Password hashing capacity temporarily exhausted; see Retry-After header", body = ErrorResponse),
    )
)]
pub async fn complete_signup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CompleteSignupRequest>,
) -> Result<impl IntoResponse, ApiError> {
    if !is_offered_at(&state, &headers) {
        return Err(ApiError::Forbidden);
    }
    let token_hash = hash_token(req.token.trim());
    // Checked first, so only a link's holder can make the server hash a password.
    let usable: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM pending_signups WHERE token_hash = $1 AND expires_at > NOW()
         )",
    )
    .bind(&token_hash)
    .fetch_one(&state.pool)
    .await?;
    if !usable {
        return Err(invalid_link());
    }
    let password_hash =
        password::hash_password_async_with_limiter(req.password, &state.password_limiter).await?;

    let mut tx = state.pool.begin().await?;
    // A parallel request with the same token waits here, then finds the row gone. An error below
    // rolls the deletion back, so the link keeps working.
    let new: NewTenant = sqlx::query_as(
        "DELETE FROM pending_signups
         WHERE token_hash = $1 AND expires_at > NOW()
         RETURNING tenant_slug AS slug, organization_name AS display_name,
                   email AS admin_email, display_name AS admin_display_name,
                   $2::text AS admin_password_hash",
    )
    .bind(&token_hash)
    .bind(&password_hash)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(invalid_link)?;
    let created = create_tenant_tx(&mut tx, state.config.max_tenants, new).await?;
    if let Some(old_session) = extract_cookie(&headers, REFRESH_COOKIE_NAME) {
        revoke_token(&mut tx, &old_session).await?;
    }
    open_session(&state, tx, created.admin_id, None).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tenants::validate_tenant_slug;

    #[test]
    fn slugs_are_valid_and_keep_the_readable_part_of_the_name() {
        for (name, base) in [
            ("Acme", "acme"),
            ("  Acme, Inc. ", "acme-inc"),
            ("株式会社サンプル", "tenant"),
            ("サンプル Labs", "labs"),
            ("--", "tenant"),
            ("www", "www"),
            (&"a".repeat(200), &"a".repeat(50)),
            (&format!("{} b", "a".repeat(49)), &"a".repeat(49)),
        ] {
            let slug = slug_for(name);
            assert_eq!(slug.rsplit_once('-').unwrap().0, base, "{name}");
            assert_eq!(validate_tenant_slug(&slug).unwrap(), slug);
        }
        assert_ne!(slug_for("Acme"), slug_for("Acme"));
    }
}
