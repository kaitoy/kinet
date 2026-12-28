use std::collections::HashSet;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use kinet_api::auth::jwt::JwtService;
use kinet_api::auth::{Role, DEFAULT_TENANT_ID};
use kinet_api::config::Config;
use kinet_api::openapi::{openapi_json_pretty, ApiDoc};
use kinet_api::{build_router, AppState};
use serde_json::Value;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;
use utoipa::OpenApi;
use uuid::Uuid;

fn stateless_app() -> (axum::Router, AppState) {
    let config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    let pool = PgPoolOptions::new()
        .connect_lazy(&config.database_url)
        .expect("lazy pool creation should not require a live database");
    let jwt = Arc::new(
        JwtService::generate_ephemeral(config.jwt_issuer.clone(), config.jwt_access_ttl_secs)
            .expect("ephemeral RS256 keypair should succeed"),
    );
    let upload_semaphore = Arc::new(tokio::sync::Semaphore::new(
        config.attachment_upload_concurrency,
    ));
    let state = AppState {
        pool,
        config: Arc::new(config),
        jwt,
        decision: None,
        storage: None,
        upload_semaphore,
        cipher: Arc::new(kinet_api::crypto::SecretCipher::for_test_ephemeral()),
        email_sender: Arc::new(kinet_api::notifications::smtp::LettreEmailSender),
    };
    let app = build_router(state.clone());
    (app, state)
}

#[test]
fn checked_in_openapi_json_matches_generated_spec_without_drift() {
    let checked_in = include_str!("../openapi.json").replace("\r\n", "\n");
    let generated = openapi_json_pretty().expect("serialize OpenAPI 3.1 spec");

    assert_eq!(
        checked_in, generated,
        "crates/kinet-api/openapi.json is out of date; run `cargo run --bin export_openapi -- --output openapi.json`"
    );

    let parsed: Value = serde_json::from_str(&generated).expect("valid OpenAPI JSON");
    assert_eq!(parsed["openapi"], "3.1.0");
    assert!(
        parsed["info"].get("license").is_none(),
        "info.license should be omitted rather than carrying an empty name"
    );

    // Ensure every operationId across all paths and methods is unique.
    let paths = parsed["paths"].as_object().expect("paths map");
    let mut op_ids = HashSet::new();
    let mut op_count = 0usize;
    for (path, methods) in paths {
        let method_map = methods.as_object().expect("path item object");
        for (method, operation) in method_map {
            let op_id = operation["operationId"]
                .as_str()
                .unwrap_or_else(|| panic!("missing operationId on {method} {path}"));
            assert!(
                op_ids.insert(op_id.to_string()),
                "duplicate operationId '{op_id}' on {method} {path}"
            );
            op_count += 1;
        }
    }
    for required_op in [
        "auth_update_me",
        "auth_signup",
        "auth_complete_signup",
        "auth_upload_my_avatar",
        "auth_delete_my_avatar",
        "users_get_avatar",
        "notifications_get_preferences",
        "notifications_update_preferences",
        "admin_get_smtp_settings",
        "admin_update_smtp_settings",
        "admin_send_smtp_test_email",
        "admin_list_notification_outbox",
        "admin_get_notification_outbox_item",
        "admin_retry_notification_outbox_item",
        "admin_delete_notification_outbox_item",
    ] {
        assert!(
            op_ids.contains(required_op),
            "expected {required_op} operationId in OpenAPI spec"
        );
    }
    assert_eq!(
        op_count, 100,
        "expected all 100 REST operations in OpenAPI spec"
    );

    // PortalTicketRecord must omit internal operator assignment fields.
    let portal_ticket_props = parsed["components"]["schemas"]["PortalTicketRecord"]["properties"]
        .as_object()
        .expect("PortalTicketRecord schema properties");
    assert!(
        !portal_ticket_props.contains_key("assignee_id"),
        "PortalTicketRecord must not expose assignee_id"
    );
    assert!(
        !portal_ticket_props.contains_key("assignee_group_id"),
        "PortalTicketRecord must not expose assignee_group_id"
    );

    // Sanity check ApiDoc::openapi() directly too.
    let doc = ApiDoc::openapi();
    assert_eq!(doc.info.title, "kinet API");
}

#[tokio::test]
async fn openapi_and_scalar_routes_enforce_operator_rbac_and_headers() {
    let (app, state) = stateless_app();
    let user_id = Uuid::now_v7();
    let operator_token = state
        .jwt
        .issue_access_token(user_id, Role::Operator, DEFAULT_TENANT_ID)
        .expect("operator token");
    let requester_token = state
        .jwt
        .issue_access_token(user_id, Role::Requester, DEFAULT_TENANT_ID)
        .expect("requester token");

    for path in ["/openapi.json", "/api-doc", "/api-doc/scalar.js"] {
        // 1. Unauthenticated -> 401
        let unauth = app
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED, "{path} unauth");

        // 2. Malformed scheme -> 401
        let bad_scheme = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header(header::AUTHORIZATION, format!("Basic {operator_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            bad_scheme.status(),
            StatusCode::UNAUTHORIZED,
            "{path} non-bearer scheme"
        );

        // 3. Invalid JWT -> 401
        let bad_jwt = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header(header::AUTHORIZATION, "Bearer not-a-valid-jwt")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            bad_jwt.status(),
            StatusCode::UNAUTHORIZED,
            "{path} invalid jwt"
        );

        // 4. Requester role -> 403 Forbidden
        let requester_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header(header::AUTHORIZATION, format!("Bearer {requester_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            requester_resp.status(),
            StatusCode::FORBIDDEN,
            "{path} requester must be forbidden"
        );
    }

    // 5. Operator GET /openapi.json returns live spec matching checked-in JSON
    let spec_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/openapi.json")
                .header(header::AUTHORIZATION, format!("Bearer {operator_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(spec_resp.status(), StatusCode::OK);
    assert_eq!(
        spec_resp.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let spec_bytes = spec_resp.into_body().collect().await.unwrap().to_bytes();
    let spec_text = String::from_utf8(spec_bytes.to_vec()).unwrap();
    assert_eq!(spec_text, openapi_json_pretty().unwrap());

    // 6. Operator GET /api-doc serves self-hosted Scalar HTML with per-response CSP nonce
    let doc_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api-doc")
                .header(header::AUTHORIZATION, format!("Bearer {operator_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(doc_resp.status(), StatusCode::OK);
    let csp = doc_resp
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .expect("Content-Security-Policy header")
        .to_str()
        .unwrap()
        .to_string();
    let html_bytes = doc_resp.into_body().collect().await.unwrap().to_bytes();
    let html = String::from_utf8(html_bytes.to_vec()).unwrap();

    let nonce_marker = "script-src 'self' 'nonce-";
    let start = csp.find(nonce_marker).expect("CSP script-src with nonce") + nonce_marker.len();
    let end = csp[start..].find('\'').expect("end of nonce") + start;
    let nonce = &csp[start..end];
    assert!(!nonce.is_empty());

    // Verify zero CDN URLs and every <script> tag carries the CSP nonce
    assert!(!html.contains("http://") && !html.contains("https://"));
    assert!(html.contains(&format!(
        r#"<script src="/api-doc/scalar.js" nonce="{nonce}"></script>"#
    )));
    assert!(html.contains("agent: { disabled: true }"));
    assert!(html.contains("telemetry: false"));

    let script_tags: Vec<&str> = html
        .match_indices("<script")
        .map(|(i, _)| {
            let rest = &html[i..];
            let close = rest.find('>').expect("closing >");
            &rest[..=close]
        })
        .collect();
    assert_eq!(
        script_tags.len(),
        2,
        "expected bundle + inline bootstrap scripts"
    );
    for tag in script_tags {
        assert!(
            tag.contains(&format!(r#"nonce="{nonce}""#)),
            "script tag missing nonce: {tag}"
        );
    }

    // 7. Operator GET /api-doc/scalar.js returns the embedded Scalar standalone bundle
    let bundle_resp = app
        .oneshot(
            Request::builder()
                .uri("/api-doc/scalar.js")
                .header(header::AUTHORIZATION, format!("Bearer {operator_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bundle_resp.status(), StatusCode::OK);
    let bundle_bytes = bundle_resp.into_body().collect().await.unwrap().to_bytes();
    let bundle_text = String::from_utf8_lossy(&bundle_bytes);
    assert!(bundle_text.contains("createApiReference"));
}
