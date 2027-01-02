//! Tenant isolation: two tenants hold the same emails and the same kinds of data, and nothing
//! of one may be read, changed, or referenced by the other.

mod common;

use axum::http::{header, Method, StatusCode};
use axum::Router;
use common::{call, upload, Session};
use kinet_api::auth::{Role, DEFAULT_TENANT_ID};
use kinet_api::notifications::worker::is_outbox_recipient_eligible;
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

/// Inserts the metadata of a public file that the tenant's operator attached to `ticket`.
async fn insert_attachment(pool: &PgPool, tenant: &Tenant, ticket: Uuid) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO ticket_attachments (id, tenant_id, ticket_id, uploaded_by, visibility,
             filename, content_type, size_bytes, storage_key, sha256)
         VALUES ($1, $2, $3, $4, 'public', 'f.txt', 'text/plain', 1, 'k', 'x')",
    )
    .bind(id)
    .bind(tenant.id)
    .bind(ticket)
    .bind(tenant.operator)
    .execute(pool)
    .await
    .unwrap();
    id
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
        let user = common::create_tenant_user(
            pool,
            id,
            &format!("{role}@example.com"),
            &format!("{slug} {role}"),
            PASSWORD,
            role,
            true,
        )
        .await;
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
        Some(b.id)
    );
    let cookie = common::extract_cookie_value(&headers, "kinet_refresh").unwrap();

    for missing in [json!("nope"), json!(""), Value::Null] {
        assert_eq!(login(missing).await.0, StatusCode::UNAUTHORIZED);
    }

    // The API docs accept the refresh cookie, but only while the tenant is active.
    let cookie_header = format!("kinet_refresh={cookie}");
    let docs = || {
        common::send_request(
            &app,
            Method::GET,
            "/openapi.json",
            None,
            None,
            Some(&cookie_header),
        )
    };
    assert_eq!(docs().await.status(), StatusCode::OK);

    // Disabling a tenant blocks sign-in, immediately rejects unexpired access tokens, and ends sessions.
    sqlx::query("UPDATE tenants SET is_active = FALSE WHERE id = $1")
        .bind(b.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(login(json!("acme")).await.0, StatusCode::FORBIDDEN);
    assert_eq!(docs().await.status(), StatusCode::UNAUTHORIZED);
    let (stale_bearer_status, _) = call(
        &app,
        Method::GET,
        "/api/v1/tickets/search",
        None,
        &format!("Bearer {token}"),
    )
    .await;
    assert_eq!(stale_bearer_status, StatusCode::UNAUTHORIZED);
    let refresh = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&cookie_header),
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
    let policy_body = |approver: Uuid| {
        json!({
            "name": "CAB", "ticket_type": "change_request", "trigger_status": "submitted",
            "gated_statuses": ["scheduled"], "quorum_mode": "any",
            "approver_user_ids": [approver],
        })
    };
    let (_, policy) = call(
        &app,
        Method::POST,
        "/api/v1/approval-policies",
        Some(policy_body(a.operator)),
        &a.admin_auth,
    )
    .await;
    let policy = uuid_of(&policy["id"]);
    let change = Uuid::now_v7();
    let op = json!({ "op": "PUT", "table": "tickets", "id": change, "data": {
        "ticket_type": "change_request", "title": "A change", "status": "submitted",
        "requester_id": a.requester } });
    let (status, body) = upload(&app, &a.operator_auth, op).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let approval: Uuid = sqlx::query_scalar("SELECT id FROM ticket_approvals")
        .fetch_one(&pool)
        .await
        .unwrap();
    let ad_hoc = json!({
        "title": "x", "gated_statuses": ["scheduled"], "quorum_mode": "any",
        "approver_user_ids": [b.operator],
    });
    let (field, option): (Uuid, Uuid) = sqlx::query_as(
        "SELECT f.id, o.id FROM ticket_field_definitions f
         JOIN ticket_field_options o ON o.field_definition_id = f.id
         WHERE f.tenant_id = $1 AND f.field_key = 'severity' LIMIT 1",
    )
    .bind(a.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let attachment = insert_attachment(&pool, &a, incident).await;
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
            format!("/api/v1/tickets/{incident}/comments"),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/tickets/{incident}/attachments"),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/tickets/{incident}/links"),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/tickets/{incident}/watchers"),
            None,
        ),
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
            format!("/api/v1/tickets/{incident}/suggestions"),
            Some(json!({ "ticket_type": "incident", "title": "Cross-tenant probe" })),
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
            Method::PUT,
            format!("/api/v1/approval-policies/{policy}"),
            Some(policy_body(b.operator)),
        ),
        (
            Method::DELETE,
            format!("/api/v1/approval-policies/{policy}"),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/tickets/{change}/approvals"),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/tickets/{change}/approvals"),
            Some(ad_hoc),
        ),
        (
            Method::POST,
            format!("/api/v1/tickets/{change}/approvals/override"),
            Some(json!({ "reason": "x" })),
        ),
        (
            Method::POST,
            format!("/api/v1/approvals/{approval}/decide"),
            Some(json!({ "decision": "approve" })),
        ),
        (
            Method::POST,
            format!("/api/v1/approvals/{approval}/cancel"),
            None,
        ),
        (
            Method::PUT,
            format!("/api/v1/approvals/{approval}/approvers"),
            Some(json!({ "approver_user_ids": [b.operator] })),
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

    // Tenant A's users cannot approve for tenant B, and its approvals are not listed there.
    let (status, _) = call(
        &app,
        Method::POST,
        "/api/v1/approval-policies",
        Some(policy_body(a.operator)),
        &b.admin_auth,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/api/v1/portal/approvals/{approval}/decide"),
        Some(json!({ "decision": "approve" })),
        &b.requester_auth,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, mine) = call(
        &app,
        Method::GET,
        "/api/v1/portal/approvals",
        None,
        &b.requester_auth,
    )
    .await;
    assert_eq!(mine["total"], 0);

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
    for uri in [
        "/api/v1/user-groups",
        "/api/v1/ticket-queues",
        "/api/v1/approval-policies",
    ] {
        let (_, items) = call(&app, Method::GET, uri, None, &b.admin_auth).await;
        assert_eq!(items["items"], json!([]), "{uri}");
        assert_eq!(items["total"], 0, "{uri}");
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

#[sqlx::test(migrations = "./migrations")]
async fn a_subdomain_signs_in_to_its_own_tenant_only(pool: PgPool) {
    let (app, state) = common::test_app_with_public_url(pool.clone());
    let a = tenant(&pool, &state, "default").await;
    let b = tenant(&pool, &state, "acme").await;

    let login = json!({ "tenant": "default", "email": "admin@example.com", "password": PASSWORD });
    for (host, slug, user) in [
        ("kinet.example.com", Value::Null, Some(a.admin)),
        ("acme.kinet.example.com", json!("acme"), Some(b.admin)),
        // A reserved name is another main address, so the typed tenant counts.
        ("www.kinet.example.com", Value::Null, Some(a.admin)),
        // An unknown subdomain looks like any other and falls back to no tenant.
        ("nope.kinet.example.com", json!("nope"), None),
    ] {
        let uri = "/api/v1/auth/login-options";
        let headers = [(axum::http::header::HOST, host)];
        let resp =
            common::send_request_with_headers(&app, Method::GET, uri, None, headers.clone()).await;
        let (_, _, options) = common::read_response_json(resp).await;
        assert_eq!(options["tenant"], slug, "{host}");
        let uri = "/api/v1/auth/login";
        let body = Some(login.clone());
        let resp = common::send_request_with_headers(&app, Method::POST, uri, body, headers).await;
        let (status, _, body) = common::read_response_json(resp).await;
        match user {
            Some(id) => assert_eq!(uuid_of(&body["user"]["id"]), id, "{host}"),
            None => assert_eq!(status, StatusCode::UNAUTHORIZED, "{host}"),
        }
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn outgoing_emails_stay_inside_the_tenant(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let a = tenant(&pool, &state, "default").await;
    let b = tenant(&pool, &state, "acme").await;
    common::enable_smtp(&pool).await;

    // Creating a ticket queues an email to the tenant's other workbench user, its admin.
    let ticket = Uuid::now_v7();
    create_incident(&app, &a, ticket, "A one").await;
    let (email, owner, recipient): (Uuid, Uuid, Uuid) =
        sqlx::query_as("SELECT id, tenant_id, recipient_user_id FROM notification_outbox")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((owner, recipient), (a.id, a.admin));
    sqlx::query("UPDATE notification_outbox SET status = 'failed'")
        .execute(&pool)
        .await
        .unwrap();

    let list = "/api/v1/admin/notifications/outbox";
    let item = format!("{list}/{email}");
    let retry = format!("{item}/retry");
    for (t, count) in [(&a, 1), (&b, 0)] {
        let (_, body) = call(&app, Method::GET, list, None, &t.admin_auth).await;
        assert_eq!(body["total"], count, "{body}");
        assert_eq!(body["failed_count"], count, "{body}");
        assert_eq!(body["items"].as_array().unwrap().len(), count, "{body}");
    }
    for (method, uri) in [
        (Method::GET, &item),
        (Method::POST, &retry),
        (Method::DELETE, &item),
    ] {
        let (status, body) = call(&app, method.clone(), uri, None, &b.admin_auth).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}: {body}");
    }

    // A disabled tenant's users get no more emails.
    for active in [true, false] {
        sqlx::query("UPDATE tenants SET is_active = $1 WHERE id = $2")
            .bind(active)
            .bind(a.id)
            .execute(&pool)
            .await
            .unwrap();
        let eligible = is_outbox_recipient_eligible(
            &pool,
            Some(a.admin),
            Some(ticket),
            "ticket_created",
            "admin@example.com",
        )
        .await
        .unwrap();
        assert_eq!(eligible, active);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn email_verification_tokens_stay_scoped_to_their_tenant(pool: PgPool) {
    let config = common::config_with_public_url();
    let mail = std::sync::Arc::new(common::MockEmailSender::new());
    let (app, state) = common::test_app_with_email_sender(pool.clone(), config, mail.clone());
    common::enable_smtp(&pool).await;

    let a = tenant(&pool, &state, "default").await;
    let b = tenant(&pool, &state, "acme").await;

    // Both tenants create an operator with the exact same email address.
    let create_payload = json!({
        "display_name": "Shared Email Op",
        "email": "shared-verify@example.com",
        "role": "operator",
        "password": "SharedPassword123!"
    });
    let (st_a, user_a) = call(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(create_payload.clone()),
        &a.admin_auth,
    )
    .await;
    assert_eq!(st_a, StatusCode::CREATED, "{user_a}");
    assert_eq!(user_a["email_verified"], false);
    let user_a_id = uuid_of(&user_a["id"]);

    let (st_b, user_b) = call(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(create_payload),
        &b.admin_auth,
    )
    .await;
    assert_eq!(st_b, StatusCode::CREATED, "{user_b}");
    assert_eq!(user_b["email_verified"], false);
    let user_b_id = uuid_of(&user_b["id"]);

    let sent = mail.sent_messages();
    assert_eq!(sent.len(), 2, "expected one verification email per tenant");
    let token_a = sent[0]
        .message
        .body
        .lines()
        .find_map(|line| line.strip_prefix("https://kinet.example.com/verify-email#"))
        .expect("token a in email")
        .to_string();

    // Redeeming tenant A's token verifies ONLY tenant A's user, never tenant B's user.
    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/verify-email",
        Some(json!({ "token": token_a })),
        None,
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let a_verified: bool =
        sqlx::query_scalar("SELECT email_verified_at IS NOT NULL FROM users WHERE id = $1")
            .bind(user_a_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let b_verified: bool =
        sqlx::query_scalar("SELECT email_verified_at IS NOT NULL FROM users WHERE id = $1")
            .bind(user_b_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(a_verified);
    assert!(!b_verified);
}

/// While another transaction holds the `incident` counter, an upload that lists `request` first
/// must wait without holding the `request` counter; taking it would allow a deadlock.
#[sqlx::test(migrations = "./migrations")]
async fn uploads_lock_ticket_counters_in_a_fixed_order(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let t = tenant(&pool, &state, "default").await;
    let lock = "SELECT last_number FROM ticket_counters
                WHERE tenant_id = $1 AND ticket_type = $2 FOR UPDATE NOWAIT";
    let mut other = pool.begin().await.unwrap();
    sqlx::query(lock)
        .bind(t.id)
        .bind("incident")
        .execute(&mut *other)
        .await
        .unwrap();

    let ops: Vec<Value> = ["request", "incident"]
        .iter()
        .map(|kind| {
            json!({ "op": "PUT", "table": "tickets", "id": Uuid::now_v7(), "data": {
                "ticket_type": kind, "title": kind, "requester_id": t.requester } })
        })
        .collect();
    let auth = t.operator_auth.clone();
    let upload = tokio::spawn(async move {
        let body = Some(json!({ "ops": ops }));
        call(&app, Method::POST, "/api/v1/sync/upload", body, &auth).await
    });

    // Wait until the upload is blocked on the counter held above.
    let blocked = "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
                   WHERE datname = current_database() AND wait_event_type = 'Lock')";
    for attempt in 0.. {
        assert!(attempt < 200, "upload never waited for the counter");
        if sqlx::query_scalar(blocked).fetch_one(&pool).await.unwrap() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    sqlx::query(lock)
        .bind(t.id)
        .bind("request")
        .execute(&mut *other)
        .await
        .expect("the waiting upload must not hold the request counter");
    other.commit().await.unwrap();

    let (status, body) = upload.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Holding tenant A's user-row lock while tenant A's admin updates role/active status must not
/// block tenant B's admin from updating role/active status in tenant B (per-tenant advisory lock).
#[sqlx::test(migrations = "./migrations")]
async fn admin_role_lock_contention_is_scoped_per_tenant(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let a = tenant(&pool, &state, "default").await;
    let b = tenant(&pool, &state, "acme").await;

    // Hold a lock on tenant A's operator row so tenant A's PATCH takes its tenant advisory lock
    // and then blocks waiting for the user row.
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(a.operator)
        .execute(&mut *blocker)
        .await
        .unwrap();

    let app_a = app.clone();
    let auth_a = a.admin_auth.clone();
    let path_a = format!("/api/v1/users/{}", a.operator);
    let patch_a = tokio::spawn(async move {
        call(
            &app_a,
            Method::PATCH,
            &path_a,
            Some(json!({ "is_active": false })),
            &auth_a,
        )
        .await
    });

    // Wait until tenant A's transaction has acquired its advisory lock and is blocked on the row lock.
    let blocked = "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
                   WHERE datname = current_database() AND wait_event_type = 'Lock')";
    for attempt in 0.. {
        assert!(
            attempt < 200,
            "tenant A update_user never waited for row lock"
        );
        if sqlx::query_scalar(blocked).fetch_one(&pool).await.unwrap() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    // Tenant B must be able to change role and active status immediately without waiting on tenant A.
    let path_b = format!("/api/v1/users/{}", b.operator);
    let (status_b, body_b) = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        call(
            &app,
            Method::PATCH,
            &path_b,
            Some(json!({ "role": "requester", "is_active": false })),
            &b.admin_auth,
        ),
    )
    .await
    .expect("tenant B role/active update must not be blocked by tenant A lock contention");
    assert_eq!(status_b, StatusCode::OK, "tenant B patch: {body_b}");
    assert_eq!(body_b["role"], "requester");
    assert_eq!(body_b["is_active"], false);

    // Release tenant A's row lock and verify tenant A's update now finishes cleanly.
    blocker.rollback().await.unwrap();
    let (status_a, body_a) = patch_a.await.unwrap();
    assert_eq!(status_a, StatusCode::OK, "tenant A patch: {body_a}");
    assert_eq!(body_a["is_active"], false);
}

#[sqlx::test(migrations = "./migrations")]
async fn changing_a_password_leaves_the_same_email_in_another_tenant_alone(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let a = tenant(&pool, &state, "default").await;
    let b = tenant(&pool, &state, "acme").await;

    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/auth/me/password",
        Some(json!({ "current_password": PASSWORD, "new_password": "OnlyInTenantA123!" })),
        &a.operator_auth,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(uuid_of(&body["tenant"]["id"]), a.id);

    let (status, _) = call(&app, Method::GET, "/api/v1/auth/me", None, &b.operator_auth).await;
    assert_eq!(status, StatusCode::OK);
    for (slug, expected) in [("default", Some(StatusCode::UNAUTHORIZED)), ("acme", None)] {
        let login = Session::login(&app, slug, "operator@example.com", PASSWORD).await;
        assert_eq!(login.err(), expected, "{slug}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn platform_captcha_settings_are_restricted_to_super_admins(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let t = tenant(&pool, &state, "default").await;
    let super_admin = common::create_tenant_user(
        &pool,
        DEFAULT_TENANT_ID,
        "super-tenancy@example.com",
        "Super Admin",
        PASSWORD,
        Role::SuperAdmin,
        true,
    )
    .await;
    let super_auth = common::bearer_for(&state, super_admin, Role::SuperAdmin);

    // Unauthenticated callers receive 401.
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/platform/captcha",
        None,
        None,
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // Tenant admin, operator, and requester receive 403 for both GET and PATCH.
    for auth in [&t.admin_auth, &t.operator_auth, &t.requester_auth] {
        let (status, _) = call(&app, Method::GET, "/api/v1/platform/captcha", None, auth).await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, _) = call(
            &app,
            Method::PATCH,
            "/api/v1/platform/captcha",
            Some(json!({ "provider": "none" })),
            auth,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    // Super admin can read and update platform CAPTCHA settings.
    let (status, initial) = call(
        &app,
        Method::GET,
        "/api/v1/platform/captcha",
        None,
        &super_auth,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{initial}");
    assert_eq!(initial["provider"], "none");

    let (status, updated) = call(
        &app,
        Method::PATCH,
        "/api/v1/platform/captcha",
        Some(json!({
            "provider": "hcaptcha",
            "site_key": "hc-site",
            "secret_key": "hc-secret"
        })),
        &super_auth,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["provider"], "hcaptcha");
    assert_eq!(updated["secret_key_set"], true);
}

#[sqlx::test(migrations = "./migrations")]
async fn mcp_agents_stay_inside_their_users_tenant(pool: PgPool) {
    let (app, state) = common::test_app_with_public_url(pool.clone());
    let a = tenant(&pool, &state, "default").await;
    let b = tenant(&pool, &state, "acme").await;
    let ticket_a = Uuid::now_v7();
    assert_eq!(create_incident(&app, &a, ticket_a, "A one").await, "INC-1");

    // An app connected to the account of B's operator.
    let connection = common::connect_mcp_app(&pool, b.operator, "access-secret").await;

    // What the agent sees, be it a result or an error.
    let tool = |name: &'static str, arguments: Value| {
        let call = common::mcp_tool(&app, "access-secret", name, arguments);
        async { call.await.unwrap_or_else(|error| error) }
    };

    for ticket in [json!(ticket_a), json!("INC-1")] {
        for (name, extra) in [
            ("get_ticket", json!({})),
            (
                "update_ticket",
                json!({ "expected_version": 1, "changes": { "title": "Taken" }, "previous": {} }),
            ),
            (
                "add_comment",
                json!({ "body": "Hello", "visibility": "public" }),
            ),
            (
                "upload_attachment",
                json!({ "filename": "a.txt", "visibility": "public", "text": "a" }),
            ),
            (
                "read_attachment",
                json!({ "attachment_id": Uuid::now_v7() }),
            ),
            ("remove_link", json!({ "link_id": Uuid::now_v7() })),
            (
                "add_link",
                json!({ "link_type": "related_to", "target_ticket": Uuid::now_v7() }),
            ),
        ] {
            let mut arguments = extra;
            arguments["ticket"] = ticket.clone();
            let result = tool(name, arguments).await;
            assert_eq!(result["code"], "not_found", "{name} {ticket}: {result}");
        }
    }
    let page = tool("search_tickets", json!({})).await;
    assert_eq!(page["total"], 0, "{page}");

    // A's ticket and attachment are just as unknown from a ticket of B.
    let own = json!({ "ticket_type": "problem", "title": "B" });
    let own = tool("create_ticket", own).await["id"].take();
    let attachment_a = insert_attachment(&pool, &a, ticket_a).await;
    for (name, arguments) in [
        (
            "add_link",
            json!({ "ticket": own, "link_type": "related_to", "target_ticket": ticket_a }),
        ),
        (
            "read_attachment",
            json!({ "ticket": own, "attachment_id": attachment_a }),
        ),
    ] {
        let result = tool(name, arguments).await;
        assert_eq!(result["code"], "not_found", "{name}: {result}");
    }

    let found = tool("find_assignees", json!({})).await;
    let ids: Vec<Uuid> = found["users"]
        .as_array()
        .unwrap()
        .iter()
        .map(|user| uuid_of(&user["id"]))
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&b.admin) && ids.contains(&b.operator));
    let new = json!({ "ticket_type": "incident", "title": "B", "assignee_id": a.operator });
    let refused = tool("create_ticket", new).await;
    assert_eq!(refused["code"], "validation_error", "{refused}");

    // Other tenants neither see nor end the connection; disabling the tenant does.
    let one = format!("/api/v1/oauth/connections/{connection}");
    let (status, _) = call(&app, Method::DELETE, &one, None, &a.operator_auth).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let list = "/api/v1/oauth/connections";
    let (_, page) = call(&app, Method::GET, list, None, &a.operator_auth).await;
    assert_eq!(page["total"], 0);
    let (_, page) = call(&app, Method::GET, list, None, &b.operator_auth).await;
    assert_eq!(page["total"], 1);
    sqlx::query("UPDATE tenants SET is_active = FALSE WHERE id = $1")
        .bind(b.id)
        .execute(&pool)
        .await
        .unwrap();
    let auth = [(header::AUTHORIZATION, "Bearer access-secret")];
    let resp =
        common::send_request_with_headers(&app, Method::POST, "/mcp", Some(json!({})), auth).await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "./migrations")]
async fn mcp_events_stay_inside_their_users_tenant(pool: PgPool) {
    let (app, state) = common::test_app_with_public_url(pool.clone());
    let a = tenant(&pool, &state, "default").await;
    let b = tenant(&pool, &state, "acme").await;
    common::connect_mcp_app(&pool, a.admin, "a-secret").await;
    common::connect_mcp_app(&pool, b.admin, "b-secret").await;
    let poll = |token, params| common::mcp_poll(&app, token, params);
    let from_a = poll("a-secret", json!({})).await.unwrap()["cursor"].take();
    let from_b = poll("b-secret", json!({})).await.unwrap()["cursor"].take();

    // Nobody is assigned, so each ticket notifies the admin of its own tenant.
    let (ticket_a, ticket_b) = (Uuid::now_v7(), Uuid::now_v7());
    create_incident(&app, &a, ticket_a, "A one").await;
    create_incident(&app, &b, ticket_b, "B one").await;
    for (token, cursor, ticket) in [
        ("a-secret", &from_a, ticket_a),
        ("b-secret", &from_b, ticket_b),
        // Cursors give no access either.
        ("b-secret", &from_a, ticket_b),
    ] {
        let page = common::mcp_events(&app, token, cursor, json!({}), 1).await;
        let event = &page["events"][0];
        assert_eq!(event["data"]["ticket_id"], json!(ticket), "{token}");
    }

    for ticket in [json!(ticket_a), json!("INC-404")] {
        let arguments = json!({ "arguments": { "ticket": ticket } });
        let refused = poll("b-secret", arguments).await.unwrap_err();
        assert_eq!(refused["code"], -32602, "{refused}");
    }

    let list = common::mcp_tool(&app, "b-secret", "list_notifications", json!({})).await;
    let list = list.unwrap();
    assert_eq!(list["total"], 1, "{list}");
    let id_a: Uuid = sqlx::query_scalar("SELECT id FROM notifications WHERE user_id = $1")
        .bind(a.admin)
        .fetch_one(&pool)
        .await
        .unwrap();
    let ids = json!({ "notification_ids": [id_a] });
    let marked = common::mcp_tool(&app, "b-secret", "mark_notifications_read", ids).await;
    assert_eq!(
        marked.unwrap(),
        json!({ "marked_read": [], "not_found": [id_a] })
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn totp_admin_endpoints_enforce_tenant_isolation_and_readonly_browsing(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let a = tenant(&pool, &state, "default").await;
    let b = tenant(&pool, &state, "acme").await;
    common::create_tenant_user(
        &pool,
        DEFAULT_TENANT_ID,
        "super-mfa@example.com",
        "Super Admin",
        PASSWORD,
        Role::SuperAdmin,
        true,
    )
    .await;

    // Cross-tenant reset-totp yields 404.
    for (auth, target_id) in [(&a.admin_auth, b.operator), (&b.admin_auth, a.operator)] {
        let (st, body) = call(
            &app,
            Method::POST,
            &format!("/api/v1/users/{target_id}/reset-totp"),
            None,
            auth,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "reset-totp cross-tenant: {body}");
    }

    // Tenant A enabling require_mfa does not affect Tenant B.
    let (st_a, body_a) = call(
        &app,
        Method::PATCH,
        "/api/v1/tenant/settings",
        Some(json!({ "require_mfa": true })),
        &a.admin_auth,
    )
    .await;
    assert_eq!(st_a, StatusCode::OK, "tenant A settings: {body_a}");
    assert_eq!(body_a["require_mfa"], true);

    let (st_b, body_b) = call(
        &app,
        Method::GET,
        "/api/v1/tenant/settings",
        None,
        &b.admin_auth,
    )
    .await;
    assert_eq!(st_b, StatusCode::OK, "tenant B settings: {body_b}");
    assert_eq!(body_b["require_mfa"], false);

    // Cross-tenant PATCH /api/v1/users/{id} with totp_enabled: false still yields 404 even when
    // Tenant A has require_mfa = true.
    let (cross_patch_st, _) = call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{}", b.operator),
        Some(json!({ "totp_enabled": false })),
        &a.admin_auth,
    )
    .await;
    assert_eq!(cross_patch_st, StatusCode::NOT_FOUND);

    // Operator and requester get 403 on tenant settings and reset-totp.
    for auth in [&a.operator_auth, &a.requester_auth] {
        let (g_st, _) = call(&app, Method::GET, "/api/v1/tenant/settings", None, auth).await;
        assert_eq!(g_st, StatusCode::FORBIDDEN);

        let (p_st, _) = call(
            &app,
            Method::PATCH,
            "/api/v1/tenant/settings",
            Some(json!({ "require_mfa": false })),
            auth,
        )
        .await;
        assert_eq!(p_st, StatusCode::FORBIDDEN);

        let (r_st, _) = call(
            &app,
            Method::POST,
            &format!("/api/v1/users/{}/reset-totp", a.operator),
            None,
            auth,
        )
        .await;
        assert_eq!(r_st, StatusCode::FORBIDDEN);
    }

    // Super admin browsing Tenant A can GET /tenant/settings (200) but mutations return 403.
    let mut sa = Session::login(&app, "", "super-mfa@example.com", PASSWORD)
        .await
        .expect("super admin login");
    assert_eq!(
        sa.change(&app, "tenant", Some(json!({ "tenant_id": a.id })))
            .await,
        StatusCode::OK
    );

    let (sa_get_st, sa_get_body) = sa
        .call(&app, Method::GET, "/api/v1/tenant/settings", None)
        .await;
    assert_eq!(sa_get_st, StatusCode::OK, "sa get settings: {sa_get_body}");
    assert_eq!(sa_get_body["require_mfa"], true);

    let (sa_patch_st, _) = sa
        .call(
            &app,
            Method::PATCH,
            "/api/v1/tenant/settings",
            Some(json!({ "require_mfa": false })),
        )
        .await;
    assert_eq!(sa_patch_st, StatusCode::FORBIDDEN);

    let (sa_reset_st, _) = sa
        .call(
            &app,
            Method::POST,
            &format!("/api/v1/users/{}/reset-totp", a.operator),
            None,
        )
        .await;
    assert_eq!(sa_reset_st, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn api_keys_reach_only_their_own_tenant(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let a = tenant(&pool, &state, "default").await;
    let b = tenant(&pool, &state, "acme").await;
    let foreign_ticket = Uuid::now_v7();
    create_incident(&app, &b, foreign_ticket, "Theirs").await;

    let keys = "/api/v1/api-keys";
    let body = json!({ "name": "bot", "scopes": ["tickets:read", "tickets:write"] });
    let (status, created) = call(&app, Method::POST, keys, Some(body), &a.admin_auth).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let auth = format!("Bearer {}", created["secret"].as_str().unwrap());

    let uri = format!("/api/v1/tickets/{foreign_ticket}");
    let comments = format!("{uri}/comments");
    let comment = json!({ "body": "x", "visibility": "internal" });
    for (method, uri, body) in [
        (Method::GET, &uri, None),
        (Method::GET, &comments, None),
        (Method::PATCH, &uri, Some(json!({ "title": "Mine" }))),
        (Method::POST, &comments, Some(comment)),
    ] {
        let (status, _) = call(&app, method, uri, body, &auth).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    let (_, found) = call(&app, Method::GET, "/api/v1/tickets/search", None, &auth).await;
    assert_eq!(found["total"], 0);

    // The other tenant's admin neither sees nor changes the key.
    for list in [keys.to_string(), format!("{keys}/audit-logs")] {
        let (_, page) = call(&app, Method::GET, &list, None, &b.admin_auth).await;
        assert_eq!(page["total"], 0, "{list}");
    }
    let id = created["api_key"]["id"].as_str().unwrap();
    for action in ["rotate", "revoke"] {
        let uri = format!("{keys}/{id}/{action}");
        let (status, _) = call(&app, Method::POST, &uri, Some(json!({})), &b.admin_auth).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn alert_integrations_stay_in_their_tenant(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let a = tenant(&pool, &state, "default").await;
    let b = tenant(&pool, &state, "acme").await;
    let integrations = "/api/v1/alert-integrations";
    let alert = json!({ "fingerprint": "same", "title": "Disk full" });
    let mut created = Vec::new();
    for t in [&a, &b] {
        let body = json!({ "name": "alerts", "source": "generic" });
        let (_, new) = call(&app, Method::POST, integrations, Some(body), &t.admin_auth).await;
        let auth = format!("Bearer {}", new["secret"].as_str().unwrap());
        let uri = "/api/v1/integrations/alerts";
        let (status, sent) = call(&app, Method::POST, uri, Some(alert.clone()), &auth).await;
        assert_eq!(status, StatusCode::OK, "{sent}");
        // Equal fingerprints of two tenants are two alerts.
        assert_eq!(sent["results"][0]["outcome"], "created");
        let ticket = uuid_of(&sent["results"][0]["ticket_id"]);
        created.push((uuid_of(&new["integration"]["id"]), ticket));
    }

    let (integration, ticket) = created[1];
    let uri = format!("/api/v1/tickets/{ticket}/external-ref");
    let (status, _) = call(&app, Method::GET, &uri, None, &a.operator_auth).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let uri = format!("{integrations}/{integration}");
    let body = json!({ "on_resolve": "none" });
    let (status, _) = call(&app, Method::PATCH, &uri, Some(body), &a.admin_auth).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for list in [integrations.to_string(), format!("{integrations}/logs")] {
        let (_, page) = call(&app, Method::GET, &list, None, &a.admin_auth).await;
        assert_eq!(page["total"], 1, "{list}");
        let (status, _) = call(&app, Method::GET, &list, None, &a.operator_auth).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{list}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn automation_rules_stay_in_their_tenant(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let a = tenant(&pool, &state, "default").await;
    let b = tenant(&pool, &state, "acme").await;
    let rules = "/api/v1/automation-rules";
    let rule = |name: &str, actions: Value| {
        json!({
            "name": name, "enabled": true, "trigger_type": "ticket_created", "actions": actions
        })
    };
    let note =
        |body: &str| json!([{ "type": "add_comment", "visibility": "internal", "body": body }]);
    let mut ids = Vec::new();
    for (t, name) in [(&a, "a"), (&b, "b")] {
        let body = Some(rule(name, note(name)));
        let (status, new) = call(&app, Method::POST, rules, body, &t.admin_auth).await;
        assert_eq!(status, StatusCode::CREATED, "{new}");
        ids.push(uuid_of(&new["id"]));
    }

    // Each rule runs on the tickets of its own tenant only.
    let ticket = Uuid::now_v7();
    create_incident(&app, &b, ticket, "Disk full").await;
    kinet_api::automation::process_pending(&pool, &state.config)
        .await
        .unwrap();
    let comments: Vec<(String, Uuid)> =
        sqlx::query_as("SELECT body, tenant_id FROM ticket_comments WHERE ticket_id = $1")
            .bind(ticket)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(comments, [("b".to_string(), b.id)]);

    for (path, total) in [("", 1), ("/executions", 0)] {
        let uri = format!("{rules}{path}");
        let (_, page) = call(&app, Method::GET, &uri, None, &a.admin_auth).await;
        assert_eq!(page["total"], total, "{uri}");
    }
    let uri = format!("{rules}/{}", ids[1]);
    for (method, body) in [
        (Method::PUT, Some(rule("x", note("x")))),
        (Method::DELETE, None),
    ] {
        let (status, _) = call(&app, method, &uri, body, &a.admin_auth).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    let uri = format!("{rules}/reorder");
    let body = Some(json!({ "ids": ids }));
    let (status, _) = call(&app, Method::POST, &uri, body, &a.admin_auth).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // The other tenant's tickets do not count as overdue.
    sqlx::query("UPDATE tickets SET created_at = created_at - INTERVAL '2 hours'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE ticket_audit_logs SET created_at = created_at - INTERVAL '2 hours'")
        .execute(&pool)
        .await
        .unwrap();
    for (t, tickets) in [(&a, 0), (&b, 1)] {
        let mut idle = rule("x", note("x"));
        idle["trigger_type"] = json!("status_idle");
        idle["idle_hours"] = json!(1);
        idle["conditions"] = json!([{ "field": "status", "op": "is", "values": ["new"] }]);
        let uri = format!("{rules}/count-idle");
        let body = Some(json!({ "rule": idle }));
        let (status, count) = call(&app, Method::POST, &uri, body, &t.admin_auth).await;
        assert_eq!(status, StatusCode::OK, "{count}");
        assert_eq!(count["tickets"], tickets);
    }

    // Neither users nor tickets of the other tenant are known.
    let assign = json!([{ "type": "set_field", "field": "assignee_id", "value": b.operator }]);
    let body = Some(rule("x", assign));
    let (status, _) = call(&app, Method::POST, rules, body, &a.admin_auth).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let other = Uuid::now_v7();
    create_incident(&app, &b, other, "Second").await;
    let key: String = sqlx::query_scalar("SELECT ticket_key FROM tickets WHERE id = $1")
        .bind(other)
        .fetch_one(&pool)
        .await
        .unwrap();
    let body = Some(json!({ "ticket_key": key, "rule": rule("x", note("x")) }));
    let uri = format!("{rules}/dry-run");
    let (status, _) = call(&app, Method::POST, &uri, body, &a.admin_auth).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
