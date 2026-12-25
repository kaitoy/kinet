//! Tenant isolation: two tenants hold the same emails and the same kinds of data, and nothing
//! of one may be read, changed, or referenced by the other.

mod common;

use axum::http::{Method, StatusCode};
use axum::Router;
use kinet_api::auth::{Role, DEFAULT_TENANT_ID};
use kinet_api::AppState;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

const PASSWORD: &str = "SamePassword123!";

struct Tenant {
    id: Uuid,
    admin: Uuid,
    operator: Uuid,
    requester: Uuid,
    admin_auth: String,
    operator_auth: String,
    requester_auth: String,
}

/// Creates (or reuses the default) tenant with one user per role; emails are equal across tenants.
async fn tenant(pool: &PgPool, state: &AppState, slug: &str) -> Tenant {
    let id = if slug == "default" {
        DEFAULT_TENANT_ID
    } else {
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO tenants (id, slug, display_name) VALUES ($1, $2, $2)")
            .bind(id)
            .bind(slug)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("SELECT seed_tenant_ticket_fields($1)")
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
        id
    };
    let mut users = Vec::new();
    for role in [Role::Admin, Role::Operator, Role::Requester] {
        let user = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO users (id, tenant_id, display_name, email, role) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(user)
        .bind(id)
        .bind(format!("{slug} {role}"))
        .bind(format!("{role}@example.com"))
        .bind(role.as_str())
        .execute(pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO user_credentials (user_id, password_hash) VALUES ($1, $2)")
            .bind(user)
            .bind(kinet_api::auth::password::hash_password(PASSWORD).unwrap())
            .execute(pool)
            .await
            .unwrap();
        let token = state.jwt.issue_access_token(user, role, id).unwrap();
        users.push((user, format!("Bearer {token}")));
    }
    let [(admin, admin_auth), (operator, operator_auth), (requester, requester_auth)] =
        <[_; 3]>::try_from(users).unwrap();
    Tenant {
        id,
        admin,
        operator,
        requester,
        admin_auth,
        operator_auth,
        requester_auth,
    }
}

async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
    auth: &str,
) -> (StatusCode, Value) {
    let resp = common::send_request(app, method, uri, body, Some(auth), None).await;
    let (status, _, json) = common::read_response_json(resp).await;
    (status, json)
}

async fn upload(app: &Router, auth: &str, op: Value) -> (StatusCode, Value) {
    let body = json!({ "ops": [op] });
    call(app, Method::POST, "/api/v1/sync/upload", Some(body), auth).await
}

async fn create_incident(app: &Router, t: &Tenant, id: Uuid, title: &str) -> String {
    let (status, body) = upload(
        app,
        &t.operator_auth,
        json!({ "op": "PUT", "table": "tickets", "id": id, "data": {
            "ticket_type": "incident", "title": title, "requester_id": t.requester,
        }}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["ticket_keys"][id.to_string()]
        .as_str()
        .unwrap()
        .to_string()
}

fn uuid_of(value: &Value) -> Uuid {
    Uuid::parse_str(value.as_str().unwrap()).unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn login_resolves_the_account_inside_the_named_tenant(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let a = tenant(&pool, &state, "default").await;
    let b = tenant(&pool, &state, "acme").await;

    let login = |tenant: Value| {
        let app = app.clone();
        async move {
            let body =
                json!({ "tenant": tenant, "email": "operator@example.com", "password": PASSWORD });
            let resp = common::send_request(
                &app,
                Method::POST,
                "/api/v1/auth/login",
                Some(body),
                None,
                None,
            )
            .await;
            common::read_response_json(resp).await
        }
    };

    let (status, _, body) = login(json!("default")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(uuid_of(&body["user"]["id"]), a.operator);
    let (status, headers, body) = login(json!(" ACME ")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(uuid_of(&body["user"]["id"]), b.operator);
    let token = body["access_token"].as_str().unwrap();
    assert_eq!(
        state.jwt.verify_access_token(token).unwrap().tenant_id,
        b.id
    );
    let cookie = common::extract_cookie_value(&headers, "kinet_refresh").unwrap();

    for missing in [json!("nope"), json!(""), Value::Null] {
        assert_eq!(login(missing).await.0, StatusCode::UNAUTHORIZED);
    }

    // Disabling a tenant blocks sign-in and ends its sessions at the next refresh.
    sqlx::query("UPDATE tenants SET is_active = FALSE WHERE id = $1")
        .bind(b.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(login(json!("acme")).await.0, StatusCode::FORBIDDEN);
    let refresh = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={cookie}")),
    )
    .await;
    assert_eq!(refresh.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "./migrations")]
async fn records_of_another_tenant_are_not_found(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let a = tenant(&pool, &state, "default").await;
    let b = tenant(&pool, &state, "acme").await;

    // Tenant A owns one of everything.
    let (incident, comment, link, peer) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    assert_eq!(create_incident(&app, &a, incident, "A one").await, "INC-1");
    assert_eq!(create_incident(&app, &a, peer, "A two").await, "INC-2");
    for op in [
        json!({ "op": "PUT", "table": "ticket_comments", "id": comment, "data": {
            "ticket_id": incident, "visibility": "public", "body": "secret" } }),
        json!({ "op": "PUT", "table": "ticket_links", "id": link, "data": {
            "source_ticket_id": incident, "target_ticket_id": peer, "link_type": "related_to" } }),
    ] {
        let (status, body) = upload(&app, &a.operator_auth, op).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (_, group) = call(
        &app,
        Method::POST,
        "/api/v1/user-groups",
        Some(json!({ "name": "Net", "slug": "net" })),
        &a.admin_auth,
    )
    .await;
    let group = uuid_of(&group["id"]);
    let (_, queue) = call(
        &app,
        Method::POST,
        "/api/v1/ticket-queues",
        Some(json!({ "name": "Q", "filter_definition": {} })),
        &a.admin_auth,
    )
    .await;
    let queue = uuid_of(&queue["id"]);
    let (field, option): (Uuid, Uuid) = sqlx::query_as(
        "SELECT f.id, o.id FROM ticket_field_definitions f
         JOIN ticket_field_options o ON o.field_definition_id = f.id
         WHERE f.tenant_id = $1 AND f.field_key = 'severity' LIMIT 1",
    )
    .bind(a.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let attachment = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO ticket_attachments (id, tenant_id, ticket_id, uploaded_by, visibility,
             filename, content_type, size_bytes, storage_key, sha256)
         VALUES ($1, $2, $3, $4, 'public', 'f.txt', 'text/plain', 1, 'k', 'x')",
    )
    .bind(attachment)
    .bind(a.id)
    .bind(incident)
    .bind(a.operator)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO user_avatars (user_id, content_type, data) VALUES ($1, 'image/png', 'x')",
    )
    .bind(a.operator)
    .execute(&pool)
    .await
    .unwrap();

    // Tenant B reaches none of it by ID.
    let some_label = || Some(json!({ "label": "Taken over" }));
    let some_name = || Some(json!({ "name": "Taken over" }));
    let upload_req = json!({ "filename": "f.txt", "size_bytes": 1, "visibility": "public" });
    let cases = [
        (Method::GET, format!("/api/v1/tickets/{incident}"), None),
        (
            Method::GET,
            format!("/api/v1/tickets/{incident}/audit-logs"),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/tickets/{incident}/reopen"),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/tickets/{incident}/attachments/uploads"),
            Some(upload_req),
        ),
        (
            Method::GET,
            format!("/api/v1/attachments/{attachment}/download"),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/attachments/{attachment}/download-link"),
            None,
        ),
        (
            Method::DELETE,
            format!("/api/v1/attachments/{attachment}"),
            None,
        ),
        (
            Method::PATCH,
            format!("/api/v1/user-groups/{group}"),
            some_name(),
        ),
        (
            Method::PUT,
            format!("/api/v1/user-groups/{group}/members/{}", b.operator),
            None,
        ),
        (
            Method::DELETE,
            format!("/api/v1/user-groups/{group}/members/{}", a.operator),
            None,
        ),
        (
            Method::PATCH,
            format!("/api/v1/ticket-queues/{queue}"),
            some_name(),
        ),
        (
            Method::DELETE,
            format!("/api/v1/ticket-queues/{queue}"),
            None,
        ),
        (
            Method::PATCH,
            format!("/api/v1/users/{}", a.operator),
            Some(json!({ "is_active": false })),
        ),
        (
            Method::POST,
            format!("/api/v1/users/{}/reset-password", a.operator),
            Some(json!({ "password": "Hijacked12345!" })),
        ),
        (
            Method::GET,
            format!("/api/v1/users/{}/avatar", a.operator),
            None,
        ),
        (
            Method::PATCH,
            format!("/api/v1/schema/fields/{field}"),
            some_label(),
        ),
        (
            Method::DELETE,
            format!("/api/v1/schema/fields/{field}"),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/schema/fields/{field}/options"),
            Some(json!({ "option_key": "sev9", "label": "Sev9" })),
        ),
        (
            Method::POST,
            format!("/api/v1/schema/fields/{field}/options/reorder"),
            Some(json!({ "option_ids": [option] })),
        ),
        (
            Method::PATCH,
            format!("/api/v1/schema/options/{option}"),
            some_label(),
        ),
        (
            Method::DELETE,
            format!("/api/v1/schema/options/{option}"),
            None,
        ),
    ];
    for (method, uri, body) in cases {
        let (status, json) = call(&app, method.clone(), &uri, body, &b.admin_auth).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}: {json}");
    }

    // Nor through the sync upload, whether as the target or as a reference.
    let own = Uuid::now_v7();
    assert_eq!(create_incident(&app, &b, own, "B one").await, "INC-1");
    let new_id = Uuid::now_v7();
    let ops = [
        json!({ "op": "PUT", "table": "tickets", "id": incident, "data": {
            "ticket_type": "incident", "title": "x", "requester_id": b.requester } }),
        json!({ "op": "PATCH", "table": "tickets", "id": incident, "data": { "title": "x" } }),
        json!({ "op": "PATCH", "table": "tickets", "id": own, "data": { "assignee_id": a.operator } }),
        json!({ "op": "PATCH", "table": "tickets", "id": own, "data": { "assignee_group_id": group } }),
        json!({ "op": "PATCH", "table": "tickets", "id": own, "data": { "requester_id": a.requester } }),
        json!({ "op": "PUT", "table": "ticket_comments", "id": new_id, "data": {
            "ticket_id": incident, "visibility": "public", "body": "x" } }),
        json!({ "op": "PATCH", "table": "ticket_comments", "id": comment, "data": { "body": "x" } }),
        json!({ "op": "PUT", "table": "ticket_links", "id": new_id, "data": {
            "source_ticket_id": own, "target_ticket_id": incident, "link_type": "related_to" } }),
        json!({ "op": "PUT", "table": "ticket_watchers", "id": new_id, "data": {
            "ticket_id": incident, "user_id": b.operator, "role": "watcher" } }),
    ];
    for op in ops {
        let (status, json) = upload(&app, &b.operator_auth, op.clone()).await;
        assert!(
            matches!(status, StatusCode::NOT_FOUND | StatusCode::BAD_REQUEST),
            "{op} -> {status} {json}"
        );
    }
    // Deleting an unknown link is an idempotent success, but must not touch tenant A's link.
    upload(
        &app,
        &b.operator_auth,
        json!({ "op": "DELETE", "table": "ticket_links", "id": link }),
    )
    .await;

    let untouched: (String, String, i64) = sqlx::query_as(
        "SELECT t.title, c.body, (SELECT COUNT(*) FROM ticket_links)
         FROM tickets t JOIN ticket_comments c ON c.ticket_id = t.id WHERE t.id = $1",
    )
    .bind(incident)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(untouched, ("A one".into(), "secret".into(), 1));

    // Lists and lookups hold only the caller's tenant.
    let (_, found) = call(
        &app,
        Method::GET,
        "/api/v1/tickets/search",
        None,
        &b.admin_auth,
    )
    .await;
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(uuid_of(&found["items"][0]["id"]), own);
    let (_, users) = call(&app, Method::GET, "/api/v1/users", None, &b.admin_auth).await;
    assert_eq!(users["total"], 3, "{users}");
    for uri in ["/api/v1/user-groups", "/api/v1/ticket-queues"] {
        let (_, items) = call(&app, Method::GET, uri, None, &b.admin_auth).await;
        assert_eq!(items, json!([]), "{uri}");
    }
    let ids = Some(json!({ "ids": [a.operator, incident] }));
    for uri in [
        "/api/v1/users/resolve-names",
        "/api/v1/tickets/resolve-names",
    ] {
        let (status, names) = call(&app, Method::POST, uri, ids.clone(), &b.admin_auth).await;
        assert_eq!((status, names), (StatusCode::OK, json!([])), "{uri}");
    }
    let (_, schema) = call(&app, Method::GET, "/api/v1/schema", None, &b.admin_auth).await;
    assert_eq!(schema["fields"].as_array().unwrap().len(), 31);
    assert!(!schema.to_string().contains(&field.to_string()));

    // Creating a ticket alerts operators of its own tenant only.
    let crossed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications n
         JOIN users u ON u.id = n.user_id JOIN tickets t ON t.id = n.ticket_id
         WHERE u.tenant_id <> t.tenant_id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(crossed, 0);

    // The last admin of a tenant is protected even while other tenants have admins.
    let demote = Some(json!({ "role": "operator" }));
    let uri = format!("/api/v1/users/{}", b.admin);
    let (status, _) = call(&app, Method::PATCH, &uri, demote, &b.admin_auth).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_ne!(a.admin, b.admin);
}

#[sqlx::test(migrations = "./migrations")]
async fn equal_emails_do_not_connect_tenants(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let a = tenant(&pool, &state, "default").await;
    let b = tenant(&pool, &state, "acme").await;

    // A shared portal ticket in A names an email that also has an account in B.
    let (status, ticket) = call(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({ "ticket_type": "request", "title": "Laptop", "description": "" })),
        &a.requester_auth,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{ticket}");
    let ticket_id = uuid_of(&ticket["id"]);
    sqlx::query(
        "INSERT INTO ticket_watchers (id, tenant_id, ticket_id, email, role)
         VALUES ($1, $2, $3, 'requester@example.com', 'participant')",
    )
    .bind(Uuid::now_v7())
    .bind(a.id)
    .bind(ticket_id)
    .execute(&pool)
    .await
    .unwrap();
    let (_, list) = call(
        &app,
        Method::GET,
        "/api/v1/portal/tickets",
        None,
        &b.requester_auth,
    )
    .await;
    assert_eq!(list["items"], json!([]), "{list}");
    let uri = format!("/api/v1/portal/tickets/{ticket_id}");
    let (status, _) = call(&app, Method::GET, &uri, None, &b.requester_auth).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let comment = Some(json!({ "body": "hi" }));
    let uri = format!("{uri}/comments");
    let (status, _) = call(&app, Method::POST, &uri, comment, &b.requester_auth).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // An email-only requester resolves to, and is later linked to, an account of the same tenant.
    let shadow = Uuid::now_v7();
    let (status, body) = upload(
        &app,
        &a.operator_auth,
        json!({ "op": "PUT", "table": "tickets", "id": shadow, "data": {
            "ticket_type": "request", "title": "Shadow", "requester_email": "new@example.com" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let new_user = Some(json!({
        "display_name": "New", "email": "new@example.com", "role": "requester",
        "password": "NewUserPass123!"
    }));
    for (t, linked) in [(&b, false), (&a, true)] {
        let (status, user) = call(
            &app,
            Method::POST,
            "/api/v1/users",
            new_user.clone(),
            &t.admin_auth,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{user}");
        let requester: Option<Uuid> =
            sqlx::query_scalar("SELECT requester_id FROM tickets WHERE id = $1")
                .bind(shadow)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(requester, linked.then(|| uuid_of(&user["id"])));
    }

    // The database itself refuses a reference into another tenant.
    let err = sqlx::query("UPDATE tickets SET assignee_id = $1 WHERE id = $2")
        .bind(b.operator)
        .bind(ticket_id)
        .execute(&pool)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("tickets_assignee_id_fkey"),
        "{err}"
    );
}
