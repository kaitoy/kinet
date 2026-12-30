mod common;

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::response::IntoResponse;
use http_body_util::BodyExt;
use kinet_api::auth::jwt::JwtService;
use kinet_api::config::{Config, ConfigError};
use kinet_api::error::{ApiError, FieldConflict};
use kinet_api::{build_router, AppState};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

#[sqlx::test(migrations = "./migrations")]
async fn migrations_create_schema_sequences_and_constraints(pool: sqlx::PgPool) {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT tablename FROM pg_tables WHERE schemaname = 'public' ORDER BY tablename",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    for expected in [
        "email_verification_tokens",
        "login_attempts",
        "notification_outbox",
        "notifications",
        "refresh_tokens",
        "smtp_settings",
        "ticket_audit_logs",
        "ticket_comments",
        "ticket_links",
        "tickets",
        "user_credentials",
        "user_identities",
        "user_notification_preferences",
        "users",
    ] {
        assert!(
            tables.contains(&expected.to_string()),
            "missing table {expected}; found: {tables:?}"
        );
    }

    let notification_indexes: Vec<String> = sqlx::query_scalar(
        "SELECT indexname FROM pg_indexes WHERE schemaname = 'public' AND tablename = 'notifications' ORDER BY indexname",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    for expected in [
        "idx_notifications_ticket_id",
        "idx_notifications_user_created",
        "idx_notifications_user_unread",
    ] {
        assert!(
            notification_indexes.contains(&expected.to_string()),
            "missing notification index {expected}; found: {notification_indexes:?}"
        );
    }

    let outbox_indexes: Vec<String> = sqlx::query_scalar(
        "SELECT indexname FROM pg_indexes WHERE schemaname = 'public' AND tablename = 'notification_outbox' ORDER BY indexname",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    for expected in [
        "idx_notification_outbox_channel_due",
        "idx_notification_outbox_channel_sending_lease",
        "idx_notification_outbox_created",
        "idx_notification_outbox_notification_id",
        "idx_notification_outbox_ticket_id",
    ] {
        assert!(
            outbox_indexes.contains(&expected.to_string()),
            "missing notification_outbox index {expected}; found: {outbox_indexes:?}"
        );
    }

    let smtp_row: (Uuid, bool, i32, String) =
        sqlx::query_as("SELECT id, enabled, port, security FROM smtp_settings")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        smtp_row,
        (
            Uuid::parse_str("00000000-0000-0000-0000-000000000001").unwrap(),
            false,
            587,
            "starttls".to_string(),
        )
    );

    let notification_check_def: String = sqlx::query_scalar(
        "SELECT pg_get_constraintdef(oid)
         FROM pg_constraint
         WHERE conname = 'notifications_notification_type_check'
           AND conrelid = 'notifications'::regclass",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    for event_type in [
        "ticket_created",
        "ticket_assigned",
        "ticket_group_assigned",
        "ticket_status_changed",
        "public_comment_added",
        "internal_comment_added",
        "priority_escalated",
    ] {
        assert!(
            notification_check_def.contains(event_type),
            "expected {event_type} in notifications_notification_type_check: {notification_check_def}"
        );
    }

    let in_powersync_pub: Vec<String> = sqlx::query_scalar(
        "SELECT tablename
         FROM pg_publication_tables
         WHERE pubname = 'powersync'
           AND tablename = ANY($1)",
    )
    .bind(vec![
        "email_verification_tokens",
        "login_attempts",
        "notifications",
        "smtp_settings",
        "user_notification_preferences",
        "notification_outbox",
    ])
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        in_powersync_pub.is_empty(),
        "notification tables must not be included in the powersync publication; found: {in_powersync_pub:?}"
    );

    // Ticket numbers are counted per tenant; the old global sequences are gone.
    let counters: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticket_counters
         WHERE tenant_id = '01950000-0000-7000-8000-000000000001' AND last_number = 0",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(counters, 6);

    let has_trgm: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'pg_trgm')")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(has_trgm, "expected pg_trgm extension to be enabled");

    // Verify CHECK constraint: requester_id IS NOT NULL OR requester_email IS NOT NULL
    let err = sqlx::query(
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, status, created_at, updated_at, tenant_id)
         VALUES (gen_random_uuid(), 'INC-1', 'incident', 't', 'new', now(), now(), '01950000-0000-7000-8000-000000000001')",
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert!(
        err.to_string().contains("tickets_requester_check"),
        "expected tickets_requester_check failure, got: {err}"
    );

    // Shadow requester ticket with NULL requester_id and non-NULL requester_email succeeds
    let shadow_ticket_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, status, requester_email, tenant_id)
         VALUES ($1, 'INQ-1', 'inquiry', 'Shadow inquiry', 'new', 'alice@example.com', '01950000-0000-7000-8000-000000000001')",
    )
    .bind(shadow_ticket_id)
    .execute(&pool)
    .await
    .unwrap();

    // Verify self-link check constraint on ticket_links
    let user_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, display_name, email, role, tenant_id)
         VALUES ($1, 'Ops User', 'ops@example.com', 'operator', '01950000-0000-7000-8000-000000000001')",
    )
    .bind(user_id)
    .execute(&pool)
    .await
    .unwrap();

    let default_avatar_style: String =
        sqlx::query_scalar("SELECT avatar_style FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(default_avatar_style, "emblem");

    let bad_avatar_err = sqlx::query("UPDATE users SET avatar_style = 'invalid' WHERE id = $1")
        .bind(user_id)
        .execute(&pool)
        .await
        .unwrap_err();
    assert!(
        bad_avatar_err.to_string().contains("avatar_style"),
        "expected avatar_style CHECK constraint error, got: {bad_avatar_err}"
    );

    let self_link_err = sqlx::query(
        "INSERT INTO ticket_links (id, source_ticket_id, target_ticket_id, link_type, created_by, tenant_id)
         VALUES ($1, $2, $2, 'related_to', $3, '01950000-0000-7000-8000-000000000001')",
    )
    .bind(Uuid::now_v7())
    .bind(shadow_ticket_id)
    .bind(user_id)
    .execute(&pool)
    .await
    .unwrap_err();
    assert!(
        self_link_err.to_string().contains("ticket_links"),
        "expected self-link CHECK constraint error, got: {self_link_err}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn healthz_and_readyz_return_200_ok(pool: sqlx::PgPool) {
    let config = Arc::new(Config::for_test(
        "postgres://kinet:kinet@localhost:5432/kinet",
    ));
    let jwt = Arc::new(
        JwtService::generate_ephemeral(config.jwt_issuer.clone(), config.jwt_access_ttl_secs)
            .unwrap(),
    );
    let upload_limiter =
        Arc::new(kinet_api::attachments::UploadConcurrencyLimiter::from_config(&config));
    let password_limiter = Arc::new(kinet_api::auth::password::PasswordHashLimiter::new(
        config.password_hash_max_concurrent,
        std::time::Duration::from_millis(config.password_hash_acquire_timeout_ms),
    ));
    let suggestions_rate_limiter = Arc::new(
        kinet_api::tickets::suggestions::SuggestionsRateLimiter::new(
            config.suggestions_max_per_tenant_per_minute,
        ),
    );
    let app = build_router(AppState {
        pool,
        config,
        jwt,
        decision: None,
        suggestions_rate_limiter,
        storage: None,
        upload_limiter,
        password_limiter,
        avatar_uploads: Arc::new(kinet_api::users::avatar::AvatarUploadLimiter::default()),
        cipher: Arc::new(kinet_api::crypto::SecretCipher::for_test_ephemeral()),
        email_sender: Arc::new(kinet_api::notifications::smtp::LettreEmailSender),
        captcha_verifier: Arc::new(
            kinet_api::captcha::verify::ReqwestCaptchaVerifier::new()
                .expect("test captcha verifier"),
        ),
    });

    let health_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health_resp.status(), StatusCode::OK);
    let health_bytes = health_resp.into_body().collect().await.unwrap().to_bytes();
    let health_json: Value = serde_json::from_slice(&health_bytes).unwrap();
    assert_eq!(health_json["status"], "ok");

    let ready_resp = app
        .oneshot(
            Request::builder()
                .uri("/readyz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ready_resp.status(), StatusCode::OK);
    let ready_bytes = ready_resp.into_body().collect().await.unwrap().to_bytes();
    let ready_json: Value = serde_json::from_slice(&ready_bytes).unwrap();
    assert_eq!(ready_json["status"], "ready");
}

#[test]
fn config_from_lookup_parses_defaults_and_rejects_invalid_values() {
    let empty: HashMap<&str, &str> = HashMap::new();
    let missing = Config::from_lookup(|k| empty.get(k).map(|v| (*v).to_string()));
    assert!(matches!(
        missing,
        Err(ConfigError::MissingEnv("DATABASE_URL"))
    ));

    let valid = HashMap::from([
        (
            "DATABASE_URL",
            "postgres://kinet:kinet@localhost:5432/kinet",
        ),
        (
            "CORS_ALLOWED_ORIGINS",
            "http://localhost:5173, https://kinet.local",
        ),
    ]);
    let cfg = Config::from_lookup(|k| valid.get(k).map(|v| (*v).to_string())).unwrap();
    assert_eq!(
        cfg.database_url,
        "postgres://kinet:kinet@localhost:5432/kinet"
    );
    assert_eq!(cfg.host, "0.0.0.0");
    assert_eq!(cfg.port, 8080);
    assert_eq!(cfg.archive_after_days, 90);
    assert_eq!(cfg.jwt_access_ttl_secs, 900);
    assert_eq!(
        cfg.cors_allowed_origins,
        vec![
            "http://localhost:5173".to_string(),
            "https://kinet.local".to_string()
        ]
    );

    let bad_port = HashMap::from([
        (
            "DATABASE_URL",
            "postgres://kinet:kinet@localhost:5432/kinet",
        ),
        ("PORT", "not-a-number"),
    ]);
    let invalid = Config::from_lookup(|k| bad_port.get(k).map(|v| (*v).to_string()));
    assert!(matches!(
        invalid,
        Err(ConfigError::InvalidValue { name: "PORT", .. })
    ));
}

#[test]
fn config_from_lookup_rejects_wildcard_and_invalid_cors_origins() {
    let wildcard = HashMap::from([
        (
            "DATABASE_URL",
            "postgres://kinet:kinet@localhost:5432/kinet",
        ),
        ("CORS_ALLOWED_ORIGINS", "http://localhost:5173, *"),
    ]);
    let err = Config::from_lookup(|k| wildcard.get(k).map(|v| (*v).to_string())).unwrap_err();
    assert!(matches!(
        err,
        ConfigError::InvalidValue {
            name: "CORS_ALLOWED_ORIGINS",
            ..
        }
    ));

    let invalid_header = HashMap::from([
        (
            "DATABASE_URL",
            "postgres://kinet:kinet@localhost:5432/kinet",
        ),
        (
            "CORS_ALLOWED_ORIGINS",
            "https://valid.local,https://bad\norigin",
        ),
    ]);
    let err = Config::from_lookup(|k| invalid_header.get(k).map(|v| (*v).to_string())).unwrap_err();
    assert!(matches!(
        err,
        ConfigError::InvalidValue {
            name: "CORS_ALLOWED_ORIGINS",
            ..
        }
    ));
}

#[sqlx::test(migrations = "./migrations")]
async fn cors_preflight_allows_configured_origin_methods_and_headers(pool: sqlx::PgPool) {
    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.cors_allowed_origins = vec!["http://localhost:5173".to_string()];
    let jwt = Arc::new(
        JwtService::generate_ephemeral(config.jwt_issuer.clone(), config.jwt_access_ttl_secs)
            .unwrap(),
    );
    let upload_limiter =
        Arc::new(kinet_api::attachments::UploadConcurrencyLimiter::from_config(&config));
    let password_limiter = Arc::new(kinet_api::auth::password::PasswordHashLimiter::new(
        config.password_hash_max_concurrent,
        std::time::Duration::from_millis(config.password_hash_acquire_timeout_ms),
    ));
    let suggestions_rate_limiter = Arc::new(
        kinet_api::tickets::suggestions::SuggestionsRateLimiter::new(
            config.suggestions_max_per_tenant_per_minute,
        ),
    );
    let app = build_router(AppState {
        pool,
        config: Arc::new(config),
        jwt,
        decision: None,
        suggestions_rate_limiter,
        storage: None,
        upload_limiter,
        password_limiter,
        avatar_uploads: Arc::new(kinet_api::users::avatar::AvatarUploadLimiter::default()),
        cipher: Arc::new(kinet_api::crypto::SecretCipher::for_test_ephemeral()),
        email_sender: Arc::new(kinet_api::notifications::smtp::LettreEmailSender),
        captcha_verifier: Arc::new(
            kinet_api::captcha::verify::ReqwestCaptchaVerifier::new()
                .expect("test captcha verifier"),
        ),
    });

    let preflight = app
        .clone()
        .oneshot(
            Request::builder()
                .method("OPTIONS")
                .uri("/healthz")
                .header(header::ORIGIN, "http://localhost:5173")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "PATCH")
                .header(
                    header::ACCESS_CONTROL_REQUEST_HEADERS,
                    "authorization, content-type",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(preflight.status(), StatusCode::OK);
    let headers = preflight.headers();
    assert_eq!(
        headers
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok()),
        Some("http://localhost:5173")
    );
    assert_eq!(
        headers
            .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .and_then(|v| v.to_str().ok()),
        Some("true")
    );

    let allow_methods = headers
        .get(header::ACCESS_CONTROL_ALLOW_METHODS)
        .and_then(|v| v.to_str().ok())
        .expect("missing Access-Control-Allow-Methods header");
    for method in ["GET", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
        assert!(
            allow_methods.contains(method),
            "expected {method} in Access-Control-Allow-Methods, got {allow_methods:?}"
        );
    }

    let allow_headers = headers
        .get(header::ACCESS_CONTROL_ALLOW_HEADERS)
        .and_then(|v| v.to_str().ok())
        .expect("missing Access-Control-Allow-Headers header")
        .to_ascii_lowercase();
    for hdr in ["authorization", "content-type", "accept"] {
        assert!(
            allow_headers.contains(hdr),
            "expected {hdr} in Access-Control-Allow-Headers, got {allow_headers:?}"
        );
    }

    let disallowed = app
        .oneshot(
            Request::builder()
                .method("OPTIONS")
                .uri("/healthz")
                .header(header::ORIGIN, "https://evil.example")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        disallowed
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_none(),
        "disallowed origin must not receive Access-Control-Allow-Origin"
    );
}

#[tokio::test]
async fn api_error_maps_variants_to_expected_http_responses() {
    async fn body_json(err: ApiError) -> (StatusCode, Value) {
        let (status, _, error) = common::read_response_json(err.into_response()).await;
        (status, error)
    }

    let (status, body) = body_json(ApiError::Unauthorized).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["code"], "unauthorized");

    let (status, body) = body_json(ApiError::Forbidden).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "forbidden");

    let (status, body) = body_json(ApiError::NotFound).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "not_found");

    let (status, body) = body_json(ApiError::Validation("bad status".into())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "validation_error");
    assert_eq!(body["message"], "bad status");

    let (status, body) = body_json(ApiError::MethodNotAllowed("cannot delete ticket".into())).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(body["code"], "method_not_allowed");

    let (status, body) = body_json(ApiError::Conflict {
        fields: vec![FieldConflict {
            field: "details.severity".into(),
            server_value: json!("sev1"),
            client_value: json!("sev3"),
        }],
    })
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "conflict");
    assert_eq!(body["details"]["conflicts"][0]["field"], "details.severity");
    assert_eq!(body["details"]["conflicts"][0]["server_value"], "sev1");
    assert_eq!(body["details"]["conflicts"][0]["client_value"], "sev3");

    let (status, body) = body_json(ApiError::Internal(anyhow::anyhow!("secret db failure"))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body["code"], "internal_error");
    assert!(!body.to_string().contains("secret db failure"));

    let (status, headers, body) = common::read_response_json(
        ApiError::TooManyRequestsWithRetry {
            message: "slow down".into(),
            retry_after_secs: 42,
        }
        .into_response(),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["code"], "too_many_requests");
    assert_eq!(
        headers
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("42")
    );

    let (status, headers, body) = common::read_response_json(
        ApiError::ServiceUnavailableWithRetry {
            message: "busy".into(),
            retry_after_secs: 3,
        }
        .into_response(),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["code"], "service_unavailable");
    assert_eq!(
        headers
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("3")
    );
}
