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
/// - An `Authorization: Bearer <rs256-jwt>` access token (verified statelessly), or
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
                        u.is_active AND COALESCE(t.is_active, TRUE) AS is_active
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
    use http_body_util::BodyExt;
    use sqlx::postgres::PgPoolOptions;
    use tower::ServiceExt;
    use uuid::Uuid;

    use crate::auth::jwt::JwtService;
    use crate::auth::Role;
    use crate::build_router;
    use crate::config::Config;
    use crate::AppState;

    fn stateless_test_app() -> (axum::Router, AppState) {
        let config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
        let pool = PgPoolOptions::new()
            .connect_lazy(&config.database_url)
            .expect("lazy pool");
        let jwt = Arc::new(
            JwtService::generate_ephemeral(config.jwt_issuer.clone(), config.jwt_access_ttl_secs)
                .expect("ephemeral jwt"),
        );
        let upload_semaphore = Arc::new(tokio::sync::Semaphore::new(
            config.attachment_upload_concurrency,
        ));
        let password_limiter = Arc::new(crate::auth::password::PasswordHashLimiter::new(
            config.password_hash_max_concurrent,
            std::time::Duration::from_millis(config.password_hash_acquire_timeout_ms),
        ));
        let state = AppState {
            pool,
            config: Arc::new(config),
            jwt,
            decision: None,
            storage: None,
            upload_semaphore,
            password_limiter,
            cipher: Arc::new(crate::crypto::SecretCipher::for_test_ephemeral()),
            email_sender: Arc::new(crate::notifications::smtp::LettreEmailSender),
        };
        let app = build_router(state.clone());
        (app, state)
    }

    #[tokio::test]
    async fn api_doc_endpoints_enforce_operator_only_access_control() {
        let (app, state) = stateless_test_app();
        let uid = Uuid::now_v7();
        let admin_tok = state
            .jwt
            .issue_access_token(uid, Role::Admin, Uuid::now_v7())
            .unwrap();
        let ops_tok = state
            .jwt
            .issue_access_token(uid, Role::Operator, Uuid::now_v7())
            .unwrap();
        let req_tok = state
            .jwt
            .issue_access_token(uid, Role::Requester, Uuid::now_v7())
            .unwrap();

        for path in ["/openapi.json", "/api-doc", "/api-doc/scalar.js"] {
            // Unauthenticated -> 401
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

            // Requester JWT -> 403
            let req_resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header(header::AUTHORIZATION, format!("Bearer {req_tok}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                req_resp.status(),
                StatusCode::FORBIDDEN,
                "requester {path} must return 403"
            );

            // Operator JWT -> 200
            let ops_resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header(header::AUTHORIZATION, format!("Bearer {ops_tok}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                ops_resp.status(),
                StatusCode::OK,
                "operator {path} must return 200"
            );

            // Admin JWT -> 200
            let admin_resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                admin_resp.status(),
                StatusCode::OK,
                "admin {path} must return 200"
            );
        }
    }

    #[tokio::test]
    async fn api_doc_html_enforces_nonce_csp_zero_cdn_and_disables_agent() {
        let (app, state) = stateless_test_app();
        let ops_tok = state
            .jwt
            .issue_access_token(Uuid::now_v7(), Role::Operator, Uuid::now_v7())
            .unwrap();

        let resp1 = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api-doc")
                    .header(header::AUTHORIZATION, format!("Bearer {ops_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp1.status(), StatusCode::OK);
        let csp1 = resp1
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .expect("missing Content-Security-Policy")
            .to_str()
            .unwrap()
            .to_string();
        let html_bytes = resp1.into_body().collect().await.unwrap().to_bytes();
        let html = String::from_utf8(html_bytes.to_vec()).unwrap();

        assert!(csp1.contains("default-src 'none'"));
        assert!(csp1.contains("frame-ancestors 'none'"));
        assert!(!csp1.contains("http://") && !csp1.contains("https://"));

        // Extract per-request nonce from CSP script-src directive
        let nonce_prefix = "script-src 'self' 'nonce-";
        let start = csp1
            .find(nonce_prefix)
            .expect("CSP must include script-src 'self' 'nonce-...'")
            + nonce_prefix.len();
        let end = csp1[start..].find('\'').expect("closing nonce quote") + start;
        let nonce = &csp1[start..end];
        assert!(!nonce.is_empty());

        // Self-hosted favicon + bundle + nonce on every script tag + zero CDN URLs
        assert!(html.contains(r#"<link rel="icon" type="image/svg+xml" href="/favicon.svg" />"#));
        assert!(html.contains(&format!(
            r#"<script src="/api-doc/scalar.js" nonce="{nonce}"></script>"#
        )));
        assert!(html.contains(&format!(r#"<script nonce="{nonce}">"#)));
        assert!(!html.contains("http://") && !html.contains("https://"));
        assert!(!html.contains("jsdelivr") && !html.contains("unpkg"));

        // Scalar agent & telemetry disabled
        assert!(html.contains("agent: { disabled: true }"));
        assert!(html.contains("telemetry: false"));
        assert!(html.contains("url: '/openapi.json'"));

        // Second request must use a fresh nonce
        let resp2 = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api-doc")
                    .header(header::AUTHORIZATION, format!("Bearer {ops_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let csp2 = resp2
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .unwrap()
            .to_str()
            .unwrap();
        assert_ne!(csp1, csp2, "CSP nonce must be fresh on every response");

        // Self-hosted JS bundle endpoint returns non-empty JavaScript
        let js_resp = app
            .oneshot(
                Request::builder()
                    .uri("/api-doc/scalar.js")
                    .header(header::AUTHORIZATION, format!("Bearer {ops_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(js_resp.status(), StatusCode::OK);
        assert!(js_resp
            .headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("application/javascript"));
        let js_bytes = js_resp.into_body().collect().await.unwrap().to_bytes();
        assert!(
            js_bytes.len() > 100_000,
            "expected full self-hosted Scalar bundle, got {} bytes",
            js_bytes.len()
        );
    }
}
