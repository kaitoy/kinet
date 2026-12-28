//! PostgreSQL-backed failed login attempt tracking, progressive lockout, and client IP extraction.

use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};

use crate::config::LoginRateLimitConfig;
use crate::error::ApiError;
use crate::AppState;

const SCOPE_ACCOUNT: &str = "account";
const SCOPE_IP: &str = "ip";
const CLEANUP_INTERVAL: u64 = 64;

static FAILURE_CLEANUP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Best-effort client IP address extracted from peer `ConnectInfo` and, when configured via
/// `TRUSTED_PROXY_HOPS`, reverse-proxy forwarding headers (`X-Forwarded-For` / `X-Real-IP`).
///
/// Extraction never fails so unit and integration tests using `tower::ServiceExt::oneshot` without
/// `ConnectInfo` continue to work seamlessly (`ClientIp(None)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientIp(pub Option<IpAddr>);

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let peer_ip = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| addr.ip());
        let ip = extract_client_ip(
            &parts.headers,
            peer_ip,
            state.config.login_rate_limit.trusted_proxy_hops,
        );
        Ok(Self(ip))
    }
}

/// Normalize IPv4-mapped IPv6 addresses (e.g. `::ffff:203.0.113.5`) into their IPv4 form so the
/// same client does not split counters across dual-stack sockets.
pub fn canonicalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(v6)),
        IpAddr::V4(v4) => IpAddr::V4(v4),
    }
}

/// Extract the effective client IP address from headers and peer socket address.
///
/// - When `trusted_proxy_hops == 0`, forwarding headers are ignored and only `peer_ip` is used.
/// - When `trusted_proxy_hops > 0`, valid IP entries across `X-Forwarded-For` headers are walked
///   right-to-left by `trusted_proxy_hops` hops (preventing spoofing via client-prepended values),
///   falling back to `X-Real-IP` and then `peer_ip`.
pub fn extract_client_ip(
    headers: &HeaderMap,
    peer_ip: Option<IpAddr>,
    trusted_proxy_hops: usize,
) -> Option<IpAddr> {
    if trusted_proxy_hops > 0 {
        let mut xff_ips = Vec::new();
        for raw in headers.get_all("x-forwarded-for") {
            let Ok(value) = raw.to_str() else {
                continue;
            };
            for part in value.split(',') {
                if let Ok(ip) = part.trim().parse::<IpAddr>() {
                    xff_ips.push(canonicalize_ip(ip));
                }
            }
        }
        if !xff_ips.is_empty() {
            let idx = xff_ips.len().saturating_sub(trusted_proxy_hops);
            return Some(xff_ips[idx]);
        }

        if let Some(real_ip) = headers
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<IpAddr>().ok())
        {
            return Some(canonicalize_ip(real_ip));
        }
    }

    peer_ip.map(canonicalize_ip)
}

/// Compute a fixed-length, unambiguous scope key for an account `(tenant, normalized_email)`.
///
/// Length-prefixing prevents delimiter collisions across arbitrary untrusted inputs, and SHA-256
/// hashing bounds primary key size while avoiding storing raw mistyped addresses in the table.
pub fn account_scope_key(tenant: &str, normalized_email: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(tenant.len().to_string().as_bytes());
    hasher.update(b":");
    hasher.update(tenant.as_bytes());
    hasher.update(b":");
    hasher.update(normalized_email.as_bytes());
    hex::encode(hasher.finalize())
}

/// Format a canonical client IP string for the `'ip'` scope key.
pub fn ip_scope_key(ip: IpAddr) -> String {
    canonicalize_ip(ip).to_string()
}

#[derive(Debug, sqlx::FromRow)]
struct ActiveLockRow {
    scope: String,
    remaining_secs: f64,
}

#[derive(Debug, sqlx::FromRow)]
struct RecordedFailureRow {
    failed_count: i32,
    locked_until: Option<DateTime<Utc>>,
}

/// Reject the login attempt with HTTP `429 Too Many Requests` (and `Retry-After`) if either the
/// account `(tenant, email)` or the client IP is currently locked out.
///
/// Called before user lookup and Argon2id verification so locked attempts neither consume hashing
/// capacity nor reveal whether the target tenant or account exists.
pub async fn check_login_allowed(
    pool: &PgPool,
    tenant: &str,
    normalized_email: &str,
    client_ip: Option<IpAddr>,
) -> Result<(), ApiError> {
    let account_key = account_scope_key(tenant, normalized_email);
    let ip_key = client_ip.map(ip_scope_key);

    let active_lock: Option<ActiveLockRow> = sqlx::query_as(
        "SELECT scope,
                EXTRACT(EPOCH FROM (locked_until - NOW()))::double precision AS remaining_secs
         FROM login_attempts
         WHERE locked_until > NOW()
           AND (
               (scope = $1 AND scope_key = $2)
               OR ($4::text IS NOT NULL AND scope = $3 AND scope_key = $4)
           )
         ORDER BY locked_until DESC
         LIMIT 1",
    )
    .bind(SCOPE_ACCOUNT)
    .bind(&account_key)
    .bind(SCOPE_IP)
    .bind(ip_key.as_deref())
    .fetch_optional(pool)
    .await?;

    if let Some(lock) = active_lock {
        let retry_after_secs = lock.remaining_secs.ceil().max(1.0) as u64;
        tracing::warn!(
            scope = %lock.scope,
            tenant = %tenant,
            email = %normalized_email,
            client_ip = ?client_ip,
            retry_after_secs,
            "blocked login attempt due to active rate-limit lockout"
        );
        return Err(ApiError::TooManyRequestsWithRetry {
            message: "too many failed sign-in attempts; please try again later".to_string(),
            retry_after_secs,
        });
    }

    Ok(())
}

/// Record a failed login attempt for the account and (when present) client IP, applying
/// progressive exponential backoff once the configured failure threshold is reached.
pub async fn record_login_failure(
    pool: &PgPool,
    cfg: &LoginRateLimitConfig,
    tenant: &str,
    normalized_email: &str,
    client_ip: Option<IpAddr>,
) -> Result<(), ApiError> {
    let account_key = account_scope_key(tenant, normalized_email);
    let account_state = record_scope_failure(
        pool,
        SCOPE_ACCOUNT,
        &account_key,
        cfg.account_max_attempts,
        cfg.window_secs,
        cfg.lockout_base_secs,
        cfg.lockout_max_secs,
    )
    .await?;

    let ip_state = if let Some(ip) = client_ip {
        let key = ip_scope_key(ip);
        Some(
            record_scope_failure(
                pool,
                SCOPE_IP,
                &key,
                cfg.ip_max_attempts,
                cfg.window_secs,
                cfg.lockout_base_secs,
                cfg.lockout_max_secs,
            )
            .await?,
        )
    } else {
        None
    };

    tracing::warn!(
        tenant = %tenant,
        email = %normalized_email,
        client_ip = ?client_ip,
        account_failed_count = account_state.failed_count,
        account_locked_until = ?account_state.locked_until,
        ip_failed_count = ip_state.as_ref().map(|s| s.failed_count),
        ip_locked_until = ?ip_state.as_ref().and_then(|s| s.locked_until),
        "failed login attempt recorded"
    );

    if FAILURE_CLEANUP_COUNTER
        .fetch_add(1, Ordering::Relaxed)
        .is_multiple_of(CLEANUP_INTERVAL)
    {
        if let Err(err) = cleanup_expired_attempts(pool).await {
            tracing::warn!(error = %err, "opportunistic cleanup of expired login attempts failed");
        }
    }

    Ok(())
}

async fn record_scope_failure(
    pool: &PgPool,
    scope: &str,
    scope_key: &str,
    max_attempts: i32,
    window_secs: i64,
    lockout_base_secs: i64,
    lockout_max_secs: i64,
) -> Result<RecordedFailureRow, sqlx::Error> {
    sqlx::query_as(
        "INSERT INTO login_attempts (
             scope,
             scope_key,
             failed_count,
             window_started_at,
             last_failed_at,
             locked_until,
             expires_at
         )
         VALUES (
             $1,
             $2,
             1,
             NOW(),
             NOW(),
             CASE
                 WHEN 1 >= $3 THEN NOW() + make_interval(secs => LEAST($5, $6)::double precision)
                 ELSE NULL
             END,
             CASE
                 WHEN 1 >= $3 THEN NOW() + make_interval(secs => (LEAST($5, $6) + $4)::double precision)
                 ELSE NOW() + make_interval(secs => $4::double precision)
             END
         )
         ON CONFLICT (scope, scope_key) DO UPDATE
         SET failed_count = CASE
                 WHEN login_attempts.expires_at <= NOW() THEN 1
                 ELSE LEAST(login_attempts.failed_count, 1000000) + 1
             END,
             window_started_at = CASE
                 WHEN login_attempts.expires_at <= NOW() THEN NOW()
                 ELSE login_attempts.window_started_at
             END,
             last_failed_at = NOW(),
             locked_until = CASE
                 WHEN (CASE WHEN login_attempts.expires_at <= NOW() THEN 1 ELSE LEAST(login_attempts.failed_count, 1000000) + 1 END) >= $3 THEN
                     NOW() + make_interval(
                         secs => LEAST(
                             $6,
                             $5 * (1::bigint << LEAST(
                                 (CASE WHEN login_attempts.expires_at <= NOW() THEN 1 ELSE LEAST(login_attempts.failed_count, 1000000) + 1 END) - $3,
                                 20
                             ))
                         )::double precision
                     )
                 ELSE NULL
             END,
             expires_at = CASE
                 WHEN (CASE WHEN login_attempts.expires_at <= NOW() THEN 1 ELSE LEAST(login_attempts.failed_count, 1000000) + 1 END) >= $3 THEN
                     NOW() + make_interval(
                         secs => (
                             LEAST(
                                 $6,
                                 $5 * (1::bigint << LEAST(
                                     (CASE WHEN login_attempts.expires_at <= NOW() THEN 1 ELSE LEAST(login_attempts.failed_count, 1000000) + 1 END) - $3,
                                     20
                                 ))
                             ) + $4
                         )::double precision
                     )
                 WHEN login_attempts.expires_at <= NOW() THEN
                     NOW() + make_interval(secs => $4::double precision)
                 ELSE
                     login_attempts.window_started_at + make_interval(secs => $4::double precision)
             END
         RETURNING failed_count, locked_until",
    )
    .bind(scope)
    .bind(scope_key)
    .bind(max_attempts)
    .bind(window_secs)
    .bind(lockout_base_secs)
    .bind(lockout_max_secs)
    .fetch_one(pool)
    .await
}

/// Clear the account-scoped failure counter inside an active login transaction so a successful
/// sign-in resets prior failed attempts for that account without clearing IP-level counters.
pub async fn clear_account_failures_tx(
    tx: &mut Transaction<'_, Postgres>,
    tenant: &str,
    normalized_email: &str,
) -> Result<(), sqlx::Error> {
    let account_key = account_scope_key(tenant, normalized_email);
    sqlx::query("DELETE FROM login_attempts WHERE scope = $1 AND scope_key = $2")
        .bind(SCOPE_ACCOUNT)
        .bind(&account_key)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Delete expired rows from `login_attempts` and return the number of removed entries.
pub async fn cleanup_expired_attempts(pool: &PgPool) -> Result<u64, sqlx::Error> {
    let result = sqlx::query("DELETE FROM login_attempts WHERE expires_at <= NOW()")
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use axum::http::HeaderValue;

    use super::*;

    #[test]
    fn extract_client_ip_ignores_forwarding_headers_when_hops_is_zero() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", HeaderValue::from_static("198.51.100.10"));
        headers.insert("x-real-ip", HeaderValue::from_static("198.51.100.11"));
        let peer = Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 5)));

        assert_eq!(extract_client_ip(&headers, peer, 0), peer);
        assert_eq!(extract_client_ip(&headers, None, 0), None);
    }

    #[test]
    fn extract_client_ip_walks_xff_from_right_to_prevent_spoofing() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("1.2.3.4, 203.0.113.5, 198.51.100.20"),
        );
        let peer = Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)));

        // 1 trusted proxy (e.g. Nginx): rightmost entry appended by proxy.
        assert_eq!(
            extract_client_ip(&headers, peer, 1),
            Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 20)))
        );
        // 2 trusted proxies (e.g. CloudFront -> Nginx): 2nd from right, ignoring spoofed 1.2.3.4.
        assert_eq!(
            extract_client_ip(&headers, peer, 2),
            Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 5)))
        );
        // More hops than entries clamps safely to leftmost valid IP.
        assert_eq!(
            extract_client_ip(&headers, peer, 5),
            Some(IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4)))
        );
    }

    #[test]
    fn extract_client_ip_falls_back_to_x_real_ip_and_canonicalizes_v4_mapped_v6() {
        let mut headers = HeaderMap::new();
        headers.insert("x-real-ip", HeaderValue::from_static("::ffff:203.0.113.42"));
        assert_eq!(
            extract_client_ip(&headers, None, 1),
            Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 42)))
        );

        let v6_peer = Some(IpAddr::V6(Ipv6Addr::new(
            0, 0, 0, 0, 0, 0xffff, 0xc000, 0x0201,
        )));
        assert_eq!(
            extract_client_ip(&HeaderMap::new(), v6_peer, 0),
            Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)))
        );
    }

    #[test]
    fn account_scope_key_is_unambiguous_across_delimiters() {
        let a = account_scope_key("a:b", "c@example.com");
        let b = account_scope_key("a", "b:c@example.com");
        assert_ne!(a, b);
        assert_eq!(a.len(), 64);

        let default_tenant = account_scope_key("default", "alice@example.com");
        let acme_tenant = account_scope_key("acme", "alice@example.com");
        let super_admin = account_scope_key("", "alice@example.com");
        assert_ne!(default_tenant, acme_tenant);
        assert_ne!(default_tenant, super_admin);
    }
}
