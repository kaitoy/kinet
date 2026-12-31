mod common;

use axum::http::{Method, StatusCode};
use chrono::{DateTime, Duration, Utc};
use kinet_api::auth::Role;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

async fn insert_test_ticket(
    pool: &PgPool,
    ticket_key: &str,
    requester_id: Uuid,
    title: &str,
) -> Uuid {
    let ticket_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tickets (
             id, ticket_key, ticket_type, title, description, status, priority,
             requester_id, requester_email, requester_name, details, version, is_archived, tenant_id
         )
         VALUES ($1, $2, 'incident', $3, '', 'new', 'medium', $4, 'req@example.com', 'Req', '{}'::jsonb, 1, FALSE, '01950000-0000-7000-8000-000000000001')",
    )
    .bind(ticket_id)
    .bind(ticket_key)
    .bind(title)
    .bind(requester_id)
    .execute(pool)
    .await
    .expect("insert test ticket");
    ticket_id
}

#[allow(clippy::too_many_arguments)]
async fn insert_notification(
    pool: &PgPool,
    id: Uuid,
    user_id: Uuid,
    ticket_id: Uuid,
    actor_id: Option<Uuid>,
    notification_type: &str,
    title: &str,
    body: Option<&str>,
    read: bool,
    created_at: DateTime<Utc>,
) {
    sqlx::query(
        "INSERT INTO notifications (
             id, user_id, ticket_id, actor_id, notification_type,
             title, body, payload, read, created_at, tenant_id
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, '01950000-0000-7000-8000-000000000001')",
    )
    .bind(id)
    .bind(user_id)
    .bind(ticket_id)
    .bind(actor_id)
    .bind(notification_type)
    .bind(title)
    .bind(body)
    .bind(json!({
        "ticket_key": "INC-1",
        "ticket_type": "incident",
        "ticket_title": title,
    }))
    .bind(read)
    .bind(created_at)
    .execute(pool)
    .await
    .expect("insert test notification");
}

#[sqlx::test(migrations = "./migrations")]
async fn unauthenticated_requests_return_401(pool: PgPool) {
    let (app, _) = common::test_app(pool);
    let random_id = Uuid::now_v7();

    let cases = [
        (Method::GET, "/api/v1/notifications".to_string(), None),
        (
            Method::POST,
            "/api/v1/notifications/read-all".to_string(),
            None,
        ),
        (
            Method::PATCH,
            format!("/api/v1/notifications/{random_id}"),
            Some(json!({ "read": true })),
        ),
        (
            Method::DELETE,
            format!("/api/v1/notifications/{random_id}"),
            None,
        ),
    ];

    for (method, uri, body) in cases {
        let resp = common::send_request(&app, method.clone(), &uri, body.clone(), None, None).await;
        let (status, _, _) = common::read_response_json(resp).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "missing token for {method} {uri}"
        );

        let resp_invalid = common::send_request(
            &app,
            method.clone(),
            &uri,
            body,
            Some("Bearer invalid.jwt.token"),
            None,
        )
        .await;
        let (status_invalid, _, _) = common::read_response_json(resp_invalid).await;
        assert_eq!(
            status_invalid,
            StatusCode::UNAUTHORIZED,
            "invalid token for {method} {uri}"
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn list_notifications_scoping_defaults_and_unread_count(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let admin_id = common::create_local_user(
        &pool,
        "admin@example.com",
        "Admin User",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    let op_id = common::create_local_user(
        &pool,
        "op@example.com",
        "Operator User",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req@example.com",
        "Requester User",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;

    let ticket_id = insert_test_ticket(&pool, "INC-10", req_id, "Network outage").await;

    let t0 = DateTime::parse_from_rfc3339("2026-06-01T10:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let t1 = t0 + Duration::minutes(1);

    // Operator has 3 unread notifications (two sharing identical created_at to test -id tie-breaker)
    // plus 1 read notification.
    let id_low = Uuid::parse_str("018f0000-0000-7000-8000-000000000001").unwrap();
    let id_high = Uuid::parse_str("018f0000-0000-7000-8000-000000000002").unwrap();
    let id_older = Uuid::parse_str("018f0000-0000-7000-8000-000000000003").unwrap();
    let id_read = Uuid::parse_str("018f0000-0000-7000-8000-000000000004").unwrap();

    insert_notification(
        &pool,
        id_low,
        op_id,
        ticket_id,
        Some(admin_id),
        "ticket_assigned",
        "Same timestamp low id",
        Some("Body low"),
        false,
        t1,
    )
    .await;
    insert_notification(
        &pool,
        id_high,
        op_id,
        ticket_id,
        Some(admin_id),
        "ticket_assigned",
        "Same timestamp high id",
        Some("Body high"),
        false,
        t1,
    )
    .await;
    insert_notification(
        &pool,
        id_older,
        op_id,
        ticket_id,
        Some(admin_id),
        "ticket_status_changed",
        "Older unread",
        None,
        false,
        t0,
    )
    .await;
    insert_notification(
        &pool,
        id_read,
        op_id,
        ticket_id,
        Some(admin_id),
        "ticket_group_assigned",
        "Oldest read",
        Some("Already read"),
        true,
        t0 - Duration::minutes(1),
    )
    .await;

    // Admin and requester each have 1 notification of their own.
    let admin_notif = Uuid::now_v7();
    insert_notification(
        &pool,
        admin_notif,
        admin_id,
        ticket_id,
        Some(op_id),
        "ticket_assigned",
        "Admin notification",
        None,
        false,
        t1,
    )
    .await;
    let req_notif = Uuid::now_v7();
    insert_notification(
        &pool,
        req_notif,
        req_id,
        ticket_id,
        Some(op_id),
        "ticket_status_changed",
        "Requester notification",
        None,
        false,
        t1,
    )
    .await;

    // Operator default GET: ordered by -created_at, -id; limit=20, offset=0.
    let op_auth = common::bearer_for(&state, op_id, Role::Operator);
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications",
        None,
        Some(&op_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "op list: {body}");
    assert_eq!(body["limit"], 20);
    assert_eq!(body["offset"], 0);
    assert_eq!(body["total"], 4);
    assert_eq!(body["unread_count"], 3);
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    assert_eq!(items[0]["id"], id_high.to_string());
    assert_eq!(items[1]["id"], id_low.to_string());
    assert_eq!(items[2]["id"], id_older.to_string());
    assert_eq!(items[3]["id"], id_read.to_string());
    assert_eq!(items[0]["path"], format!("/ops/tickets/{ticket_id}"));

    // Pagination smaller than unread count still reports full unread_count and total.
    let resp_paged = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications?limit=1&offset=1",
        None,
        Some(&op_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp_paged).await;
    assert_eq!(status, StatusCode::OK, "op paged: {body}");
    assert_eq!(body["limit"], 1);
    assert_eq!(body["offset"], 1);
    assert_eq!(body["total"], 4);
    assert_eq!(body["unread_count"], 3);
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
    assert_eq!(body["items"][0]["id"], id_low.to_string());

    // Filtering q=read:eq:true narrows items/total, but unread_count remains independent of q.
    let resp_read_only = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications?q=read:eq:true",
        None,
        Some(&op_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp_read_only).await;
    assert_eq!(status, StatusCode::OK, "op read filter: {body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["unread_count"], 3);
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
    assert_eq!(body["items"][0]["id"], id_read.to_string());

    // Admin and requester see only their own notifications.
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);
    let resp_admin = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp_admin).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 1);
    assert_eq!(body["unread_count"], 1);
    assert_eq!(body["items"][0]["id"], admin_notif.to_string());

    let req_auth = common::bearer_for(&state, req_id, Role::Requester);
    let resp_req = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications",
        None,
        Some(&req_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp_req).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 1);
    assert_eq!(body["unread_count"], 1);
    assert_eq!(body["items"][0]["id"], req_notif.to_string());
    assert_eq!(
        body["items"][0]["path"],
        format!("/portal/tickets/{ticket_id}")
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn list_notifications_filters_sorting_and_validation(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let user_id = common::create_local_user(
        &pool,
        "filter-op@example.com",
        "Filter Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let auth = common::bearer_for(&state, user_id, Role::Operator);

    let ticket_a = insert_test_ticket(&pool, "INC-101", user_id, "Alpha").await;
    let ticket_b = insert_test_ticket(&pool, "INC-102", user_id, "Beta").await;

    let t1 = DateTime::parse_from_rfc3339("2026-06-01T10:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let t2 = DateTime::parse_from_rfc3339("2026-06-01T11:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let t3 = DateTime::parse_from_rfc3339("2026-06-01T12:00:00Z")
        .unwrap()
        .with_timezone(&Utc);

    let n1 = Uuid::parse_str("018f1000-0000-7000-8000-000000000001").unwrap();
    let n2 = Uuid::parse_str("018f1000-0000-7000-8000-000000000002").unwrap();
    let n3 = Uuid::parse_str("018f1000-0000-7000-8000-000000000003").unwrap();

    insert_notification(
        &pool,
        n1,
        user_id,
        ticket_a,
        None,
        "ticket_assigned",
        "Beta 100% cpu_spike alert",
        None,
        false,
        t1,
    )
    .await;
    insert_notification(
        &pool,
        n2,
        user_id,
        ticket_b,
        None,
        "ticket_group_assigned",
        "Gamma 1000 cpuxspike alert",
        None,
        true,
        t2,
    )
    .await;
    insert_notification(
        &pool,
        n3,
        user_id,
        ticket_b,
        None,
        "ticket_status_changed",
        "Alpha status update",
        None,
        false,
        t3,
    )
    .await;

    let query_ids = |body: &Value| -> Vec<String> {
        body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_string())
            .collect()
    };

    // q=read:eq:false
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications?q=read:eq:false",
        None,
        Some(&auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(query_ids(&body), vec![n3.to_string(), n1.to_string()]);

    // q=read:eq:TRUE (case-insensitive)
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications?q=read:eq:TRUE",
        None,
        Some(&auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(query_ids(&body), vec![n2.to_string()]);

    // q=notification_type:eq:... and camelCase notificationType
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications?q=notificationType:eq:ticket_group_assigned",
        None,
        Some(&auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(query_ids(&body), vec![n2.to_string()]);

    // q=notification_type:in:ticket_assigned,ticket_status_changed
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications?q=notification_type:in:ticket_assigned,ticket_status_changed",
        None,
        Some(&auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(query_ids(&body), vec![n3.to_string(), n1.to_string()]);

    // q=title:like:... must escape % and _ literally
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications?q=title:like:100%25%20cpu_spike",
        None,
        Some(&auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        query_ids(&body),
        vec![n1.to_string()],
        "ILIKE must escape % and _ literally so n2 does not match"
    );

    // q=ticket_id:eq:... and camelCase ticketId
    let resp = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/notifications?q=ticketId:eq:{ticket_a}"),
        None,
        Some(&auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(query_ids(&body), vec![n1.to_string()]);

    // q=created_at:gte:... and camelCase createdAt
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications?q=createdAt:gte:2026-06-01T11:00:00Z",
        None,
        Some(&auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(query_ids(&body), vec![n3.to_string(), n2.to_string()]);

    // s=title,-createdAt (ascending title, then descending created_at)
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications?s=title,-createdAt",
        None,
        Some(&auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    // "Alpha ..." < "Beta ..." < "Gamma ..."
    assert_eq!(
        query_ids(&body),
        vec![n3.to_string(), n1.to_string(), n2.to_string()]
    );

    // s=read,-created_at verifies secondary descending sort on equal primary key
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications?s=read,-created_at",
        None,
        Some(&auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        query_ids(&body),
        vec![n3.to_string(), n1.to_string(), n2.to_string()]
    );

    // Validation errors -> 400 Bad Request
    let invalid_queries = [
        "/api/v1/notifications?unknown_param=1",
        "/api/v1/notifications?field=status",
        "/api/v1/notifications?q=unknown_col:eq:foo",
        "/api/v1/notifications?s=unknown_col",
        "/api/v1/notifications?q=read:like:true",
        "/api/v1/notifications?q=id:gt:018f1000-0000-7000-8000-000000000001",
        "/api/v1/notifications?q=title:in:a,b",
        "/api/v1/notifications?q=created_at:like:2026",
        "/api/v1/notifications?q=read:eq:yes",
        "/api/v1/notifications?q=ticket_id:eq:not-a-uuid",
        "/api/v1/notifications?q=notification_type:eq:not_a_type",
        "/api/v1/notifications?q=created_at:gte:not-a-timestamp",
        "/api/v1/notifications?limit=0",
        "/api/v1/notifications?offset=-1",
    ];

    for uri in invalid_queries {
        let resp = common::send_request(&app, Method::GET, uri, None, Some(&auth), None).await;
        let (status, _, body) = common::read_response_json(resp).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "expected 400 for {uri}, got {status}: {body}"
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn patch_notification_updates_read_state_and_enforces_ownership(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let alice_id = common::create_local_user(
        &pool,
        "alice@example.com",
        "Alice Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let bob_id = common::create_local_user(
        &pool,
        "bob@example.com",
        "Bob Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_test_ticket(&pool, "INC-201", alice_id, "Patch test").await;

    let notif_id = Uuid::now_v7();
    insert_notification(
        &pool,
        notif_id,
        alice_id,
        ticket_id,
        Some(bob_id),
        "ticket_assigned",
        "INC-201 assigned to you",
        Some("Patch test"),
        false,
        Utc::now(),
    )
    .await;

    let alice_auth = common::bearer_for(&state, alice_id, Role::Operator);
    let bob_auth = common::bearer_for(&state, bob_id, Role::Operator);

    // Mark unread -> read
    let resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/notifications/{notif_id}"),
        Some(json!({ "read": true })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "mark read: {body}");
    assert_eq!(body["id"], notif_id.to_string());
    assert_eq!(body["read"], true);

    // Mark read -> unread
    let resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/notifications/{notif_id}"),
        Some(json!({ "read": false })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "mark unread: {body}");
    assert_eq!(body["id"], notif_id.to_string());
    assert_eq!(body["read"], false);

    // Bob cannot patch Alice's notification -> 404
    let resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/notifications/{notif_id}"),
        Some(json!({ "read": true })),
        Some(&bob_auth),
        None,
    )
    .await;
    let (status, _, _) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Non-existent UUID -> 404
    let missing_id = Uuid::now_v7();
    let resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/notifications/{missing_id}"),
        Some(json!({ "read": true })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (status, _, _) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn mark_all_read_updates_only_caller_unread_notifications(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let alice_id = common::create_local_user(
        &pool,
        "alice-all@example.com",
        "Alice Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let bob_id = common::create_local_user(
        &pool,
        "bob-all@example.com",
        "Bob Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_test_ticket(&pool, "INC-301", alice_id, "Read all test").await;
    let now = Utc::now();

    // Alice: 2 unread + 1 already read
    insert_notification(
        &pool,
        Uuid::now_v7(),
        alice_id,
        ticket_id,
        None,
        "ticket_assigned",
        "Unread 1",
        None,
        false,
        now,
    )
    .await;
    insert_notification(
        &pool,
        Uuid::now_v7(),
        alice_id,
        ticket_id,
        None,
        "ticket_status_changed",
        "Unread 2",
        None,
        false,
        now,
    )
    .await;
    insert_notification(
        &pool,
        Uuid::now_v7(),
        alice_id,
        ticket_id,
        None,
        "ticket_group_assigned",
        "Already read",
        None,
        true,
        now,
    )
    .await;

    // Bob: 2 unread
    insert_notification(
        &pool,
        Uuid::now_v7(),
        bob_id,
        ticket_id,
        None,
        "ticket_assigned",
        "Bob unread 1",
        None,
        false,
        now,
    )
    .await;
    insert_notification(
        &pool,
        Uuid::now_v7(),
        bob_id,
        ticket_id,
        None,
        "ticket_assigned",
        "Bob unread 2",
        None,
        false,
        now,
    )
    .await;

    let alice_auth = common::bearer_for(&state, alice_id, Role::Operator);
    let bob_auth = common::bearer_for(&state, bob_id, Role::Operator);

    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/notifications/read-all",
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "read-all: {body}");
    assert_eq!(body["updated_count"], 2);

    // Idempotent second call returns 0
    let resp_second = common::send_request(
        &app,
        Method::POST,
        "/api/v1/notifications/read-all",
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp_second).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["updated_count"], 0);

    // Alice unread_count is 0, Bob unread_count is still 2
    let resp_alice = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications",
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    let (_, _, alice_body) = common::read_response_json(resp_alice).await;
    assert_eq!(alice_body["unread_count"], 0);

    let resp_bob = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications",
        None,
        Some(&bob_auth),
        None,
    )
    .await;
    let (_, _, bob_body) = common::read_response_json(resp_bob).await;
    assert_eq!(bob_body["unread_count"], 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn delete_notification_removes_caller_row_and_enforces_ownership(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let alice_id = common::create_local_user(
        &pool,
        "alice-del@example.com",
        "Alice Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let bob_id = common::create_local_user(
        &pool,
        "bob-del@example.com",
        "Bob Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_test_ticket(&pool, "INC-401", alice_id, "Delete test").await;

    let alice_notif = Uuid::now_v7();
    insert_notification(
        &pool,
        alice_notif,
        alice_id,
        ticket_id,
        None,
        "ticket_assigned",
        "Alice delete me",
        None,
        false,
        Utc::now(),
    )
    .await;

    let alice_auth = common::bearer_for(&state, alice_id, Role::Operator);
    let bob_auth = common::bearer_for(&state, bob_id, Role::Operator);

    // Bob cannot delete Alice's notification -> 404
    let resp = common::send_request(
        &app,
        Method::DELETE,
        &format!("/api/v1/notifications/{alice_notif}"),
        None,
        Some(&bob_auth),
        None,
    )
    .await;
    let (status, _, _) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Non-existent UUID -> 404
    let missing_id = Uuid::now_v7();
    let resp = common::send_request(
        &app,
        Method::DELETE,
        &format!("/api/v1/notifications/{missing_id}"),
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    let (status, _, _) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Alice deletes her notification -> 204 No Content
    let resp = common::send_request(
        &app,
        Method::DELETE,
        &format!("/api/v1/notifications/{alice_notif}"),
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(body.is_null());

    // Subsequent GET omits the deleted notification
    let resp_list = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications",
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    let (status, _, list_body) = common::read_response_json(resp_list).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list_body["total"], 0);
    assert_eq!(list_body["unread_count"], 0);
    assert!(list_body["items"].as_array().unwrap().is_empty());

    // Deleting again returns 404
    let resp_again = common::send_request(
        &app,
        Method::DELETE,
        &format!("/api/v1/notifications/{alice_notif}"),
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    let (status, _, _) = common::read_response_json(resp_again).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
