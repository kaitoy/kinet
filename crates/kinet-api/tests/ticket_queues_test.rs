mod common;

use axum::http::{Method, StatusCode};
use axum::Router;
use kinet_api::auth::Role;
use serde_json::{json, Value};

async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
    auth: &str,
) -> (StatusCode, Value) {
    let resp = common::send_request(app, method, uri, body, Some(auth), None).await;
    let (status, _, body) = common::read_response_json(resp).await;
    (status, body)
}

#[sqlx::test(migrations = "./migrations")]
async fn admin_manages_ticket_queues(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin@example.com",
        "Admin",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let ops_id = common::create_local_user(
        &pool,
        "ops@example.com",
        "Ops",
        "OpsPass123!",
        Role::Operator,
        true,
    )
    .await;
    let admin = common::bearer_for(&state, admin_id, Role::Admin);
    let ops = common::bearer_for(&state, ops_id, Role::Operator);

    // Operators cannot manage queues.
    let (status, _) = call(&app, Method::GET, "/api/v1/ticket-queues", None, &ops).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &app,
        Method::POST,
        "/api/v1/ticket-queues",
        Some(json!({ "name": "X" })),
        &ops,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, global) = call(
        &app,
        Method::POST,
        "/api/v1/ticket-queues",
        Some(json!({
            "name": " Open incidents ",
            "filter_definition": { "ticketType": "incident", "assigneeId": "unassigned" },
            "display_order": 2
        })),
        &admin,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{global}");
    assert_eq!(global["name"], "Open incidents");
    assert_eq!(global["group_id"], Value::Null);
    assert_eq!(global["filter_definition"]["ticketType"], "incident");
    let global_id = global["id"].as_str().unwrap().to_string();

    // Unknown groups and unknown or invalid filter keys are rejected.
    let (_, group) = call(
        &app,
        Method::POST,
        "/api/v1/user-groups",
        Some(json!({ "name": "Infra", "slug": "infra" })),
        &admin,
    )
    .await;
    let group_id = group["id"].as_str().unwrap().to_string();
    for body in [
        json!({ "name": "Q", "group_id": "01950000-0000-7000-8000-0000000000ff" }),
        json!({ "name": "Q", "filter_definition": { "sort": "updated_at" } }),
        json!({ "name": "Q", "filter_definition": { "ticketType": "bug" } }),
    ] {
        let (status, err) = call(
            &app,
            Method::POST,
            "/api/v1/ticket-queues",
            Some(body.clone()),
            &admin,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body} -> {err}");
    }

    let (status, scoped) = call(
        &app,
        Method::POST,
        "/api/v1/ticket-queues",
        Some(json!({ "name": "Infra backlog", "group_id": group_id })),
        &admin,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{scoped}");
    assert_eq!(scoped["filter_definition"], json!({}));
    let scoped_id = scoped["id"].as_str().unwrap().to_string();

    // Omitting group_id keeps the group; an explicit null makes the queue global.
    let (status, renamed) = call(
        &app,
        Method::PATCH,
        &format!("/api/v1/ticket-queues/{scoped_id}"),
        Some(json!({ "description": "Infra only" })),
        &admin,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["group_id"], group_id.as_str());
    let (status, updated) = call(
        &app,
        Method::PATCH,
        &format!("/api/v1/ticket-queues/{scoped_id}"),
        Some(json!({ "group_id": null, "is_active": false, "filter_definition": { "priority": "high" } })),
        &admin,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["group_id"], Value::Null);
    assert_eq!(updated["is_active"], false);
    assert_eq!(updated["filter_definition"], json!({ "priority": "high" }));
    assert_eq!(updated["name"], "Infra backlog");

    let (status, list) = call(&app, Method::GET, "/api/v1/ticket-queues", None, &admin).await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [scoped_id.as_str(), global_id.as_str()],
        "ordered by display_order"
    );

    let uri = format!("/api/v1/ticket-queues/{global_id}");
    let resp = common::send_request(&app, Method::DELETE, &uri, None, Some(&admin), None).await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    let resp = common::send_request(&app, Method::DELETE, &uri, None, Some(&admin), None).await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}
