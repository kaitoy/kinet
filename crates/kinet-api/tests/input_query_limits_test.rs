mod common;

use std::sync::{Arc, Mutex};

use axum::http::{Method, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use kinet_api::auth::{Role, DEFAULT_TENANT_ID};
use kinet_api::config::{
    build_pg_connect_options, Config, DecisionApiConfig, DecisionApiProvider, DecisionContextField,
};
use kinet_api::domain::{
    MAX_COMMENT_BODY_CHARS, MAX_DETAILS_JSON_BYTES, MAX_DETAIL_TEXTAREA_CHARS,
    MAX_DETAIL_TEXT_CHARS, MAX_TICKET_DESCRIPTION_CHARS, MAX_TICKET_TITLE_CHARS,
};
use kinet_api::error::ApiError;
use kinet_api::query::{MAX_LIKE_PATTERN_CHARS, MAX_QUERY_FILTERS, MAX_SORT_TERMS};
use kinet_api::retention::run_retention_sweep;
use kinet_api::tickets::{MAX_AUDIT_DIFF_TEXT_CHARS, TICKET_LIST_DESCRIPTION_EXCERPT_CHARS};
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;
use uuid::Uuid;

#[sqlx::test(migrations = "./migrations")]
async fn text_length_limits_enforced_on_portal_sync_and_db_constraints(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = common::create_local_user(
        &pool,
        "ops-len@example.com",
        "Ops Len",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req-len@example.com",
        "Req Len",
        "ReqPassword123!",
        Role::Requester,
        true,
    )
    .await;
    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);
    let req_auth = common::bearer_for(&state, req_id, Role::Requester);

    // 1. Portal ticket creation rejects oversized title, description, and detail text.
    for payload in [
        json!({
            "ticket_type": "inquiry",
            "title": "a".repeat(MAX_TICKET_TITLE_CHARS + 1),
            "description": "ok"
        }),
        json!({
            "ticket_type": "inquiry",
            "title": "ok",
            "description": "b".repeat(MAX_TICKET_DESCRIPTION_CHARS + 1)
        }),
        json!({
            "ticket_type": "inquiry",
            "title": "ok",
            "details": { "category": "c".repeat(MAX_DETAIL_TEXT_CHARS + 1) }
        }),
    ] {
        let resp = common::send_request(
            &app,
            Method::POST,
            "/api/v1/portal/tickets",
            Some(payload),
            Some(&req_auth),
            None,
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    // Exact boundary lengths succeed on portal ticket creation.
    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({
            "ticket_type": "inquiry",
            "title": "あ".repeat(MAX_TICKET_TITLE_CHARS),
            "description": "d".repeat(MAX_TICKET_DESCRIPTION_CHARS),
            "details": { "category": "c".repeat(MAX_DETAIL_TEXT_CHARS) }
        })),
        Some(&req_auth),
        None,
    )
    .await;
    let (status, _, created_portal) = common::read_response_json(resp).await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "boundary portal create: {created_portal}"
    );
    let portal_ticket_id = Uuid::parse_str(created_portal["id"].as_str().unwrap()).unwrap();

    // 2. Portal comment rejects oversized body and accepts exact boundary.
    let bad_comment = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{portal_ticket_id}/comments"),
        Some(json!({ "body": "m".repeat(MAX_COMMENT_BODY_CHARS + 1) })),
        Some(&req_auth),
        None,
    )
    .await;
    assert_eq!(bad_comment.status(), StatusCode::BAD_REQUEST);

    let ok_comment = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{portal_ticket_id}/comments"),
        Some(json!({ "body": "m".repeat(MAX_COMMENT_BODY_CHARS) })),
        Some(&req_auth),
        None,
    )
    .await;
    assert_eq!(ok_comment.status(), StatusCode::CREATED);

    // 3. Sync PUT / PATCH rejects oversized title, description, textarea detail, and comment body.
    let valid_ticket_id = Uuid::now_v7();
    let put_ok = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PUT",
                "table": "tickets",
                "id": valid_ticket_id,
                "data": {
                    "ticket_type": "change_request",
                    "title": "Change window",
                    "description": "initial",
                    "requester_id": req_id,
                    "details": { "rollback_plan": "r".repeat(MAX_DETAIL_TEXTAREA_CHARS) }
                }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(put_ok.status(), StatusCode::OK);

    for bad_op in [
        json!({
            "op": "PUT",
            "table": "tickets",
            "id": Uuid::now_v7(),
            "data": {
                "ticket_type": "incident",
                "title": "t".repeat(MAX_TICKET_TITLE_CHARS + 1),
                "requester_id": req_id
            }
        }),
        json!({
            "op": "PUT",
            "table": "tickets",
            "id": Uuid::now_v7(),
            "data": {
                "ticket_type": "incident",
                "title": "ok",
                "description": "d".repeat(MAX_TICKET_DESCRIPTION_CHARS + 1),
                "requester_id": req_id
            }
        }),
        json!({
            "op": "PUT",
            "table": "tickets",
            "id": Uuid::now_v7(),
            "data": {
                "ticket_type": "change_request",
                "title": "ok",
                "requester_id": req_id,
                "details": { "rollback_plan": "r".repeat(MAX_DETAIL_TEXTAREA_CHARS + 1) }
            }
        }),
        json!({
            "op": "PATCH",
            "table": "tickets",
            "id": valid_ticket_id,
            "expected_version": 1,
            "data": { "title": "t".repeat(MAX_TICKET_TITLE_CHARS + 1) }
        }),
        json!({
            "op": "PATCH",
            "table": "tickets",
            "id": valid_ticket_id,
            "expected_version": 1,
            "data": { "description": "d".repeat(MAX_TICKET_DESCRIPTION_CHARS + 1) }
        }),
        json!({
            "op": "PUT",
            "table": "ticket_comments",
            "id": Uuid::now_v7(),
            "data": {
                "ticket_id": valid_ticket_id,
                "visibility": "public",
                "body": "c".repeat(MAX_COMMENT_BODY_CHARS + 1)
            }
        }),
    ] {
        let resp = common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(json!({ "ops": [bad_op] })),
            Some(&ops_auth),
            None,
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    // 4. Serialized `details` JSON > 64 KiB is rejected even when individual textarea fields are <= 4,000 chars.
    let admin_id = common::create_local_user(
        &pool,
        "admin-len@example.com",
        "Admin Len",
        "AdminPassword123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);
    let mut big_details = serde_json::Map::new();
    for i in 0..20 {
        let key = format!("notes_field_{i}");
        let r = common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": key,
                "label": format!("Notes {i}"),
                "scope": "incident",
                "field_kind": "textarea"
            })),
            Some(&admin_auth),
            None,
        )
        .await;
        assert_eq!(r.status(), StatusCode::CREATED);
        big_details.insert(key, Value::String("x".repeat(MAX_DETAIL_TEXTAREA_CHARS)));
    }
    assert!(serde_json::to_vec(&big_details).unwrap().len() > MAX_DETAILS_JSON_BYTES);
    let big_details_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PUT",
                "table": "tickets",
                "id": Uuid::now_v7(),
                "data": {
                    "ticket_type": "incident",
                    "title": "Too large details JSON",
                    "requester_id": req_id,
                    "details": Value::Object(big_details)
                }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(big_details_resp.status(), StatusCode::BAD_REQUEST);

    // 5. DB CHECK constraints act as a backstop even for direct SQL writes.
    let title_err = sqlx::query(
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, status, requester_id, tenant_id)
         VALUES ($1, 'INC-9991', 'incident', $2, 'new', $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind("a".repeat(MAX_TICKET_TITLE_CHARS + 1))
    .bind(req_id)
    .bind(DEFAULT_TENANT_ID)
    .execute(&pool)
    .await
    .unwrap_err();
    assert!(
        title_err.to_string().contains("tickets_title_max_length"),
        "expected tickets_title_max_length, got: {title_err}"
    );

    let desc_err = sqlx::query(
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, description, status, requester_id, tenant_id)
         VALUES ($1, 'INC-9992', 'incident', 'ok', $2, 'new', $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind("b".repeat(MAX_TICKET_DESCRIPTION_CHARS + 1))
    .bind(req_id)
    .bind(DEFAULT_TENANT_ID)
    .execute(&pool)
    .await
    .unwrap_err();
    assert!(
        desc_err
            .to_string()
            .contains("tickets_description_max_length"),
        "expected tickets_description_max_length, got: {desc_err}"
    );

    let comment_err = sqlx::query(
        "INSERT INTO ticket_comments (id, ticket_id, author_id, visibility, body, tenant_id)
         VALUES ($1, $2, $3, 'public', $4, $5)",
    )
    .bind(Uuid::now_v7())
    .bind(portal_ticket_id)
    .bind(req_id)
    .bind("c".repeat(MAX_COMMENT_BODY_CHARS + 1))
    .bind(DEFAULT_TENANT_ID)
    .execute(&pool)
    .await
    .unwrap_err();
    assert!(
        comment_err
            .to_string()
            .contains("ticket_comments_body_max_length"),
        "expected ticket_comments_body_max_length, got: {comment_err}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn list_responses_truncate_descriptions_cap_page_size_and_truncate_audit_diffs(
    pool: sqlx::PgPool,
) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = common::create_local_user(
        &pool,
        "ops-list@example.com",
        "Ops List",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req-list@example.com",
        "Req List",
        "ReqPassword123!",
        Role::Requester,
        true,
    )
    .await;
    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);
    let req_auth = common::bearer_for(&state, req_id, Role::Requester);

    let full_desc = "Z".repeat(5_000);
    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({
            "ticket_type": "inquiry",
            "title": "Long description ticket",
            "description": full_desc
        })),
        Some(&req_auth),
        None,
    )
    .await;
    let (status, _, created) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED);
    let ticket_id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();

    // Portal list and operator search return a 300-char excerpt + ellipsis.
    for (uri, auth) in [
        ("/api/v1/portal/tickets", &req_auth),
        ("/api/v1/tickets/search", &ops_auth),
    ] {
        let r = common::send_request(&app, Method::GET, uri, None, Some(auth), None).await;
        let (st, _, page) = common::read_response_json(r).await;
        assert_eq!(st, StatusCode::OK, "list {uri}: {page}");
        let desc = page["items"][0]["description"].as_str().unwrap();
        assert_eq!(
            desc.chars().count(),
            TICKET_LIST_DESCRIPTION_EXCERPT_CHARS + 1
        );
        assert!(desc.ends_with('…'));
    }

    // Detail endpoints keep the full description.
    for (uri, auth) in [
        (format!("/api/v1/portal/tickets/{ticket_id}"), &req_auth),
        (format!("/api/v1/tickets/{ticket_id}"), &ops_auth),
    ] {
        let r = common::send_request(&app, Method::GET, &uri, None, Some(auth), None).await;
        let (st, _, body) = common::read_response_json(r).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(body["ticket"]["description"].as_str().unwrap(), full_desc);
    }

    // Free-text list endpoints cap `limit` at 100.
    for (uri, auth) in [
        ("/api/v1/portal/tickets?limit=101".to_string(), &req_auth),
        (
            format!("/api/v1/portal/tickets/{ticket_id}/comments?limit=101"),
            &req_auth,
        ),
        ("/api/v1/tickets/search?limit=101".to_string(), &ops_auth),
        (
            format!("/api/v1/tickets/{ticket_id}/comments?limit=101"),
            &ops_auth,
        ),
        (
            format!("/api/v1/tickets/{ticket_id}/audit-logs?limit=101"),
            &ops_auth,
        ),
    ] {
        let r = common::send_request(&app, Method::GET, &uri, None, Some(auth), None).await;
        assert_eq!(
            r.status(),
            StatusCode::BAD_REQUEST,
            "expected 400 for {uri}"
        );
    }

    // Audit log diff stores a bounded excerpt rather than the full 5,000-char description.
    let audit_resp = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/tickets/{ticket_id}/audit-logs"),
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (audit_st, _, audit_page) = common::read_response_json(audit_resp).await;
    assert_eq!(audit_st, StatusCode::OK);
    let stored_after = audit_page["items"][0]["diffs"]["description"]["after"]
        .as_str()
        .unwrap();
    assert_eq!(stored_after.chars().count(), MAX_AUDIT_DIFF_TEXT_CHARS + 1);
    assert!(stored_after.ends_with('…'));
}

#[sqlx::test(migrations = "./migrations")]
async fn sync_batch_cap_and_tenant_quotas_enforced(pool: sqlx::PgPool) {
    let mut cfg = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    cfg.sync_max_ops_per_batch = 2;
    cfg.tenant_max_tickets = 2;
    cfg.tenant_max_comments_per_ticket = 2;
    cfg.tenant_max_users = 2;
    let (app, state) = common::test_app_with_config(pool.clone(), cfg);

    let admin_id = common::create_local_user(
        &pool,
        "admin-quota@example.com",
        "Admin Quota",
        "AdminPassword123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    // Tenant user quota: 1 existing admin + 1 new requester = 2 allowed; 3rd user returns 409.
    let u1 = common::send_request(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(json!({
            "display_name": "Req One",
            "email": "req1@example.com",
            "role": "requester",
            "password": "Password123!"
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (u1_st, _, u1_body) = common::read_response_json(u1).await;
    assert_eq!(u1_st, StatusCode::CREATED, "{u1_body}");
    let req_id = Uuid::parse_str(u1_body["id"].as_str().unwrap()).unwrap();
    let req_auth = common::bearer_for(&state, req_id, Role::Requester);

    let u2 = common::send_request(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(json!({
            "display_name": "Ops Blocked",
            "email": "ops-blocked@example.com",
            "role": "operator",
            "password": "Password123!"
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(u2.status(), StatusCode::CONFLICT);

    // Sync batch op cap: 3 ops rejected with 400 when sync_max_ops_per_batch = 2.
    let too_many_ops = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [
                { "op": "PUT", "table": "tickets", "id": Uuid::now_v7(), "data": { "ticket_type": "incident", "title": "t1", "requester_id": req_id } },
                { "op": "PUT", "table": "tickets", "id": Uuid::now_v7(), "data": { "ticket_type": "incident", "title": "t2", "requester_id": req_id } },
                { "op": "PUT", "table": "tickets", "id": Uuid::now_v7(), "data": { "ticket_type": "incident", "title": "t3", "requester_id": req_id } }
            ]
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(too_many_ops.status(), StatusCode::BAD_REQUEST);

    // Tenant ticket quota: 1 portal + 1 sync ticket succeed; 3rd fails with 409 on both portal & sync.
    let p1 = common::send_request(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({ "ticket_type": "inquiry", "title": "Portal 1" })),
        Some(&req_auth),
        None,
    )
    .await;
    let (p1_st, _, p1_body) = common::read_response_json(p1).await;
    assert_eq!(p1_st, StatusCode::CREATED);
    let ticket_id = Uuid::parse_str(p1_body["id"].as_str().unwrap()).unwrap();

    let s2 = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PUT",
                "table": "tickets",
                "id": Uuid::now_v7(),
                "data": { "ticket_type": "incident", "title": "Sync 2", "requester_id": req_id }
            }]
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(s2.status(), StatusCode::OK);

    let p3 = common::send_request(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({ "ticket_type": "inquiry", "title": "Portal 3 blocked" })),
        Some(&req_auth),
        None,
    )
    .await;
    assert_eq!(p3.status(), StatusCode::CONFLICT);

    let s3 = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PUT",
                "table": "tickets",
                "id": Uuid::now_v7(),
                "data": { "ticket_type": "incident", "title": "Sync 3 blocked", "requester_id": req_id }
            }]
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(s3.status(), StatusCode::CONFLICT);

    // Ticket comment quota: 2 comments allowed, 3rd returns 409 on both portal and sync.
    let c1 = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{ticket_id}/comments"),
        Some(json!({ "body": "Comment 1" })),
        Some(&req_auth),
        None,
    )
    .await;
    assert_eq!(c1.status(), StatusCode::CREATED);

    let c2 = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PUT",
                "table": "ticket_comments",
                "id": Uuid::now_v7(),
                "data": { "ticket_id": ticket_id, "visibility": "public", "body": "Comment 2" }
            }]
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(c2.status(), StatusCode::OK);

    let c3_portal = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{ticket_id}/comments"),
        Some(json!({ "body": "Comment 3 blocked" })),
        Some(&req_auth),
        None,
    )
    .await;
    assert_eq!(c3_portal.status(), StatusCode::CONFLICT);

    let c3_sync = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PUT",
                "table": "ticket_comments",
                "id": Uuid::now_v7(),
                "data": { "ticket_id": ticket_id, "visibility": "public", "body": "Comment 3 blocked" }
            }]
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(c3_sync.status(), StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn notification_title_truncation_fanout_cap_and_retention_cleanup(pool: sqlx::PgPool) {
    common::enable_smtp(&pool).await;
    let mut cfg = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    cfg.notification_max_recipients_per_event = 2;
    let (app, state) = common::test_app_with_config(pool.clone(), cfg);

    let actor_id = common::create_local_user(
        &pool,
        "actor@example.com",
        "Actor Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req-fanout@example.com",
        "Requester Fanout",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;
    for i in 0..5 {
        common::create_local_user(
            &pool,
            &format!("op{i}@example.com"),
            &format!("Op {i}"),
            "Password123!",
            Role::Operator,
            true,
        )
        .await;
    }
    let actor_auth = common::bearer_for(&state, actor_id, Role::Operator);

    let long_title = "T".repeat(400);
    let ticket_id = Uuid::now_v7();
    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PUT",
                "table": "tickets",
                "id": ticket_id,
                "data": {
                    "ticket_type": "inquiry",
                    "title": long_title,
                    "requester_id": req_id
                }
            }]
        })),
        Some(&actor_auth),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);

    // At most 2 notifications emitted, and the requester was prioritized before broad fan-out.
    let rows: Vec<(Uuid, Value)> = sqlx::query_as(
        "SELECT user_id, payload FROM notifications WHERE ticket_id = $1 ORDER BY id ASC",
    )
    .bind(ticket_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 2, "expected fan-out cap of 2 notifications");
    assert!(
        rows.iter().any(|(uid, _)| *uid == req_id),
        "requester must be prioritized ahead of broad operator fan-out"
    );
    for (_, payload) in &rows {
        let notif_title = payload["ticket_title"].as_str().unwrap();
        assert_eq!(notif_title.chars().count(), 201);
        assert!(notif_title.ends_with('…'));
    }

    // Outbox email bodies also truncate the title in the summary line (never 400 chars).
    let outbox_bodies: Vec<String> =
        sqlx::query_scalar("SELECT payload->>'body' FROM notification_outbox WHERE ticket_id = $1")
            .bind(ticket_id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(outbox_bodies.len(), 2);
    for body in &outbox_bodies {
        assert!(!body.contains(&long_title));
        assert!(body.contains(&format!("{}…", "T".repeat(120))));
    }

    // Retention cleanup removes aged rows while preserving recent ones.
    let old_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO notifications (id, user_id, ticket_id, actor_id, notification_type, title, body, payload, created_at, tenant_id)
         VALUES ($1, $2, $3, $4, 'ticket_created', 'Old', 'Old', '{}'::jsonb, NOW() - INTERVAL '100 days', $5)",
    )
    .bind(old_id)
    .bind(req_id)
    .bind(ticket_id)
    .bind(actor_id)
    .bind(DEFAULT_TENANT_ID)
    .execute(&pool)
    .await
    .unwrap();

    let stats = run_retention_sweep(&pool, 90).await.unwrap();
    assert!(stats.acquired_lock);
    assert_eq!(stats.deleted_notifications, 1);

    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notifications")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(remaining, 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn query_filter_sort_like_caps_and_statement_timeout_enforced(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = common::create_local_user(
        &pool,
        "ops-q@example.com",
        "Ops Q",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req-q@example.com",
        "Req Q",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;
    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);
    let req_auth = common::bearer_for(&state, req_id, Role::Requester);

    let too_many_q = (0..=MAX_QUERY_FILTERS)
        .map(|i| format!("q=title:like:term{i}"))
        .collect::<Vec<_>>()
        .join("&");
    let too_many_s = format!(
        "s={}",
        (0..=MAX_SORT_TERMS)
            .map(|_| "created_at")
            .collect::<Vec<_>>()
            .join(",")
    );
    let long_like = format!("q=title:like:{}", "a".repeat(MAX_LIKE_PATTERN_CHARS + 1));

    for (base, auth) in [
        ("/api/v1/tickets/search", &ops_auth),
        ("/api/v1/portal/tickets", &req_auth),
    ] {
        for qs in [&too_many_q, &too_many_s, &long_like] {
            let r = common::send_request(
                &app,
                Method::GET,
                &format!("{base}?{qs}"),
                None,
                Some(auth),
                None,
            )
            .await;
            assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{base}?{qs}");
        }
    }

    // Verify statement_timeout applied via build_pg_connect_options cancels long queries (SQLSTATE 57014 -> 504).
    let db_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://kinet:kinet@localhost:5432/kinet".to_string());
    let timeout_pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(build_pg_connect_options(&db_url, 100).unwrap())
        .await
        .unwrap();
    let err = sqlx::query("SELECT pg_sleep(1)")
        .execute(&timeout_pool)
        .await
        .unwrap_err();
    let api_err = ApiError::from(err);
    assert_eq!(
        api_err.into_response().status(),
        StatusCode::GATEWAY_TIMEOUT
    );
    timeout_pool.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn suggestions_query_bounds_candidate_description_and_scan(pool: sqlx::PgPool) {
    let captured_state: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let captured_clone = Arc::clone(&captured_state);
    let mock_router = Router::new().route(
        "/v1/systemone",
        post(move |Json(body): Json<Value>| {
            let slot = Arc::clone(&captured_clone);
            async move {
                *slot.lock().unwrap() = body
                    .get("state")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                Json(json!({ "answers": {} }))
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let mut cfg = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    cfg.decision_api = Some(DecisionApiConfig {
        provider: DecisionApiProvider::Jev,
        endpoint_url: format!("http://{addr}/v1/systemone"),
        api_key: None,
        model: "jev-latest".to_string(),
        timeout_ms: 5_000,
        auth_header: "Authorization".to_string(),
        context_field: DecisionContextField::State,
    });
    let (app, state) = common::test_app_with_config(pool.clone(), cfg);

    let ops_id = common::create_local_user(
        &pool,
        "ops-sugg@example.com",
        "Ops Sugg",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);

    let candidate_id = Uuid::now_v7();
    let tail_marker = "UNIQUE_TAIL_MARKER_PAST_300_CHARS";
    let long_candidate_desc = format!("{} {tail_marker}", "payments outage ".repeat(100));
    sqlx::query(
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, description, status, priority, requester_id, tenant_id)
         VALUES ($1, 'INC-501', 'incident', 'Payments gateway latency', $2, 'new', 'high', $3, $4)",
    )
    .bind(candidate_id)
    .bind(&long_candidate_desc)
    .bind(ops_id)
    .bind(DEFAULT_TENANT_ID)
    .execute(&pool)
    .await
    .unwrap();

    let target_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, description, status, priority, requester_id, tenant_id)
         VALUES ($1, 'INC-502', 'incident', 'Payments gateway latency', 'Investigating timeouts', 'new', 'high', $2, $3)",
    )
    .bind(target_id)
    .bind(ops_id)
    .bind(DEFAULT_TENANT_ID)
    .execute(&pool)
    .await
    .unwrap();

    let resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/tickets/{target_id}/suggestions"),
        Some(json!({
            "ticket_type": "incident",
            "title": "Payments gateway latency",
            "description": "Investigating timeouts"
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let sent_context = captured_state
        .lock()
        .unwrap()
        .clone()
        .expect("Decision API should have been called");
    assert!(sent_context.contains("INC-501"));
    assert!(
        !sent_context.contains(tail_marker),
        "candidate description past 300 chars must not be loaded into suggestion context"
    );

    server.abort();
}

/// PostgreSQL cannot store NUL characters, in text or in JSON.
#[sqlx::test(migrations = "./migrations")]
async fn nul_characters_are_a_validation_error(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = common::create_local_user(
        &pool,
        "ops@example.com",
        "Ops",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let auth = common::bearer_for(&state, ops_id, Role::Operator);
    let tickets = "/api/v1/tickets";
    let body = json!({ "ticket_type": "incident", "title": "Disk full" });
    let (status, ticket) = common::call(&app, Method::POST, tickets, Some(body), &auth).await;
    assert_eq!(status, StatusCode::CREATED, "{ticket}");
    let uri = format!("{tickets}/{}", ticket["id"].as_str().unwrap());

    let upload = json!({ "ops": [{
        "op": "PUT", "table": "tickets", "id": Uuid::now_v7(),
        "data": { "ticket_type": "incident", "title": "a\u{0}b", "requester_id": ops_id },
    }]});
    for (method, uri, body) in [
        (
            Method::POST,
            tickets.to_string(),
            Some(json!({ "ticket_type": "incident", "title": "a\u{0}b" })),
        ),
        (
            Method::PATCH,
            uri.clone(),
            Some(json!({ "details": { "affected_service": "a\u{0}b" } })),
        ),
        (
            Method::POST,
            format!("{uri}/comments"),
            Some(json!({ "body": "a\u{0}b", "visibility": "internal" })),
        ),
        (
            Method::POST,
            "/api/v1/sync/upload".to_string(),
            Some(upload),
        ),
        (
            Method::GET,
            format!("{tickets}/search?q=title:like:a%00b"),
            None,
        ),
    ] {
        let (status, answer) = common::call(&app, method, &uri, body, &auth).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {answer}");
        assert!(answer.to_string().contains("NUL"), "{uri}: {answer}");
    }
}
