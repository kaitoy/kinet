mod common;

use axum::http::{Method, StatusCode};
use kinet_api::auth::Role;
use serde_json::{json, Value};
use uuid::Uuid;

async fn ops_upload(app: &axum::Router, ops_auth: &str, ops: Value) -> (StatusCode, Value) {
    let resp = common::send_request(
        app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({ "ops": ops })),
        Some(ops_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    (status, body)
}

#[sqlx::test(migrations = "./migrations")]
async fn requester_lifecycle_create_reply_auto_resume_and_cancel_new_only(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = common::create_local_user(
        &pool,
        "ops@example.com",
        "Ops Operator",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let alice_id = common::create_local_user(
        &pool,
        "alice@example.com",
        "Alice Requester",
        "AlicePassword123!",
        Role::Requester,
        true,
    )
    .await;

    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);
    let alice_auth = common::bearer_for(&state, alice_id, Role::Requester);

    // 1. Requester submits an inquiry -> 201, INQ-1, status="new", priority="medium", channel="portal"
    let create_inq_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({
            "ticket_type": "inquiry",
            "title": "Cannot connect to corporate VPN",
            "description": "Getting TLS handshake timeout since this morning",
            "details": { "category": "network" }
        })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (create_status, _, inq_body) = common::read_response_json(create_inq_resp).await;
    assert_eq!(create_status, StatusCode::CREATED, "create inq: {inq_body}");
    assert_eq!(inq_body["ticket_key"], "INQ-1");
    assert_eq!(inq_body["ticket_type"], "inquiry");
    assert_eq!(inq_body["title"], "Cannot connect to corporate VPN");
    assert_eq!(
        inq_body["description"],
        "Getting TLS handshake timeout since this morning"
    );
    assert_eq!(inq_body["status"], "new");
    assert_eq!(inq_body["priority"], "medium");
    assert_eq!(inq_body["requester_id"], alice_id.to_string());
    assert_eq!(inq_body["details"]["category"], "network");
    assert_eq!(inq_body["details"]["channel"], "portal");
    assert_eq!(inq_body["version"], 1);
    assert_eq!(inq_body["is_archived"], false);
    assert_eq!(inq_body["closed_at"], Value::Null);

    let inq_id = Uuid::parse_str(inq_body["id"].as_str().expect("inquiry id")).unwrap();

    let created_audit_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticket_audit_logs
         WHERE ticket_id = $1 AND actor_id = $2 AND action = 'created'",
    )
    .bind(inq_id)
    .bind(alice_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(created_audit_count, 1);

    // 2. Operator moves inquiry to waiting_on_requester and asks a public question
    let (up_status, up_body) = ops_upload(
        &app,
        &ops_auth,
        json!([
            {
                "op": "PATCH",
                "table": "tickets",
                "id": inq_id,
                "expected_version": 1,
                "data": { "status": "waiting_on_requester" }
            },
            {
                "op": "PUT",
                "table": "ticket_comments",
                "id": Uuid::now_v7(),
                "data": {
                    "ticket_id": inq_id,
                    "visibility": "public",
                    "body": "Which OS and VPN client version are you running?"
                }
            }
        ]),
    )
    .await;
    assert_eq!(up_status, StatusCode::OK, "ops update: {up_body}");

    // 3. Requester replies -> 201, status auto-transitions waiting_on_requester -> in_progress + audit logs
    let reply_resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{inq_id}/comments"),
        Some(json!({ "body": "  Windows 11 with WireGuard 0.5.3  " })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (reply_status, _, reply_body) = common::read_response_json(reply_resp).await;
    assert_eq!(reply_status, StatusCode::CREATED, "reply: {reply_body}");
    assert_eq!(reply_body["ticket_status"], "in_progress");
    assert_eq!(
        reply_body["comment"]["body"],
        "Windows 11 with WireGuard 0.5.3"
    );
    assert_eq!(reply_body["comment"]["visibility"], "public");
    assert_eq!(reply_body["comment"]["author_id"], alice_id.to_string());
    assert_eq!(
        reply_body["comment"]["author_display_name"],
        "Alice Requester"
    );

    #[derive(sqlx::FromRow)]
    struct TicketStatusRow {
        status: String,
        version: i32,
    }
    let after_reply: TicketStatusRow =
        sqlx::query_as("SELECT status, version FROM tickets WHERE id = $1")
            .bind(inq_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(after_reply.status, "in_progress");
    assert_eq!(after_reply.version, 3);

    let status_diff: Value = sqlx::query_scalar(
        "SELECT diffs FROM ticket_audit_logs
         WHERE ticket_id = $1 AND actor_id = $2 AND action = 'status_changed'
         ORDER BY created_at DESC, id DESC
         LIMIT 1",
    )
    .bind(inq_id)
    .bind(alice_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status_diff["status"]["before"], "waiting_on_requester");
    assert_eq!(status_diff["status"]["after"], "in_progress");

    let comment_added_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticket_audit_logs
         WHERE ticket_id = $1 AND actor_id = $2 AND action = 'comment_added'",
    )
    .bind(inq_id)
    .bind(alice_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(comment_added_count, 1);

    // 4. Subsequent reply while already in_progress keeps status in_progress without bumping version
    let follow_up_resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{inq_id}/comments"),
        Some(json!({ "body": "Also attached diagnostic code 4012" })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (follow_status, _, follow_body) = common::read_response_json(follow_up_resp).await;
    assert_eq!(
        follow_status,
        StatusCode::CREATED,
        "follow-up: {follow_body}"
    );
    assert_eq!(follow_body["ticket_status"], "in_progress");

    let version_after_follow: i32 = sqlx::query_scalar("SELECT version FROM tickets WHERE id = $1")
        .bind(inq_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(version_after_follow, 3);

    // 5. Requester tries to cancel while in_progress -> 400 Bad Request
    let cancel_in_progress = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{inq_id}/cancel"),
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    let (cancel_err_status, _, cancel_err_body) =
        common::read_response_json(cancel_in_progress).await;
    assert_eq!(
        cancel_err_status,
        StatusCode::BAD_REQUEST,
        "cancel in_progress: {cancel_err_body}"
    );
    assert_eq!(cancel_err_body["code"], "validation_error");

    // 6. Requester creates a 2nd ticket (request, status="new") -> REQ-1 -> cancels it -> 200
    let create_req_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({
            "ticket_type": "request",
            "title": "Provision GitHub repo access",
            "priority": "high",
            "details": {
                "request_category": "access",
                "target_system": "github",
                "requested_due_at": "2026-12-10"
            }
        })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (req_create_status, _, req_body) = common::read_response_json(create_req_resp).await;
    assert_eq!(
        req_create_status,
        StatusCode::CREATED,
        "create req: {req_body}"
    );
    assert_eq!(req_body["ticket_key"], "REQ-1");
    assert_eq!(req_body["status"], "new");
    assert_eq!(req_body["priority"], "high");
    assert_eq!(req_body["details"]["target_system"], "github");
    let req_id = Uuid::parse_str(req_body["id"].as_str().unwrap()).unwrap();

    // List tickets -> ordered newest first (REQ-1 then INQ-1)
    let list_resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/portal/tickets",
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    let (list_status, _, list_body) = common::read_response_json(list_resp).await;
    assert_eq!(list_status, StatusCode::OK, "list: {list_body}");
    let items = list_body["items"].as_array().expect("items array");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], req_id.to_string());
    assert_eq!(items[1]["id"], inq_id.to_string());

    // Cancel REQ-1 while new -> 200 OK, status="cancelled", closed_at set
    let cancel_new_resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{req_id}/cancel"),
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    let (cancel_ok_status, _, cancelled_body) = common::read_response_json(cancel_new_resp).await;
    assert_eq!(
        cancel_ok_status,
        StatusCode::OK,
        "cancel new: {cancelled_body}"
    );
    assert_eq!(cancelled_body["id"], req_id.to_string());
    assert_eq!(cancelled_body["status"], "cancelled");
    assert_eq!(cancelled_body["version"], 2);
    assert!(
        cancelled_body["closed_at"].is_string(),
        "closed_at must be set on cancel: {cancelled_body}"
    );

    let cancel_audit: Value = sqlx::query_scalar(
        "SELECT diffs FROM ticket_audit_logs
         WHERE ticket_id = $1 AND actor_id = $2 AND action = 'status_changed'",
    )
    .bind(req_id)
    .bind(alice_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(cancel_audit["status"]["before"], "new");
    assert_eq!(cancel_audit["status"]["after"], "cancelled");

    // Re-cancelling or commenting on cancelled ticket -> 400 Bad Request
    let recancel = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{req_id}/cancel"),
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    assert_eq!(recancel.status(), StatusCode::BAD_REQUEST);

    let comment_cancelled = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{req_id}/comments"),
        Some(json!({ "body": "Actually never mind" })),
        Some(&alice_auth),
        None,
    )
    .await;
    assert_eq!(comment_cancelled.status(), StatusCode::BAD_REQUEST);
}

// Review Focus #4: Cross-endpoint isolation for requester role & internal comments
#[sqlx::test(migrations = "./migrations")]
async fn requester_cannot_access_other_users_non_portal_types_ops_apis_or_internal_comments(
    pool: sqlx::PgPool,
) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = common::create_local_user(
        &pool,
        "ops@example.com",
        "Ops One",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let alice_id = common::create_local_user(
        &pool,
        "alice@example.com",
        "Alice Requester",
        "AlicePass123!",
        Role::Requester,
        true,
    )
    .await;
    let bob_id = common::create_local_user(
        &pool,
        "bob@example.com",
        "Bob Requester",
        "BobPass123!",
        Role::Requester,
        true,
    )
    .await;

    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);
    let alice_auth = common::bearer_for(&state, alice_id, Role::Requester);
    let bob_auth = common::bearer_for(&state, bob_id, Role::Requester);

    let alice_inquiry = Uuid::now_v7();
    let alice_incident = Uuid::now_v7();
    let bob_inquiry = Uuid::now_v7();
    let internal_secret = "INTERNAL_ONLY_SECRET_RCA_DO_NOT_LEAK";

    let (seed_status, seed_body) = ops_upload(
        &app,
        &ops_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": alice_inquiry,
                "data": {
                    "ticket_type": "inquiry",
                    "title": "Alice billing question",
                    "requester_id": alice_id
                }
            },
            {
                "op": "PUT",
                "table": "ticket_comments",
                "id": Uuid::now_v7(),
                "data": {
                    "ticket_id": alice_inquiry,
                    "visibility": "public",
                    "body": "We are checking your latest invoice."
                }
            },
            {
                "op": "PUT",
                "table": "ticket_comments",
                "id": Uuid::now_v7(),
                "data": {
                    "ticket_id": alice_inquiry,
                    "visibility": "internal",
                    "body": internal_secret
                }
            },
            {
                "op": "PUT",
                "table": "tickets",
                "id": alice_incident,
                "data": {
                    "ticket_type": "incident",
                    "title": "Alice SSO outage incident",
                    "requester_id": alice_id,
                    "details": { "severity": "sev2" }
                }
            },
            {
                "op": "PUT",
                "table": "tickets",
                "id": bob_inquiry,
                "data": {
                    "ticket_type": "inquiry",
                    "title": "Bob private payroll inquiry",
                    "requester_id": bob_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(seed_status, StatusCode::OK, "seed: {seed_body}");

    // 1. GET /api/v1/portal/tickets as Alice -> ONLY Alice's Inquiry
    let list_resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/portal/tickets",
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    let (list_status, _, list_body) = common::read_response_json(list_resp).await;
    assert_eq!(list_status, StatusCode::OK, "list: {list_body}");
    let items = list_body["items"].as_array().expect("items array");
    assert_eq!(items.len(), 1, "expected only Alice's inquiry: {list_body}");
    assert_eq!(items[0]["id"], alice_inquiry.to_string());

    // 2. GET /api/v1/portal/tickets/{alice_inquiry} as Alice -> 200, ONLY public comment, NO internal comment!
    let detail_resp = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/portal/tickets/{alice_inquiry}"),
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    let (detail_status, _, detail_body) = common::read_response_json(detail_resp).await;
    assert_eq!(detail_status, StatusCode::OK, "detail: {detail_body}");
    assert_eq!(detail_body["ticket"]["id"], alice_inquiry.to_string());
    assert_eq!(detail_body.as_object().unwrap().len(), 1, "{detail_body}");

    let comments_uri = format!("/api/v1/portal/tickets/{alice_inquiry}/comments");
    let (_, list) = common::call(&app, Method::GET, &comments_uri, None, &alice_auth).await;
    assert_eq!(list["total"], 1);
    let comments = list["items"].as_array().expect("items array");
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0]["visibility"], "public");
    assert_eq!(comments[0]["body"], "We are checking your latest invoice.");
    assert_eq!(comments[0]["author_display_name"], "Ops One");
    assert!(
        !list.to_string().contains(internal_secret),
        "internal comment leaked in portal response: {list}"
    );
    // No filter reaches internal comments.
    let (status, hidden) = common::call(
        &app,
        Method::GET,
        &format!("{comments_uri}?q=visibility:eq:internal"),
        None,
        &alice_auth,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{hidden}");
    assert_eq!(hidden["total"], 0);
    assert_eq!(hidden["items"], json!([]));

    // A participant reads the lists too, but only once the ticket is shared with them.
    for (shared, expected) in [(false, StatusCode::NOT_FOUND), (true, StatusCode::OK)] {
        if shared {
            sqlx::query(
                "INSERT INTO ticket_watchers (id, tenant_id, ticket_id, email, role)
                 SELECT $1, tenant_id, $2, email, 'participant' FROM users WHERE id = $3",
            )
            .bind(Uuid::now_v7())
            .bind(alice_inquiry)
            .bind(bob_id)
            .execute(&pool)
            .await
            .unwrap();
        }
        for list in ["comments", "attachments"] {
            let uri = format!("/api/v1/portal/tickets/{alice_inquiry}/{list}");
            let (status, body) = common::call(&app, Method::GET, &uri, None, &bob_auth).await;
            assert_eq!(status, expected, "{uri} shared={shared}: {body}");
        }
    }

    // 3. Alice's Incident (non-portal type) and Bob's Inquiry (other user) -> 404 across GET/comments/cancel
    for forbidden_target in [alice_incident, bob_inquiry] {
        let get_r = common::send_request(
            &app,
            Method::GET,
            &format!("/api/v1/portal/tickets/{forbidden_target}"),
            None,
            Some(&alice_auth),
            None,
        )
        .await;
        assert_eq!(get_r.status(), StatusCode::NOT_FOUND);
        for list in ["comments", "attachments"] {
            let uri = format!("/api/v1/portal/tickets/{forbidden_target}/{list}");
            let (status, _) = common::call(&app, Method::GET, &uri, None, &alice_auth).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        }

        let comment_r = common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/portal/tickets/{forbidden_target}/comments"),
            Some(json!({ "body": "Probing unauthorized ticket" })),
            Some(&alice_auth),
            None,
        )
        .await;
        assert_eq!(comment_r.status(), StatusCode::NOT_FOUND);

        let cancel_r = common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/portal/tickets/{forbidden_target}/cancel"),
            None,
            Some(&alice_auth),
            None,
        )
        .await;
        assert_eq!(cancel_r.status(), StatusCode::NOT_FOUND);
    }

    // 4. POST /api/v1/portal/tickets rejects all non-portal ticket types with 400
    for disallowed_type in ["incident", "change_request", "problem", "release", "epic"] {
        let bad_create = common::send_request(
            &app,
            Method::POST,
            "/api/v1/portal/tickets",
            Some(json!({
                "ticket_type": disallowed_type,
                "title": "Should be rejected"
            })),
            Some(&alice_auth),
            None,
        )
        .await;
        assert_eq!(
            bad_create.status(),
            StatusCode::BAD_REQUEST,
            "ticket_type={disallowed_type}"
        );
    }

    // 5. Requester calling operator APIs -> 403 Forbidden
    for (method, path, body) in [
        (Method::GET, "/api/v1/tickets/search".to_string(), None),
        (
            Method::GET,
            format!("/api/v1/tickets/{alice_inquiry}"),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/tickets/{alice_inquiry}/audit-logs"),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/tickets/{alice_inquiry}/reopen"),
            None,
        ),
        (
            Method::POST,
            "/api/v1/sync/upload".to_string(),
            Some(json!({ "ops": [] })),
        ),
    ] {
        let r = common::send_request(&app, method, &path, body, Some(&alice_auth), None).await;
        assert_eq!(r.status(), StatusCode::FORBIDDEN, "ops path {path}");
    }

    // 6. Pre-flight Ruling 2: Operator calling ANY /api/v1/portal/* endpoint -> 403 Forbidden; Unauth -> 401
    for (method, path, body) in [
        (Method::GET, "/api/v1/portal/tickets".to_string(), None),
        (
            Method::POST,
            "/api/v1/portal/tickets".to_string(),
            Some(json!({ "ticket_type": "inquiry", "title": "Ops via portal" })),
        ),
        (
            Method::GET,
            format!("/api/v1/portal/tickets/{alice_inquiry}"),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/portal/tickets/{alice_inquiry}/comments"),
            Some(json!({ "body": "Ops reply via portal" })),
        ),
        (
            Method::POST,
            format!("/api/v1/portal/tickets/{alice_inquiry}/cancel"),
            None,
        ),
    ] {
        let ops_r = common::send_request(
            &app,
            method.clone(),
            &path,
            body.clone(),
            Some(&ops_auth),
            None,
        )
        .await;
        assert_eq!(
            ops_r.status(),
            StatusCode::FORBIDDEN,
            "operator on portal path {path}"
        );

        let unauth_r = common::send_request(&app, method, &path, body, None, None).await;
        assert_eq!(
            unauth_r.status(),
            StatusCode::UNAUTHORIZED,
            "unauth on portal path {path}"
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn portal_validates_inputs_handles_open_closed_states_and_forbids_deletes(
    pool: sqlx::PgPool,
) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = common::create_local_user(
        &pool,
        "ops@example.com",
        "Ops One",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let alice_id = common::create_local_user(
        &pool,
        "alice@example.com",
        "Alice Requester",
        "AlicePass123!",
        Role::Requester,
        true,
    )
    .await;
    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);
    let alice_auth = common::bearer_for(&state, alice_id, Role::Requester);

    // Explicit inquiry channel="email" is preserved, while invalid inputs return 400
    let custom_channel_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({
            "ticket_type": "inquiry",
            "title": "Email-origin inquiry",
            "details": { "channel": "email", "category": "billing" }
        })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (cc_status, _, cc_body) = common::read_response_json(custom_channel_resp).await;
    assert_eq!(cc_status, StatusCode::CREATED, "custom channel: {cc_body}");
    assert_eq!(cc_body["details"]["channel"], "email");
    let inq_id = Uuid::parse_str(cc_body["id"].as_str().unwrap()).unwrap();

    for bad_payload in [
        json!({ "ticket_type": "inquiry", "title": "   " }),
        json!({ "ticket_type": "inquiry", "title": "Valid", "priority": "blocker" }),
        json!({ "ticket_type": "inquiry", "title": "Valid", "details": "not-an-object" }),
        json!({ "ticket_type": "inquiry", "title": "Valid", "details": { "severity": "sev1" } }),
        json!({ "ticket_type": "inquiry", "title": "Valid", "details": { "channel": "slack" } }),
        json!({ "ticket_type": "request", "title": "Valid", "details": { "target_system": 123 } }),
    ] {
        let r = common::send_request(
            &app,
            Method::POST,
            "/api/v1/portal/tickets",
            Some(bad_payload.clone()),
            Some(&alice_auth),
            None,
        )
        .await;
        assert_eq!(
            r.status(),
            StatusCode::BAD_REQUEST,
            "payload: {bad_payload}"
        );
    }

    // Empty comment body -> 400
    let empty_comment = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{inq_id}/comments"),
        Some(json!({ "body": "   \n\t  " })),
        Some(&alice_auth),
        None,
    )
    .await;
    assert_eq!(empty_comment.status(), StatusCode::BAD_REQUEST);

    // Non-existent ticket -> 404 across GET, comments, cancel
    let missing = Uuid::now_v7();
    for (method, path, body) in [
        (
            Method::GET,
            format!("/api/v1/portal/tickets/{missing}"),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/portal/tickets/{missing}/comments"),
            Some(json!({ "body": "Hello?" })),
        ),
        (
            Method::POST,
            format!("/api/v1/portal/tickets/{missing}/cancel"),
            None,
        ),
    ] {
        let r = common::send_request(&app, method, &path, body, Some(&alice_auth), None).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
    }

    // Answered inquiry is still open -> commenting succeeds and preserves status="answered"
    let (ans_status, _) = ops_upload(
        &app,
        &ops_auth,
        json!([{
            "op": "PATCH",
            "table": "tickets",
            "id": inq_id,
            "expected_version": 1,
            "data": { "status": "answered" }
        }]),
    )
    .await;
    assert_eq!(ans_status, StatusCode::OK);

    let reply_answered = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{inq_id}/comments"),
        Some(json!({ "body": "Thanks for clarifying!" })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (ra_status, _, ra_body) = common::read_response_json(reply_answered).await;
    assert_eq!(ra_status, StatusCode::CREATED, "reply answered: {ra_body}");
    assert_eq!(ra_body["ticket_status"], "answered");

    // Closing inquiry blocks further portal comments with 400
    let (close_status, _) = ops_upload(
        &app,
        &ops_auth,
        json!([{
            "op": "PATCH",
            "table": "tickets",
            "id": inq_id,
            "expected_version": 2,
            "data": { "status": "closed" }
        }]),
    )
    .await;
    assert_eq!(close_status, StatusCode::OK);

    let reply_closed = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{inq_id}/comments"),
        Some(json!({ "body": "One more question" })),
        Some(&alice_auth),
        None,
    )
    .await;
    assert_eq!(reply_closed.status(), StatusCode::BAD_REQUEST);

    // Rejected request also blocks portal comments with 400
    let req_create = common::send_request(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({ "ticket_type": "request", "title": "Hardware upgrade" })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (_, _, req_json) = common::read_response_json(req_create).await;
    assert_eq!(req_json["description"], "");
    assert_eq!(req_json["priority"], "medium");
    assert_eq!(req_json["details"], json!({}));
    let req_id = Uuid::parse_str(req_json["id"].as_str().unwrap()).unwrap();
    let (rej_status, _) = ops_upload(
        &app,
        &ops_auth,
        json!([{
            "op": "PATCH",
            "table": "tickets",
            "id": req_id,
            "expected_version": 1,
            "data": { "status": "rejected" }
        }]),
    )
    .await;
    assert_eq!(rej_status, StatusCode::OK);

    let reply_rejected = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{req_id}/comments"),
        Some(json!({ "body": "Why rejected?" })),
        Some(&alice_auth),
        None,
    )
    .await;
    assert_eq!(reply_rejected.status(), StatusCode::BAD_REQUEST);

    // Inquiry with omitted description/priority/details defaults to "", "medium", {"channel": "portal"}
    let minimal_inq = common::send_request(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({ "ticket_type": "inquiry", "title": "Minimal inquiry" })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (min_status, _, min_body) = common::read_response_json(minimal_inq).await;
    assert_eq!(min_status, StatusCode::CREATED, "minimal: {min_body}");
    assert_eq!(min_body["description"], "");
    assert_eq!(min_body["priority"], "medium");
    assert_eq!(min_body["details"], json!({ "channel": "portal" }));

    // DELETE and PATCH on portal ticket routes are rejected (405 Method Not Allowed)
    let del_resp = common::send_request(
        &app,
        Method::DELETE,
        &format!("/api/v1/portal/tickets/{inq_id}"),
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    assert_eq!(del_resp.status(), StatusCode::METHOD_NOT_ALLOWED);

    let patch_resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/portal/tickets/{inq_id}"),
        Some(json!({ "title": "Tampered" })),
        Some(&alice_auth),
        None,
    )
    .await;
    assert_eq!(patch_resp.status(), StatusCode::METHOD_NOT_ALLOWED);

    // Shadow-requester inquiry created by ops before registration becomes visible after user login (still stripping internal comments)
    let shadow_inq = Uuid::now_v7();
    let (sh_seed_status, _) = ops_upload(
        &app,
        &ops_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": shadow_inq,
                "data": {
                    "ticket_type": "inquiry",
                    "title": "Shadow phone inquiry",
                    "requester_email": " ShadowUser@Example.COM ",
                    "requester_name": "Shadow User"
                }
            },
            {
                "op": "PUT",
                "table": "ticket_comments",
                "id": Uuid::now_v7(),
                "data": {
                    "ticket_id": shadow_inq,
                    "visibility": "public",
                    "body": "Logged from call center"
                }
            },
            {
                "op": "PUT",
                "table": "ticket_comments",
                "id": Uuid::now_v7(),
                "data": {
                    "ticket_id": shadow_inq,
                    "visibility": "internal",
                    "body": "SHADOW_INTERNAL_SECRET"
                }
            }
        ]),
    )
    .await;
    assert_eq!(sh_seed_status, StatusCode::OK);

    common::create_local_user(
        &pool,
        "shadowuser@example.com",
        "Shadow User",
        "ShadowPass123!",
        Role::Requester,
        true,
    )
    .await;
    let login_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default", "email": "shadowuser@example.com",
            "password": "ShadowPass123!"
        })),
        None,
        None,
    )
    .await;
    let (login_status, _, login_body) = common::read_response_json(login_resp).await;
    assert_eq!(login_status, StatusCode::OK);
    let shadow_auth = format!(
        "Bearer {}",
        login_body["access_token"].as_str().expect("access token")
    );

    let shadow_detail = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/portal/tickets/{shadow_inq}/comments"),
        None,
        Some(&shadow_auth),
        None,
    )
    .await;
    let (sd_status, _, sd_body) = common::read_response_json(shadow_detail).await;
    assert_eq!(sd_status, StatusCode::OK, "shadow detail: {sd_body}");
    let sd_comments = sd_body["items"].as_array().unwrap();
    assert_eq!(sd_comments.len(), 1);
    assert_eq!(sd_comments[0]["body"], "Logged from call center");
    assert_eq!(sd_comments[0]["author_avatar_style"], "emblem");
    assert!(!sd_body.to_string().contains("SHADOW_INTERNAL_SECRET"));

    // Updating requester avatar_style to critter reflects in portal add_comment & get_ticket_detail
    sqlx::query("UPDATE users SET avatar_style = 'critter' WHERE id = $1")
        .bind(alice_id)
        .execute(&pool)
        .await
        .unwrap();

    let minimal_inq_id = min_body["id"].as_str().expect("minimal inquiry id");
    let (ac_st, _, ac_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/portal/tickets/{minimal_inq_id}/comments"),
            Some(json!({ "body": "Critter reply" })),
            Some(&alice_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(ac_st, StatusCode::CREATED, "critter comment: {ac_body}");
    assert_eq!(ac_body["comment"]["author_avatar_style"], "critter");
}

#[sqlx::test(migrations = "./migrations")]
async fn ticket_and_participant_lists_are_paged(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let mut auth = Vec::new();
    for email in ["alice@example.com", "bob@example.com"] {
        let id =
            common::create_local_user(&pool, email, email, "Pass123!word", Role::Requester, true)
                .await;
        auth.push(common::bearer_for(&state, id, Role::Requester));
    }
    let (alice, bob) = (&auth[0], &auth[1]);
    let uri = "/api/v1/portal/tickets";
    let mut ids = Vec::new();
    for (title, owner) in [
        ("One", alice),
        ("Two", alice),
        ("Three", alice),
        ("Bob", bob),
    ] {
        let body = json!({ "ticket_type": "inquiry", "title": title });
        let (status, ticket) = common::call(&app, Method::POST, uri, Some(body), owner).await;
        assert_eq!(status, StatusCode::CREATED, "{ticket}");
        ids.push(ticket["id"].as_str().unwrap().to_string());
    }
    let get =
        async |uri: String, bearer: &str| common::call(&app, Method::GET, &uri, None, bearer).await;
    let column = |page: &Value, field: &str| -> Vec<String> {
        let items = page["items"].as_array().unwrap();
        items
            .iter()
            .map(|item| item[field].as_str().unwrap().to_string())
            .collect()
    };

    let (_, first) = get(format!("{uri}?limit=2"), alice).await;
    assert_eq!(column(&first, "title"), ["Three", "Two"]);
    assert_eq!(
        (&first["total"], &first["limit"], &first["offset"]),
        (&json!(3), &json!(2), &json!(0))
    );
    let (_, second) = get(format!("{uri}?limit=2&offset=2"), alice).await;
    assert_eq!(column(&second, "title"), ["One"]);
    let (_, found) = get(format!("{uri}?q=title:like:t&s=title"), alice).await;
    assert_eq!(column(&found, "title"), ["Three", "Two"]);
    for bad in ["q=details:eq:x", "q=ticket_type:eq:incident", "limit=0"] {
        let (status, _) = get(format!("{uri}?{bad}"), alice).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }

    let participants = format!("{uri}/{}/participants", ids[0]);
    for email in ["x@example.com", "y@example.com"] {
        let body = Some(json!({ "email": email }));
        let (status, _) = common::call(&app, Method::POST, &participants, body, alice).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let (_, page) = get(format!("{participants}?limit=1&offset=1"), alice).await;
    assert_eq!(column(&page, "email"), ["y@example.com"]);
    assert_eq!(page["total"], 2);
    let (status, _) = get(participants, bob).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn portal_create_hides_existence_of_hidden_and_inactive_custom_fields(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin-f39@example.com",
        "Admin F39",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req-f39@example.com",
        "Req F39",
        "ReqPass123!",
        Role::Requester,
        true,
    )
    .await;

    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);
    let req_auth = common::bearer_for(&state, req_id, Role::Requester);

    // Create a hidden (requester_visible = false) active inquiry field
    let (st, hidden_field) = common::call(
        &app,
        Method::POST,
        "/api/v1/schema/fields",
        Some(json!({
            "field_key": "legal_hold",
            "label": "Legal Hold",
            "scope": "inquiry",
            "field_kind": "text",
            "requester_visible": false
        })),
        &admin_auth,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{hidden_field}");

    // Create a requester-visible inquiry field and deactivate it
    let (st, retired_field) = common::call(
        &app,
        Method::POST,
        "/api/v1/schema/fields",
        Some(json!({
            "field_key": "retired_portal_code",
            "label": "Retired Portal Code",
            "scope": "inquiry",
            "field_kind": "text",
            "requester_visible": true
        })),
        &admin_auth,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{retired_field}");
    let retired_id = retired_field["id"].as_str().unwrap();
    let (st, _) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/schema/fields/{retired_id}"),
        Some(json!({ "is_active": false })),
        &admin_auth,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Nonexistent, hidden, and inactive keys must produce the exact same unknown-key error template
    for key in ["no_such_field", "legal_hold", "retired_portal_code"] {
        let (st, err) = common::call(
            &app,
            Method::POST,
            "/api/v1/portal/tickets",
            Some(json!({
                "ticket_type": "inquiry",
                "title": "Probe hidden field",
                "details": { key: "probe" }
            })),
            &req_auth,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "key={key}: {err}");
        assert_eq!(err["code"], "validation_error");
        assert_eq!(
            err["message"],
            format!("invalid details for ticket type 'inquiry': unknown key '{key}'")
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn portal_ticket_responses_omit_assignee_and_assignment_group(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin-portal-hide@example.com",
        "Admin User",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let ops_id = common::create_local_user(
        &pool,
        "ops-portal-hide@example.com",
        "Assigned Operator",
        "OpsPass123!",
        Role::Operator,
        true,
    )
    .await;
    let alice_id = common::create_local_user(
        &pool,
        "alice-portal-hide@example.com",
        "Alice Requester",
        "AlicePass123!",
        Role::Requester,
        true,
    )
    .await;
    let bob_id = common::create_local_user(
        &pool,
        "bob-portal-hide@example.com",
        "Bob Participant",
        "BobPass123!",
        Role::Requester,
        true,
    )
    .await;

    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);
    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);
    let alice_auth = common::bearer_for(&state, alice_id, Role::Requester);
    let bob_auth = common::bearer_for(&state, bob_id, Role::Requester);

    // Create an operator assignment group.
    let (grp_status, grp_body) = common::call(
        &app,
        Method::POST,
        "/api/v1/user-groups",
        Some(json!({ "name": "Tier 2 Infra", "slug": "tier2-infra" })),
        &admin_auth,
    )
    .await;
    assert_eq!(grp_status, StatusCode::CREATED, "group: {grp_body}");
    let group_id = Uuid::parse_str(grp_body["id"].as_str().unwrap()).unwrap();

    let assert_no_internal_assignment = |ticket: &Value, context: &str| {
        let obj = ticket.as_object().expect("ticket JSON object");
        assert!(
            !obj.contains_key("assignee_id"),
            "{context} must not expose assignee_id: {ticket}"
        );
        assert!(
            !obj.contains_key("assignee_group_id"),
            "{context} must not expose assignee_group_id: {ticket}"
        );
    };

    // 1. POST /api/v1/portal/tickets omits assignee_id and assignee_group_id.
    let (create_status, created) = common::call(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({
            "ticket_type": "request",
            "title": "Provision database read-only role",
            "description": "Need analytics read access"
        })),
        &alice_auth,
    )
    .await;
    assert_eq!(create_status, StatusCode::CREATED, "create: {created}");
    assert_no_internal_assignment(&created, "POST /api/v1/portal/tickets");
    let ticket_id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();

    // Share with Bob so participant reads are checked as well.
    let (share_status, share_body) = common::call(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{ticket_id}/participants"),
        Some(json!({ "email": "bob-portal-hide@example.com" })),
        &alice_auth,
    )
    .await;
    assert_eq!(share_status, StatusCode::CREATED, "share: {share_body}");

    // Assign the ticket to BOTH an operator and an assignment group while keeping status 'new'.
    let (assign_status, assign_body) = ops_upload(
        &app,
        &ops_auth,
        json!([{
            "op": "PATCH",
            "table": "tickets",
            "id": ticket_id,
            "expected_version": 1,
            "data": {
                "assignee_id": ops_id,
                "assignee_group_id": group_id
            }
        }]),
    )
    .await;
    assert_eq!(assign_status, StatusCode::OK, "assign: {assign_body}");

    // Confirm operator endpoint still exposes assignee_id and assignee_group_id.
    let (ops_detail_status, ops_detail) = common::call(
        &app,
        Method::GET,
        &format!("/api/v1/tickets/{ticket_id}"),
        None,
        &ops_auth,
    )
    .await;
    assert_eq!(
        ops_detail_status,
        StatusCode::OK,
        "ops detail: {ops_detail}"
    );
    assert_eq!(ops_detail["ticket"]["assignee_id"], ops_id.to_string());
    assert_eq!(
        ops_detail["ticket"]["assignee_group_id"],
        group_id.to_string()
    );

    // 2. GET /api/v1/portal/tickets and GET /api/v1/portal/tickets/{id} omit assignment for both owner and participant.
    for (label, auth) in [("owner", &alice_auth), ("participant", &bob_auth)] {
        let (list_status, list_body) =
            common::call(&app, Method::GET, "/api/v1/portal/tickets", None, auth).await;
        assert_eq!(list_status, StatusCode::OK, "{label} list: {list_body}");
        let items = list_body["items"].as_array().expect("items array");
        assert_eq!(items.len(), 1);
        assert_no_internal_assignment(&items[0], &format!("GET /api/v1/portal/tickets ({label})"));
        let list_raw = list_body.to_string();
        assert!(!list_raw.contains(&ops_id.to_string()));
        assert!(!list_raw.contains(&group_id.to_string()));

        let (detail_status, detail_body) = common::call(
            &app,
            Method::GET,
            &format!("/api/v1/portal/tickets/{ticket_id}"),
            None,
            auth,
        )
        .await;
        assert_eq!(
            detail_status,
            StatusCode::OK,
            "{label} detail: {detail_body}"
        );
        assert_no_internal_assignment(
            &detail_body["ticket"],
            &format!("GET /api/v1/portal/tickets/{{id}} ({label})"),
        );
        let detail_raw = detail_body.to_string();
        assert!(!detail_raw.contains(&ops_id.to_string()));
        assert!(!detail_raw.contains(&group_id.to_string()));
    }

    // 3. POST /api/v1/portal/tickets/{id}/cancel omits assignee_id and assignee_group_id even on an assigned ticket.
    let (cancel_status, cancelled) = common::call(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{ticket_id}/cancel"),
        None,
        &alice_auth,
    )
    .await;
    assert_eq!(cancel_status, StatusCode::OK, "cancel: {cancelled}");
    assert_eq!(cancelled["status"], "cancelled");
    assert_no_internal_assignment(&cancelled, "POST /api/v1/portal/tickets/{id}/cancel");
    let cancel_raw = cancelled.to_string();
    assert!(!cancel_raw.contains(&ops_id.to_string()));
    assert!(!cancel_raw.contains(&group_id.to_string()));
}
