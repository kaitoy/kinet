mod common;

use axum::http::{Method, StatusCode};
use common::{call, upload};
use kinet_api::auth::Role;
use serde_json::{json, Value};
use uuid::Uuid;

#[sqlx::test(migrations = "./migrations")]
async fn admin_manages_groups_and_members(pool: sqlx::PgPool) {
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
    let req_id = common::create_local_user(
        &pool,
        "req@example.com",
        "Req",
        "ReqPassword123!",
        Role::Requester,
        true,
    )
    .await;
    let admin = common::bearer_for(&state, admin_id, Role::Admin);
    let ops = common::bearer_for(&state, ops_id, Role::Operator);

    // Operators cannot manage groups.
    let (status, _) = call(&app, Method::GET, "/api/v1/user-groups", None, &ops).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &app,
        Method::POST,
        "/api/v1/user-groups",
        Some(json!({ "name": "X", "slug": "x" })),
        &ops,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, group) = call(
        &app,
        Method::POST,
        "/api/v1/user-groups",
        Some(json!({ "name": " Infrastructure ", "slug": "infra", "description": "Servers" })),
        &admin,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{group}");
    assert_eq!(group["name"], "Infrastructure");
    assert_eq!(group["is_active"], true);
    assert_eq!(group["member_ids"], json!([]));
    let group_id = group["id"].as_str().unwrap().to_string();

    let (status, _) = call(
        &app,
        Method::POST,
        "/api/v1/user-groups",
        Some(json!({ "name": "Dup", "slug": "infra" })),
        &admin,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = call(
        &app,
        Method::POST,
        "/api/v1/user-groups",
        Some(json!({ "name": "Bad", "slug": "Bad Slug" })),
        &admin,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let member_uri = format!("/api/v1/user-groups/{group_id}/members/{ops_id}");
    let (status, group) = call(&app, Method::PUT, &member_uri, None, &admin).await;
    assert_eq!(status, StatusCode::OK, "{group}");
    assert_eq!(group["member_ids"], json!([ops_id]));
    // Idempotent re-add.
    let (status, group) = call(&app, Method::PUT, &member_uri, None, &admin).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(group["member_ids"], json!([ops_id]));

    // Requesters cannot join groups.
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/api/v1/user-groups/{group_id}/members/{req_id}"),
        None,
        &admin,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/api/v1/user-groups/{}/members/{ops_id}", Uuid::now_v7()),
        None,
        &admin,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, group) = call(
        &app,
        Method::PATCH,
        &format!("/api/v1/user-groups/{group_id}"),
        Some(json!({ "name": "Infra", "is_active": false })),
        &admin,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{group}");
    assert_eq!(group["name"], "Infra");
    assert_eq!(group["slug"], "infra");
    assert_eq!(group["is_active"], false);

    let (status, list) = call(&app, Method::GET, "/api/v1/user-groups", None, &admin).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["total"], 1);

    // Demoting a member to requester removes their memberships.
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{ops_id}"),
        Some(json!({ "role": "requester" })),
        &admin,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, list) = call(&app, Method::GET, "/api/v1/user-groups", None, &admin).await;
    assert_eq!(list["items"][0]["member_ids"], json!([]));

    let (status, group) = call(&app, Method::DELETE, &member_uri, None, &admin).await;
    assert_eq!(status, StatusCode::OK, "{group}");
}

#[sqlx::test(migrations = "./migrations")]
async fn sync_upload_assigns_groups_with_audit_conflicts_and_search(pool: sqlx::PgPool) {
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

    let mut group_ids = Vec::new();
    for slug in ["infra", "network", "retired"] {
        let (_, group) = call(
            &app,
            Method::POST,
            "/api/v1/user-groups",
            Some(json!({ "name": slug, "slug": slug })),
            &admin,
        )
        .await;
        group_ids.push(group["id"].as_str().unwrap().to_string());
    }
    let (infra, network, retired) = (&group_ids[0], &group_ids[1], &group_ids[2]);
    call(
        &app,
        Method::PATCH,
        &format!("/api/v1/user-groups/{retired}"),
        Some(json!({ "is_active": false })),
        &admin,
    )
    .await;

    let ticket_id = Uuid::now_v7();
    let put = |group: &str| {
        json!({
            "op": "PUT", "table": "tickets", "id": ticket_id,
            "data": { "ticket_type": "incident", "title": "Disk full", "requester_email": "ops@example.com", "assignee_group_id": group }
        })
    };
    // Unknown and inactive groups are rejected on create.
    let (status, _) = upload(&app, &ops, put(&Uuid::now_v7().to_string())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = upload(&app, &ops, put(retired)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = upload(&app, &ops, put(infra)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let created_diff: Value = sqlx::query_scalar(
        "SELECT diffs FROM ticket_audit_logs WHERE ticket_id = $1 AND action = 'created'",
    )
    .bind(ticket_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(created_diff["assignee_group_id"]["after"], json!(infra));

    let patch = |expected: i32, prev: &str, next: Value| {
        json!({
            "op": "PATCH", "table": "tickets", "id": ticket_id, "expected_version": expected,
            "data": { "assignee_group_id": next }, "previous": { "assignee_group_id": prev }
        })
    };
    let (status, body) = upload(&app, &ops, patch(1, infra, json!(network))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let updated_diff: Value = sqlx::query_scalar(
        "SELECT diffs FROM ticket_audit_logs WHERE ticket_id = $1 AND action = 'updated'",
    )
    .bind(ticket_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        updated_diff["assignee_group_id"],
        json!({ "before": infra, "after": network })
    );

    // A stale client changing the same field conflicts.
    let (status, body) = upload(&app, &ops, patch(1, infra, Value::Null)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    // Reassigning to an inactive group is rejected.
    let (status, _) = upload(&app, &ops, patch(2, network, json!(retired))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = call(
        &app,
        Method::GET,
        &format!("/api/v1/tickets/search?q=assignee_group_id:eq:{network}"),
        None,
        &ops,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"][0]["assignee_group_id"], json!(network));
    let (_, body) = call(
        &app,
        Method::GET,
        "/api/v1/tickets/search?q=assignee_group_id:eq:unassigned",
        None,
        &ops,
    )
    .await;
    assert_eq!(body["items"], json!([]));
    let (status, _) = call(
        &app,
        Method::GET,
        "/api/v1/tickets/search?q=assignee_group_id:eq:nope",
        None,
        &ops,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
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
        let body = json!({ "name": name, "slug": slug });
        let (status, created) = call(
            &app,
            Method::POST,
            "/api/v1/user-groups",
            Some(body),
            &admin,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
    }

    let list = async |query: &str| {
        let uri = format!("/api/v1/user-groups?{query}");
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

    for bad in ["limit=0", "bogus=1", "q=nope:eq:1"] {
        let (status, _) = list(bad).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
}
