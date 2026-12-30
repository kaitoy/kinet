mod common;

use axum::http::{Method, StatusCode};
use common::call;
use kinet_api::auth::Role;
use serde_json::{json, Value};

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
        "OpsPassword123!",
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
    let ids: Vec<&str> = list["items"]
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

#[sqlx::test(migrations = "./migrations")]
async fn lists_are_paged_filtered_and_sorted(pool: sqlx::PgPool) {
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
    let admin = common::bearer_for(&state, admin_id, Role::Admin);
    for (name, slug) in [("alpha", "a"), ("Bravo", "b"), ("charlie", "c")] {
        let body = json!({ "name": name, "description": slug });
        let (status, created) = call(
            &app,
            Method::POST,
            "/api/v1/ticket-queues",
            Some(body),
            &admin,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
    }

    let list = async |query: &str| {
        let uri = format!("/api/v1/ticket-queues?{query}");
        call(&app, Method::GET, &uri, None, &admin).await
    };
    let names = |page: &Value| -> Vec<String> {
        let items = page["items"].as_array().unwrap();
        items
            .iter()
            .map(|item| item["name"].as_str().unwrap().to_string())
            .collect()
    };

    let (_, first) = list("limit=2").await;
    assert_eq!(names(&first), ["alpha", "Bravo"]);
    assert_eq!(
        (&first["total"], &first["limit"], &first["offset"]),
        (&json!(3), &json!(2), &json!(0))
    );
    let (_, second) = list("limit=2&offset=2").await;
    assert_eq!(names(&second), ["charlie"]);
    let (_, found) = list("s=-name&q=name:like:RAV").await;
    assert_eq!(
        (names(&found), &found["total"]),
        (vec!["Bravo".into()], &json!(1))
    );

    // "Not this group" includes the queues without a group.
    let (_, others) = list("q=group_id:ne:01950000-0000-7000-8000-0000000000ff").await;
    assert_eq!(others["total"], 3);
    let (status, _) = list("q=name:like:%00").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Every queue has the same display order, so only the tie-breaker keeps pages apart.
    let mut seen = std::collections::HashSet::new();
    for offset in 0..3 {
        let (_, page) = list(&format!("s=display_order&limit=1&offset={offset}")).await;
        seen.insert(page["items"][0]["id"].to_string());
    }
    assert_eq!(seen.len(), 3);

    for bad in ["limit=0", "bogus=1", "q=nope:eq:1"] {
        let (status, _) = list(bad).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
}
