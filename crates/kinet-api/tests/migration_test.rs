use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::IntoResponse;
use http_body_util::BodyExt;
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
        "refresh_tokens",
        "ticket_audit_logs",
        "ticket_comments",
        "ticket_links",
        "tickets",
        "user_credentials",
        "user_identities",
        "users",
    ] {
        assert!(
            tables.contains(&expected.to_string()),
            "missing table {expected}; found: {tables:?}"
        );
    }

    let sequences: Vec<String> = sqlx::query_scalar(
        "SELECT sequencename FROM pg_sequences WHERE schemaname = 'public' ORDER BY sequencename",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    for expected in [
        "ticket_seq_change_request",
        "ticket_seq_incident",
        "ticket_seq_inquiry",
        "ticket_seq_problem",
        "ticket_seq_release",
        "ticket_seq_request",
    ] {
        assert!(
            sequences.contains(&expected.to_string()),
            "missing sequence {expected}; found: {sequences:?}"
        );
    }

    let has_trgm: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'pg_trgm')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(has_trgm, "expected pg_trgm extension to be enabled");

    // Verify CHECK constraint: requester_id IS NOT NULL OR requester_email IS NOT NULL
    let err = sqlx::query(
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, status, created_at, updated_at)
         VALUES (gen_random_uuid(), 'INC-1', 'incident', 't', 'new', now(), now())",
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
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, status, requester_email)
         VALUES ($1, 'INQ-1', 'inquiry', 'Shadow inquiry', 'new', 'alice@example.com')",
    )
    .bind(shadow_ticket_id)
    .execute(&pool)
    .await
    .unwrap();

    // Verify self-link check constraint on ticket_links
    let user_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, display_name, email, role)
         VALUES ($1, 'Ops User', 'ops@example.com', 'operator')",
    )
    .bind(user_id)
    .execute(&pool)
    .await
    .unwrap();

    let self_link_err = sqlx::query(
        "INSERT INTO ticket_links (id, source_ticket_id, target_ticket_id, link_type, created_by)
         VALUES ($1, $2, $2, 'related_to', $3)",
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
    let config = Arc::new(Config::for_test("postgres://kinet:kinet@localhost:5432/kinet"));
    let app = build_router(AppState { pool, config });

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
    assert!(matches!(missing, Err(ConfigError::MissingEnv("DATABASE_URL"))));

    let valid = HashMap::from([
        ("DATABASE_URL", "postgres://kinet:kinet@localhost:5432/kinet"),
        ("CORS_ALLOWED_ORIGINS", "http://localhost:5173, https://kinet.local"),
    ]);
    let cfg = Config::from_lookup(|k| valid.get(k).map(|v| (*v).to_string())).unwrap();
    assert_eq!(cfg.database_url, "postgres://kinet:kinet@localhost:5432/kinet");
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
        ("DATABASE_URL", "postgres://kinet:kinet@localhost:5432/kinet"),
        ("PORT", "not-a-number"),
    ]);
    let invalid = Config::from_lookup(|k| bad_port.get(k).map(|v| (*v).to_string()));
    assert!(matches!(
        invalid,
        Err(ConfigError::InvalidValue { name: "PORT", .. })
    ));
}

#[tokio::test]
async fn api_error_maps_variants_to_expected_http_responses() {
    async fn body_json(err: ApiError) -> (StatusCode, Value) {
        let resp = err.into_response();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let val: Value = serde_json::from_slice(&bytes).unwrap();
        (status, val)
    }

    let (status, body) = body_json(ApiError::Unauthorized).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], "unauthorized");

    let (status, body) = body_json(ApiError::Forbidden).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden");

    let (status, body) = body_json(ApiError::NotFound).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"], "not_found");

    let (status, body) = body_json(ApiError::Validation("bad status".into())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "validation_error");
    assert_eq!(body["message"], "bad status");

    let (status, body) = body_json(ApiError::MethodNotAllowed("cannot delete ticket".into())).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(body["error"], "method_not_allowed");

    let (status, body) = body_json(ApiError::Conflict {
        fields: vec![FieldConflict {
            field: "details.severity".into(),
            server_value: json!("sev1"),
            client_value: json!("sev3"),
        }],
    })
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "conflict");
    assert_eq!(body["conflicts"][0]["field"], "details.severity");
    assert_eq!(body["conflicts"][0]["server_value"], "sev1");
    assert_eq!(body["conflicts"][0]["client_value"], "sev3");

    let (status, body) = body_json(ApiError::Internal(anyhow::anyhow!("secret db failure"))).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body["error"], "internal_error");
    assert!(!body.to_string().contains("secret db failure"));
}
