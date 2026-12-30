use axum::extract::FromRequestParts;
use axum::http::header::{self, HeaderName};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::rngs::OsRng;
use rand::RngCore;
use uuid::Uuid;

use crate::auth::routes::{extract_cookie, hash_token, REFRESH_COOKIE_NAME};
use crate::auth::{AuthUser, Role};
use crate::error::ApiError;
use crate::openapi::openapi_json_pretty;
use crate::AppState;

/// Lockfile-pinned `@scalar/api-reference` standalone browser bundle copied via
/// `web/scripts/copy-scalar-bundle.mjs`.
const SCALAR_STANDALONE_JS: &[u8] = include_bytes!("../assets/scalar.js");

/// Extractor gating `/openapi.json`, `/api-doc`, and `/api-doc/scalar.js` to
/// authenticated workbench (`operator` or `admin`) sessions.
///
/// Accepts either:
/// - An `Authorization: Bearer <rs256-jwt>` access token (verified against live DB state), or
/// - A valid, active, non-expired `kinet_refresh` HttpOnly cookie belonging to an active user.
///
/// Returns `401 Unauthorized` when unauthenticated or invalid, and `403 Forbidden`
/// when authenticated as a non-workbench role (e.g. `requester`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperatorDocAuth(pub AuthUser);

#[derive(Debug, sqlx::FromRow)]
struct RefreshSessionUserRow {
    id: Uuid,
    tenant_id: Option<Uuid>,
    role: String,
    is_active: bool,
    token_version: i64,
}

impl FromRequestParts<AppState> for OperatorDocAuth {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        if let Some(raw_auth) = parts.headers.get(header::AUTHORIZATION) {
            let auth_str = raw_auth.to_str().map_err(|_| ApiError::Unauthorized)?;
            let (scheme, token) = auth_str.split_once(' ').ok_or(ApiError::Unauthorized)?;
            if !scheme.eq_ignore_ascii_case("bearer") {
                return Err(ApiError::Unauthorized);
            }
            let token = token.trim();
            if token.is_empty() {
                return Err(ApiError::Unauthorized);
            }
            let user = AuthUser::from_access_token(state, token).await?;
            if !user.role.is_workbench_role() {
                return Err(ApiError::Forbidden);
            }
            return Ok(Self(user));
        }

        if let Some(raw_cookie) = extract_cookie(&parts.headers, REFRESH_COOKIE_NAME) {
            let token_hash = hash_token(&raw_cookie);
            let row: Option<RefreshSessionUserRow> = sqlx::query_as(
                "SELECT u.id, u.tenant_id, u.role,
                        u.is_active AND COALESCE(t.is_active, TRUE) AS is_active,
                        u.token_version
                 FROM refresh_tokens rt
                 JOIN users u ON u.id = rt.user_id
                 LEFT JOIN tenants t ON t.id = u.tenant_id
                 WHERE rt.token_hash = $1
                   AND rt.revoked_at IS NULL
                   AND rt.expires_at > NOW()",
            )
            .bind(&token_hash)
            .fetch_optional(&state.pool)
            .await?;

            let Some(row) = row else {
                return Err(ApiError::Unauthorized);
            };
            if !row.is_active {
                return Err(ApiError::Unauthorized);
            }
            let role = Role::parse(&row.role).map_err(|_| ApiError::Unauthorized)?;
            if !role.is_workbench_role() {
                return Err(ApiError::Forbidden);
            }
            return Ok(Self(AuthUser {
                user_id: row.id,
                role,
                tenant_id: row.tenant_id,
                impersonation_event_id: None,
                token_version: row.token_version,
            }));
        }

        Err(ApiError::Unauthorized)
    }
}

/// Build the router for operator-gated OpenAPI spec and self-hosted Scalar API reference.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/openapi.json", get(serve_openapi_json))
        .route("/api-doc", get(serve_scalar_html))
        .route("/api-doc/scalar.js", get(serve_scalar_bundle))
}

async fn serve_openapi_json(_auth: OperatorDocAuth) -> Result<impl IntoResponse, ApiError> {
    let body = openapi_json_pretty().map_err(|err| {
        ApiError::Internal(anyhow::anyhow!("failed to serialize OpenAPI spec: {err}"))
    })?;
    Ok((
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json; charset=utf-8"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
        ],
        body,
    ))
}

async fn serve_scalar_html(_auth: OperatorDocAuth) -> Result<impl IntoResponse, ApiError> {
    let nonce = generate_csp_nonce();
    let csp = format!(
        "default-src 'none'; script-src 'self' 'nonce-{nonce}'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'"
    );
    let csp_header = HeaderValue::from_str(&csp)
        .map_err(|err| ApiError::Internal(anyhow::anyhow!("invalid CSP header: {err}")))?;

    let html = render_scalar_html(&nonce);

    Ok((
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            ),
            (header::CONTENT_SECURITY_POLICY, csp_header),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (
                HeaderName::from_static("referrer-policy"),
                HeaderValue::from_static("no-referrer"),
            ),
        ],
        html,
    ))
}

async fn serve_scalar_bundle(_auth: OperatorDocAuth) -> impl IntoResponse {
    (
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/javascript; charset=utf-8"),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=3600"),
            ),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
        ],
        SCALAR_STANDALONE_JS,
    )
}

fn generate_csp_nonce() -> String {
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn render_scalar_html(nonce: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <link rel="icon" type="image/svg+xml" href="/favicon.svg" />
    <title>kinet API Reference</title>
  </head>
  <body>
    <div id="app"></div>
    <script src="/api-doc/scalar.js" nonce="{nonce}"></script>
    <script nonce="{nonce}">
      Scalar.createApiReference('#app', {{
        url: '/openapi.json',
        agent: {{ disabled: true }},
        telemetry: false,
        withDefaultFonts: false
      }});
    </script>
  </body>
</html>
"#
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use sqlx::postgres::PgPoolOptions;
    use tower::ServiceExt;

    use super::{generate_csp_nonce, render_scalar_html, SCALAR_STANDALONE_JS};
    use crate::auth::jwt::JwtService;
    use crate::build_router;
    use crate::config::Config;
    use crate::AppState;

    fn stateless_test_app() -> axum::Router {
        let config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
        let pool = PgPoolOptions::new()
            .connect_lazy(&config.database_url)
            .expect("lazy pool");
        let jwt = Arc::new(
            JwtService::generate_ephemeral(config.jwt_issuer.clone(), config.jwt_access_ttl_secs)
                .expect("ephemeral jwt"),
        );
        let upload_limiter = Arc::new(crate::attachments::UploadConcurrencyLimiter::from_config(
            &config,
        ));
        let password_limiter = Arc::new(crate::auth::password::PasswordHashLimiter::new(
            config.password_hash_max_concurrent,
            std::time::Duration::from_millis(config.password_hash_acquire_timeout_ms),
        ));
        let suggestions_rate_limiter =
            Arc::new(crate::tickets::suggestions::SuggestionsRateLimiter::new(
                config.suggestions_max_per_tenant_per_minute,
            ));
        let state = AppState {
            pool,
            config: Arc::new(config),
            jwt,
            decision: None,
            suggestions_rate_limiter,
            storage: None,
            upload_limiter,
            password_limiter,
            avatar_uploads: Arc::new(crate::users::avatar::AvatarUploadLimiter::default()),
            cipher: Arc::new(crate::crypto::SecretCipher::for_test_ephemeral()),
            email_sender: Arc::new(crate::notifications::smtp::LettreEmailSender),
            captcha_verifier: Arc::new(
                crate::captcha::verify::ReqwestCaptchaVerifier::new()
                    .expect("test captcha verifier"),
            ),
        };
        build_router(state)
    }

    #[tokio::test]
    async fn api_doc_endpoints_reject_unauthenticated_and_malformed_requests() {
        let app = stateless_test_app();

        for path in ["/openapi.json", "/api-doc", "/api-doc/scalar.js"] {
            let unauth = app
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(
                unauth.status(),
                StatusCode::UNAUTHORIZED,
                "unauthenticated {path} must return 401"
            );

            let bad_jwt = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header(header::AUTHORIZATION, "Bearer invalid-token")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                bad_jwt.status(),
                StatusCode::UNAUTHORIZED,
                "invalid jwt on {path} must return 401"
            );
        }
    }

    #[test]
    fn scalar_html_uses_fresh_nonces_zero_cdn_and_disables_agent() {
        let nonce1 = generate_csp_nonce();
        let nonce2 = generate_csp_nonce();
        assert!(!nonce1.is_empty());
        assert_ne!(nonce1, nonce2);

        let html = render_scalar_html(&nonce1);
        assert!(html.contains(r#"<link rel="icon" type="image/svg+xml" href="/favicon.svg" />"#));
        assert!(html.contains(&format!(
            r#"<script src="/api-doc/scalar.js" nonce="{nonce1}"></script>"#
        )));
        assert!(html.contains(&format!(r#"<script nonce="{nonce1}">"#)));
        assert!(!html.contains("http://") && !html.contains("https://"));
        assert!(!html.contains("jsdelivr") && !html.contains("unpkg"));
        assert!(html.contains("agent: { disabled: true }"));
        assert!(html.contains("telemetry: false"));
        assert!(html.contains("url: '/openapi.json'"));
        assert!(SCALAR_STANDALONE_JS.len() > 100_000);
    }
}
