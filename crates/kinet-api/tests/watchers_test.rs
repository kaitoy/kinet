mod common;

use axum::http::{Method, StatusCode};
use kinet_api::auth::Role;
use serde_json::{json, Value};
use uuid::Uuid;

async fn call(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
    auth: &str,
) -> (StatusCode, Value) {
    let resp = common::send_request(app, method, uri, body, Some(auth), None).await;
    let (status, _, body) = common::read_response_json(resp).await;
    (status, body)
}

async fn upload(app: &axum::Router, auth: &str, ops: Value) -> (StatusCode, Value) {
    call(
        app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({ "ops": ops })),
        auth,
    )
    .await
}

async fn audit_actions(pool: &sqlx::PgPool, ticket_id: Uuid) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT action FROM ticket_audit_logs WHERE ticket_id = $1 ORDER BY created_at, id",
    )
    .bind(ticket_id)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn user(pool: &sqlx::PgPool, email: &str, role: Role) -> Uuid {
    common::create_local_user(pool, email, email, "Password123!Password", role, true).await
}

async fn watcher_count(pool: &sqlx::PgPool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM ticket_watchers")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn operators_watch_and_unwatch_tickets_through_sync_upload(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = user(&pool, "ops@example.com", Role::Operator).await;
    let ops2_id = user(&pool, "ops2@example.com", Role::Operator).await;
    let admin_id = user(&pool, "admin@example.com", Role::Admin).await;
    let requester_id = user(&pool, "req@example.com", Role::Requester).await;
    let ops = common::bearer_for(&state, ops_id, Role::Operator);
    let ops2 = common::bearer_for(&state, ops2_id, Role::Operator);
    let admin = common::bearer_for(&state, admin_id, Role::Admin);

    let ticket_id = Uuid::now_v7();
    let (status, body) = upload(
        &app,
        &ops,
        json!([{ "op": "PUT", "table": "tickets", "id": ticket_id, "data": {
            "ticket_type": "incident", "title": "Printer down", "requester_id": requester_id
        }}]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let watcher_id = Uuid::now_v7();
    let watch = json!([{ "op": "PUT", "table": "ticket_watchers", "id": watcher_id, "data": {
        "ticket_id": ticket_id, "user_id": ops_id, "role": "watcher"
    }}]);
    let (status, body) = upload(&app, &ops, watch.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Replaying the same op is idempotent.
    let (status, _) = upload(&app, &ops, watch).await;
    assert_eq!(status, StatusCode::OK);

    // Operators only add their own watches: not other users' watches, nor participants.
    for (uid, role) in [
        (ops2_id, "watcher"),
        (requester_id, "watcher"),
        (requester_id, "participant"),
        (ops_id, "participant"),
        (Uuid::now_v7(), "watcher"),
    ] {
        let (status, body) = upload(
            &app,
            &ops,
            json!([{ "op": "PUT", "table": "ticket_watchers", "id": Uuid::now_v7(), "data": {
                "ticket_id": ticket_id, "user_id": uid, "role": role
            }}]),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uid} {role}: {body}");
    }
    let (status, _) = upload(
        &app,
        &ops,
        json!([{ "op": "PATCH", "table": "ticket_watchers", "id": watcher_id, "data": { "role": "participant" } }]),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // The ticket detail (used for archived tickets) lists the watch.
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/api/v1/tickets/{ticket_id}"),
        None,
        &ops,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["watchers"][0]["user_id"], json!(ops_id));
    assert_eq!(detail["watchers"][0]["role"], "watcher");

    // Another operator cannot remove someone else's watch.
    let unwatch = json!([{ "op": "DELETE", "table": "ticket_watchers", "id": watcher_id }]);
    let (status, _) = upload(&app, &ops2, unwatch.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = upload(&app, &ops, unwatch).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(watcher_count(&pool).await, 0);
    assert_eq!(
        audit_actions(&pool, ticket_id).await,
        ["created", "watcher_added", "watcher_removed"]
    );

    // Demoting a watcher to requester removes their watches.
    let (status, body) = upload(
        &app,
        &ops2,
        json!([{ "op": "PUT", "table": "ticket_watchers", "id": Uuid::now_v7(), "data": {
            "ticket_id": ticket_id, "user_id": ops2_id, "role": "watcher"
        }}]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{ops2_id}"),
        Some(json!({ "role": "requester" })),
        &admin,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(watcher_count(&pool).await, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn requesters_share_portal_tickets_with_participants(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = user(&pool, "ops@example.com", Role::Operator).await;
    let alice_id = user(&pool, "alice@example.com", Role::Requester).await;
    let bob_id = user(&pool, "bob@example.com", Role::Requester).await;
    let carol_id = user(&pool, "carol@example.com", Role::Requester).await;
    let ops = common::bearer_for(&state, ops_id, Role::Operator);
    let alice = common::bearer_for(&state, alice_id, Role::Requester);
    let bob = common::bearer_for(&state, bob_id, Role::Requester);
    let carol = common::bearer_for(&state, carol_id, Role::Requester);

    let (status, ticket) = call(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({ "ticket_type": "request", "title": "New laptop" })),
        &alice,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{ticket}");
    let ticket_id: Uuid = ticket["id"].as_str().unwrap().parse().unwrap();
    let base = format!("/api/v1/portal/tickets/{ticket_id}");
    let participants = format!("{base}/participants");

    let (status, _) = upload(
        &app,
        &ops,
        json!([{ "op": "PUT", "table": "ticket_comments", "id": Uuid::now_v7(), "data": {
            "ticket_id": ticket_id, "visibility": "internal", "body": "INTERNAL_SECRET"
        }}]),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Invalid emails and the owner's own email are rejected.
    for email in ["alice@example.com", "  ", "not-an-email"] {
        let (status, body) = call(
            &app,
            Method::POST,
            &participants,
            Some(json!({ "email": email })),
            &alice,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{email}: {body}");
    }

    // Adding answers alike whether or not an account uses the email, so it reveals nothing.
    let mut added = Vec::new();
    for email in [" Bob@Example.com ", "dave@example.com", "ops@example.com"] {
        let (status, body) = call(
            &app,
            Method::POST,
            &participants,
            Some(json!({ "email": email })),
            &alice,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{email}: {body}");
        let mut keys: Vec<_> = body.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["created_at", "email", "id"], "{email}");
        added.push(body);
    }
    assert_eq!(added[0]["email"], "bob@example.com");
    let bob_participant = added[0]["id"].as_str().unwrap().to_string();
    let (status, list) = call(&app, Method::GET, &participants, None, &alice).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["email"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["bob@example.com", "dave@example.com", "ops@example.com"]
    );
    assert!(!list.to_string().contains("display_name"));

    // Bob sees the shared ticket with public comments only, and can comment.
    let (status, list) = call(&app, Method::GET, "/api/v1/portal/tickets", None, &bob).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["items"][0]["id"], json!(ticket_id));
    let (status, detail) = call(&app, Method::GET, &base, None, &bob).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!detail.to_string().contains("INTERNAL_SECRET"));
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("{base}/comments"),
        Some(json!({ "body": "Me too" })),
        &bob,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // An account created later with an invited email reaches the ticket too.
    let dave_id = user(&pool, "dave@example.com", Role::Requester).await;
    let dave = common::bearer_for(&state, dave_id, Role::Requester);
    let (status, _) = call(&app, Method::GET, &base, None, &dave).await;
    assert_eq!(status, StatusCode::OK);

    // Cancelling and managing participants stay owner-only.
    for (method, uri, body) in [
        (Method::POST, format!("{base}/cancel"), None),
        (Method::GET, participants.clone(), None),
        (
            Method::POST,
            participants.clone(),
            Some(json!({ "email": "carol@example.com" })),
        ),
        (
            Method::DELETE,
            format!("{participants}/{bob_participant}"),
            None,
        ),
    ] {
        let (status, _) = call(&app, method.clone(), &uri, body, &bob).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}");
    }

    // Unrelated requesters see nothing.
    let (status, _) = call(&app, Method::GET, &base, None, &carol).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, list) = call(&app, Method::GET, "/api/v1/portal/tickets", None, &carol).await;
    assert_eq!(list["items"], json!([]));

    let remove = format!("{participants}/{bob_participant}");
    let (status, _) = call(&app, Method::DELETE, &remove, None, &alice).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(&app, Method::GET, &base, None, &bob).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&app, Method::DELETE, &remove, None, &alice).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let actions = audit_actions(&pool, ticket_id).await;
    assert!(
        actions.contains(&"participant_added".to_string()),
        "{actions:?}"
    );
    assert!(
        actions.contains(&"participant_removed".to_string()),
        "{actions:?}"
    );
}
