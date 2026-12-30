//! Self-service sign-up: a visitor creates a tenant of their own and becomes its admin.
//!
//! `POST /api/v1/auth/signup` stores the form and mails a confirmation link; nothing else is
//! created. `POST /api/v1/auth/signup/complete` turns the stored form into a tenant and its admin,
//! and signs the admin in. The password is chosen only there: the form may have been sent by
//! someone who does not own the address, and must not decide how its owner signs in. The link
//! carries its token in the fragment, which browsers never send to a server, so it stays out of
//! access logs and `Referer` headers.

use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};

use axum::extract::{ConnectInfo, FromRequestParts, State};
use axum::http::request::Parts;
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
use crate::captcha::{
    resolve_captcha_config, CaptchaResolveState, CaptchaVerifyError, MAX_CAPTCHA_TOKEN_BYTES,
};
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
/// Rolling window used to cap completed sign-ups per canonical email address.
const COMPLETED_WINDOW_HOURS: i32 = 24;
/// Least time between two confirmation emails to one canonical address.
const RESEND_INTERVAL_SECS: i32 = 60;
/// Most active unexpired links kept per canonical address; newer requests supersede the oldest.
const MAX_PENDING_PER_EMAIL: i64 = 10;
/// Maximum expired or aged-out rows purged per sign-up request to keep cleanup work bounded.
const CLEANUP_BATCH_LIMIT: i64 = 100;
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
    /// Optional CAPTCHA verification token required when a CAPTCHA provider is active.
    #[serde(default)]
    pub captcha_token: Option<String>,
}

/// Request payload for `POST /api/v1/auth/signup/complete`.
#[derive(Deserialize, ToSchema)]
pub struct CompleteSignupRequest {
    /// Token from the confirmation link.
    pub token: String,
    /// Password of the new tenant's admin.
    pub password: String,
}

/// Normalize a sign-up email address for rate-limiting and abuse checks by trimming, lowercasing,
/// and stripping any `+tag` plus-alias from the local part.
///
/// The returned value is used strictly as a throttling key; accounts and confirmation emails
/// continue to use the validated submitted address.
pub fn canonical_signup_email(email: &str) -> String {
    let normalized = email.trim().to_lowercase();
    let Some((local, domain)) = normalized.split_once('@') else {
        return normalized;
    };
    let canonical_local = match local.split_once('+') {
        Some((base, _)) if !base.is_empty() => base,
        _ => local,
    };
    format!("{canonical_local}@{domain}")
}

/// Optional normalized client IP extracted from `ConnectInfo` and trusted proxy headers.
///
/// Never fails when `ConnectInfo` is absent (such as in `tower::ServiceExt::oneshot` tests).
pub struct RequestClientIp(Option<String>);

impl<S> FromRequestParts<S> for RequestClientIp
where
    S: Send + Sync,
{
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let peer_ip = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ci| ci.0.ip());
        Ok(Self(
            resolve_client_ip(&parts.headers, peer_ip).map(|ip| ip.to_string()),
        ))
    }
}

fn canonicalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        IpAddr::V4(_) => ip,
    }
}

fn is_trusted_proxy_ip(ip: IpAddr) -> bool {
    match canonicalize_ip(ip) {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

fn header_client_ip(headers: &HeaderMap) -> Option<IpAddr> {
    if let Some(real_ip) = headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<IpAddr>().ok())
    {
        return Some(canonicalize_ip(real_ip));
    }
    if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        // Use the rightmost valid entry appended by the trusted proxy so callers cannot spoof
        // an arbitrary leftmost address to bypass per-IP throttling.
        for part in xff.rsplit(',') {
            if let Ok(ip) = part.trim().parse::<IpAddr>() {
                return Some(canonicalize_ip(ip));
            }
        }
    }
    None
}

fn resolve_client_ip(headers: &HeaderMap, peer_ip: Option<IpAddr>) -> Option<IpAddr> {
    match peer_ip.map(canonicalize_ip) {
        Some(peer) if is_trusted_proxy_ip(peer) => header_client_ip(headers).or(Some(peer)),
        Some(peer) => Some(peer),
        None => header_client_ip(headers),
    }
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

// The confirmation email repeats nothing the visitor typed (including the derived tenant slug),
// so the unauthenticated form cannot be used to send attacker-chosen text to a stranger.
fn email_body(base_url: &str, token: &str) -> String {
    format!(
        "Someone, hopefully you, asked to create a kinet account with this address.\n\n\
         To finish signing up, open this link within {LINK_TTL_HOURS} hours and choose \
         a password:\n\n\
         {base_url}/signup/verify#{token}\n\n\
         After you finish signing up, kinet will show your tenant name, which you need each time \
         you sign in.\n\n\
         If you did not ask for this, ignore this email. Nothing is created until the link is \
         used.\n"
    )
}

/// Store a sign-up form and mail its confirmation link. Nothing else is created yet.
///
/// Enforces global and per-IP hourly limits, canonicalized per-address resend cooldown and daily
/// completion limits (returning `204 No Content` when per-address throttling suppresses delivery
/// to prevent address enumeration), and replaces the oldest active pending link once an address
/// reaches its active pending cap.
#[utoipa::path(
    post,
    path = "/api/v1/auth/signup",
    operation_id = "auth_signup",
    tag = "auth",
    request_body = SignupRequest,
    responses(
        (status = 204, description = "Sign-up request accepted (confirmation email sent unless suppressed by per-address throttling)"),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 403, description = "Sign-up is not available at this address", body = ErrorResponse),
        (status = 409, description = "The tenant limit is reached", body = ErrorResponse),
        (status = 422, description = "CAPTCHA token missing, invalid, or failed verification", body = ErrorResponse),
        (status = 429, description = "Global or per-IP hourly sign-up rate limit reached", body = ErrorResponse),
        (status = 502, description = "The confirmation email could not be sent or the CAPTCHA provider returned an error", body = ErrorResponse),
        (status = 503, description = "CAPTCHA verification is temporarily unavailable", body = ErrorResponse),
    )
)]
pub async fn request_signup(
    State(state): State<AppState>,
    headers: HeaderMap,
    RequestClientIp(client_ip): RequestClientIp,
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
    let canonical_email = canonical_signup_email(&email);
    if tenant_limit_reached(&state.pool, state.config.max_tenants).await? {
        return Err(tenant_limit_error());
    }

    // Verify CAPTCHA fail-closed before acquiring throttling locks, writing pending_signups, or
    // sending any confirmation email.
    match resolve_captcha_config(&state.pool, &state.cipher).await? {
        CaptchaResolveState::Disabled => {}
        CaptchaResolveState::Misconfigured | CaptchaResolveState::Undecryptable => {
            return Err(ApiError::ServiceUnavailable(
                "CAPTCHA verification is temporarily unavailable; please try again later"
                    .to_string(),
            ));
        }
        CaptchaResolveState::Ready(captcha_cfg) => {
            let token = req
                .captcha_token
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or_else(|| {
                    ApiError::UnprocessableEntity("CAPTCHA verification is required".to_string())
                })?;
            if token.len() > MAX_CAPTCHA_TOKEN_BYTES {
                return Err(ApiError::UnprocessableEntity(
                    "CAPTCHA token is invalid".to_string(),
                ));
            }
            if let Err(err) = state
                .captcha_verifier
                .verify(&captcha_cfg, token, client_ip.as_deref())
                .await
            {
                return Err(match err {
                    CaptchaVerifyError::Rejected => ApiError::UnprocessableEntity(
                        "CAPTCHA verification failed; please try again".to_string(),
                    ),
                    CaptchaVerifyError::UpstreamError => ApiError::BadGateway(
                        "CAPTCHA verification service returned an error; please try again"
                            .to_string(),
                    ),
                    CaptchaVerifyError::Timeout => ApiError::ServiceUnavailable(
                        "CAPTCHA verification timed out; please try again".to_string(),
                    ),
                });
            }
        }
    }

    let id = Uuid::now_v7();
    let token = generate_token();
    let mut tx = state.pool.begin().await?;
    // Acquire locks in a fixed order (`signup:global` -> `signup:<canonical_email>`) so concurrent
    // requests cannot race past global, per-IP, or per-address caps, and cannot deadlock with
    // `complete_signup` (which acquires only `signup:<canonical_email>` and `tenants:create`).
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('signup:global', 0))")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('signup:' || $1, 0))")
        .bind(&canonical_email)
        .execute(&mut *tx)
        .await?;

    // Bounded, index-backed purge of expired uncompleted rows (older than 1 hour so recently
    // superseded links keep counting toward hourly caps) and aged-out completed rows.
    sqlx::query(
        "DELETE FROM pending_signups
         WHERE id IN (
             SELECT id FROM pending_signups
             WHERE completed_at IS NULL
               AND expires_at <= NOW()
               AND created_at <= NOW() - INTERVAL '1 hour'
             ORDER BY expires_at ASC
             LIMIT $1
         )",
    )
    .bind(CLEANUP_BATCH_LIMIT)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM pending_signups
         WHERE id IN (
             SELECT id FROM pending_signups
             WHERE completed_at IS NOT NULL
               AND completed_at <= NOW() - make_interval(hours => $1)
             ORDER BY completed_at ASC
             LIMIT $2
         )",
    )
    .bind(COMPLETED_WINDOW_HOURS)
    .bind(CLEANUP_BATCH_LIMIT)
    .execute(&mut *tx)
    .await?;

    let global_last_hour: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pending_signups WHERE created_at > NOW() - INTERVAL '1 hour'",
    )
    .fetch_one(&mut *tx)
    .await?;
    if global_last_hour >= state.config.signup_max_emails_per_hour {
        return Err(ApiError::TooManyRequests(
            "too many sign-up requests right now; try again later".to_string(),
        ));
    }

    if let Some(ref ip) = client_ip {
        let ip_last_hour: i64 = sqlx::query_scalar(
            "SELECT COUNT(*)
             FROM pending_signups
             WHERE client_ip = $1 AND created_at > NOW() - INTERVAL '1 hour'",
        )
        .bind(ip)
        .fetch_one(&mut *tx)
        .await?;
        if ip_last_hour >= state.config.signup_max_per_ip_per_hour {
            return Err(ApiError::TooManyRequests(
                "too many sign-up requests from your network; try again later".to_string(),
            ));
        }
    }

    let (sent_recently, completed_today, active_pending): (bool, i64, i64) = sqlx::query_as(
        "SELECT COALESCE(BOOL_OR(created_at > NOW() - make_interval(secs => $2)), FALSE),
                COUNT(*) FILTER (
                    WHERE completed_at IS NOT NULL
                      AND completed_at > NOW() - make_interval(hours => $3)
                ),
                COUNT(*) FILTER (
                    WHERE completed_at IS NULL
                      AND expires_at > NOW()
                )
         FROM pending_signups
         WHERE canonical_email = $1",
    )
    .bind(&canonical_email)
    .bind(RESEND_INTERVAL_SECS)
    .bind(COMPLETED_WINDOW_HOURS)
    .fetch_one(&mut *tx)
    .await?;

    // Return a uniform 204 when per-address cooldown or daily completion limits suppress sending,
    // so callers cannot enumerate whether an email address has pending or completed sign-ups.
    if sent_recently {
        tracing::debug!("suppressing sign-up confirmation email during per-address cooldown");
        return Ok(StatusCode::NO_CONTENT);
    }
    if completed_today >= state.config.signup_max_completed_per_email_per_day {
        tracing::debug!(
            "suppressing sign-up confirmation email after per-address daily completion cap"
        );
        return Ok(StatusCode::NO_CONTENT);
    }

    // Replace the oldest active pending row(s) instead of rejecting, so third parties cannot lock
    // an address out of signing up for 24 hours by filling its pending slots. Rows created within
    // the last hour are expired in place rather than deleted so hourly caps stay accurate.
    if active_pending >= MAX_PENDING_PER_EMAIL {
        let excess = active_pending - MAX_PENDING_PER_EMAIL + 1;
        sqlx::query(
            "WITH oldest AS (
                 SELECT id, created_at
                 FROM pending_signups
                 WHERE canonical_email = $1
                   AND completed_at IS NULL
                   AND expires_at > NOW()
                 ORDER BY created_at ASC, id ASC
                 LIMIT $2
             ),
             deleted AS (
                 DELETE FROM pending_signups
                 WHERE id IN (
                     SELECT id FROM oldest WHERE created_at <= NOW() - INTERVAL '1 hour'
                 )
             )
             UPDATE pending_signups
             SET expires_at = NOW()
             WHERE id IN (
                 SELECT id FROM oldest WHERE created_at > NOW() - INTERVAL '1 hour'
             )",
        )
        .bind(&canonical_email)
        .bind(excess)
        .execute(&mut *tx)
        .await?;
    }

    let slug = unused_slug(&mut tx, &organization_name).await?;
    sqlx::query(
        "INSERT INTO pending_signups (
             id, tenant_slug, organization_name, display_name, email, canonical_email, client_ip,
             token_hash, expires_at
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, NOW() + make_interval(hours => $9))",
    )
    .bind(id)
    .bind(&slug)
    .bind(&organization_name)
    .bind(&display_name)
    .bind(&email)
    .bind(&canonical_email)
    .bind(client_ip.as_deref())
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
        body: email_body(base_url, &token),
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
/// Marks the pending sign-up row as completed rather than deleting it so resend cooldowns and
/// per-address daily completion caps remain enforced. Ends the session the request's refresh
/// cookie stands for, as the new one replaces it.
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
        (status = 429, description = "Daily completed sign-up limit reached for this email address", body = ErrorResponse),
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
    let canonical_email: Option<String> = sqlx::query_scalar(
        "SELECT canonical_email
         FROM pending_signups
         WHERE token_hash = $1 AND completed_at IS NULL AND expires_at > NOW()",
    )
    .bind(&token_hash)
    .fetch_optional(&state.pool)
    .await?;
    let Some(canonical_email) = canonical_email else {
        return Err(invalid_link());
    };
    let password_hash =
        password::hash_password_async_with_limiter(req.password, &state.password_limiter).await?;

    let mut tx = state.pool.begin().await?;
    // Serialize completions for the same canonical address so parallel redemptions of distinct
    // links cannot exceed the daily completion cap together.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('signup:' || $1, 0))")
        .bind(&canonical_email)
        .execute(&mut *tx)
        .await?;
    // A parallel request with the same token waits on the lock above, then finds completed_at set.
    // Any error below rolls the update back, so the link stays usable.
    let new: NewTenant = sqlx::query_as(
        "UPDATE pending_signups
         SET completed_at = NOW()
         WHERE token_hash = $1 AND completed_at IS NULL AND expires_at > NOW()
         RETURNING tenant_slug AS slug, organization_name AS display_name,
                   email AS admin_email, display_name AS admin_display_name,
                   $2::text AS admin_password_hash",
    )
    .bind(&token_hash)
    .bind(&password_hash)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(invalid_link)?;

    let completed_today: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)
         FROM pending_signups
         WHERE canonical_email = $1
           AND completed_at IS NOT NULL
           AND completed_at > NOW() - make_interval(hours => $2)",
    )
    .bind(&canonical_email)
    .bind(COMPLETED_WINDOW_HOURS)
    .fetch_one(&mut *tx)
    .await?;
    if completed_today > state.config.signup_max_completed_per_email_per_day {
        return Err(ApiError::TooManyRequests(
            "too many workspaces were created with this email address today; try again tomorrow"
                .to_string(),
        ));
    }

    let created = create_tenant_tx(&mut tx, state.config.max_tenants, new).await?;
    if let Some(old_session) = extract_cookie(&headers, REFRESH_COOKIE_NAME) {
        revoke_token(&mut tx, &old_session).await?;
    }
    open_session(&state, tx, created.admin_id, None, None).await
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use axum::http::HeaderValue;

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

    #[test]
    fn canonical_signup_email_strips_plus_aliases_and_normalizes_case() {
        for (input, expected) in [
            ("victim+123@example.com", "victim@example.com"),
            ("  Victim+Tag+More@EXAMPLE.COM  ", "victim@example.com"),
            ("victim+@example.com", "victim@example.com"),
            ("victim@example.com", "victim@example.com"),
            ("+leading@example.com", "+leading@example.com"),
        ] {
            assert_eq!(canonical_signup_email(input), expected, "{input}");
        }
    }

    #[test]
    fn resolve_client_ip_trusts_forwarded_headers_only_from_proxies() {
        let mut headers = HeaderMap::new();
        headers.insert("x-real-ip", HeaderValue::from_static("198.51.100.7"));
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("203.0.113.1, 198.51.100.8"),
        );

        // Direct public peer must ignore spoofed proxy headers.
        let public_peer = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 42));
        assert_eq!(
            resolve_client_ip(&headers, Some(public_peer)),
            Some(public_peer)
        );

        // Private proxy peer uses X-Real-IP first.
        let docker_proxy = IpAddr::V4(Ipv4Addr::new(172, 18, 0, 2));
        assert_eq!(
            resolve_client_ip(&headers, Some(docker_proxy)),
            Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7)))
        );

        // Without X-Real-IP, uses rightmost valid X-Forwarded-For entry.
        headers.remove("x-real-ip");
        assert_eq!(
            resolve_client_ip(&headers, Some(docker_proxy)),
            Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 8)))
        );

        // IPv4-mapped IPv6 proxy address is treated as private and normalized.
        let mapped_loopback = IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0x7f00, 1));
        assert_eq!(
            resolve_client_ip(&HeaderMap::new(), Some(mapped_loopback)),
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST))
        );

        // Without ConnectInfo (tests), falls back to headers or None.
        assert_eq!(
            resolve_client_ip(&headers, None),
            Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 8)))
        );
        assert_eq!(resolve_client_ip(&HeaderMap::new(), None), None);
    }

    #[test]
    fn confirmation_email_body_contains_no_visitor_chosen_text() {
        let body = email_body("https://kinet.example.com", "tok123");
        assert!(body.contains("https://kinet.example.com/signup/verify#tok123"));
        assert!(!body.contains("Your tenant name will be"));
    }
}
