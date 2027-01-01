//! API keys: issuing, scopes, expiry and revocation, and the ticket endpoints scripts use.

mod common;

use axum::http::{Method, StatusCode};
use axum::Router;
use common::{bearer_for, call, create_local_user, mcp_rpc, upload};
use kinet_api::auth::Role;
use kinet_api::openapi::ApiDoc;
use kinet_api::AppState;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use utoipa::OpenApi;
use uuid::Uuid;

const KEYS: &str = "/api/v1/api-keys";
const TICKETS: &str = "/api/v1/tickets";

async fn admin(pool: &PgPool, state: &AppState) -> String {
    let id = create_local_user(
        pool,
        "admin@example.com",
        "Ada Admin",
        "AdminPassword123!",
        Role::Admin,
        true,
    )
    .await;
    bearer_for(state, id, Role::Admin)
}

/// Creates a key and returns its record and its `Authorization` header.
async fn create_key(app: &Router, admin: &str, scopes: Value) -> (Value, String) {
    let body = json!({ "name": "deploy bot", "scopes": scopes });
    let (status, created) = call(app, Method::POST, KEYS, Some(body), admin).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let secret = created["secret"].as_str().unwrap();
    (created["api_key"].clone(), format!("Bearer {secret}"))
}

async fn create_incident(app: &Router, auth: &str) -> Value {
    let body = json!({ "ticket_type": "incident", "title": "Disk full" });
    let (status, ticket) = call(app, Method::POST, TICKETS, Some(body), auth).await;
    assert_eq!(status, StatusCode::CREATED, "{ticket}");
    ticket
}

async fn status_of(app: &Router, method: Method, uri: &str, auth: &str) -> StatusCode {
    call(app, method, uri, Some(json!({})), auth).await.0
}

#[sqlx::test(migrations = "./migrations")]
async fn a_key_is_shown_once_and_stored_hashed(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin = admin(&pool, &state).await;
    let (key, auth) = create_key(&app, &admin, json!(["tickets:read", "tickets:read"])).await;
    let secret = auth.strip_prefix("Bearer ").unwrap();
    assert!(secret.starts_with("kinet_") && secret.len() > 40);
    assert!(secret.starts_with(key["key_prefix"].as_str().unwrap()));
    assert_eq!(key["scopes"], json!(["tickets:read"]));

    let hash: String = sqlx::query_scalar("SELECT key_hash FROM api_keys")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(hash, hex::encode(Sha256::digest(secret)));
    let (_, list) = call(&app, Method::GET, KEYS, None, &admin).await;
    assert_eq!(list["total"], 1);
    assert_eq!(list["items"][0]["created_by_name"], "Ada Admin");
    let (_, logs) = call(
        &app,
        Method::GET,
        &format!("{KEYS}/audit-logs"),
        None,
        &admin,
    )
    .await;
    assert_eq!(logs["items"][0]["action"], "created");
    for stored in [list.to_string(), logs.to_string()] {
        assert!(!stored.contains(secret) && !stored.contains(&hash));
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn invalid_key_requests_are_refused(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin = admin(&pool, &state).await;
    for body in [
        json!({ "name": " ", "scopes": ["tickets:read"] }),
        json!({ "name": "x", "scopes": [] }),
        json!({ "name": "x", "scopes": ["tickets:read"], "expires_at": "2020-01-01T00:00:00Z" }),
    ] {
        let (status, _) = call(&app, Method::POST, KEYS, Some(body), &admin).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let body = json!({ "name": "x", "scopes": ["admin"] });
    // Rejected while parsing the body, so without the usual envelope.
    let status = common::send_request(&app, Method::POST, KEYS, Some(body), Some(&admin), None)
        .await
        .status();
    assert!(status.is_client_error());

    let operator = create_local_user(
        &pool,
        "op@example.com",
        "Op",
        "OperatorPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let operator = bearer_for(&state, operator, Role::Operator);
    assert_eq!(
        status_of(&app, Method::GET, KEYS, &operator).await,
        StatusCode::FORBIDDEN
    );
    let body = json!({ "name": "x", "scopes": ["tickets:read"] });
    let (status, _) = call(&app, Method::POST, KEYS, Some(body), &operator).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn scopes_limit_what_a_key_can_call(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin = admin(&pool, &state).await;
    let (_, read) = create_key(&app, &admin, json!(["tickets:read"])).await;
    let (_, write) = create_key(&app, &admin, json!(["tickets:write"])).await;
    let id = create_incident(&app, &write).await["id"]
        .as_str()
        .unwrap()
        .to_string();

    for path in [
        "/api/v1/schema".to_string(),
        format!("{TICKETS}/search"),
        format!("{TICKETS}/{id}"),
        format!("{TICKETS}/{id}/comments"),
        format!("{TICKETS}/{id}/links"),
        format!("{TICKETS}/{id}/watchers"),
        format!("{TICKETS}/{id}/audit-logs"),
    ] {
        let (status, _) = call(&app, Method::GET, &path, None, &read).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        let (status, _) = call(&app, Method::GET, &path, None, &write).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    for (method, path) in [
        (Method::POST, TICKETS.to_string()),
        (Method::PATCH, format!("{TICKETS}/{id}")),
        (Method::POST, format!("{TICKETS}/{id}/comments")),
        (Method::POST, format!("{TICKETS}/{id}/reopen")),
    ] {
        assert_eq!(
            status_of(&app, method, &path, &read).await,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
}

/// Neither PowerSync (see [`keys_are_not_access_tokens`]) nor anything that issues tokens or manages
/// the tenant is open to keys, whatever their scopes.
#[sqlx::test(migrations = "./migrations")]
async fn everything_else_is_closed_to_keys(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin = admin(&pool, &state).await;
    let (key, auth) = create_key(&app, &admin, json!(["tickets:read", "tickets:write"])).await;
    let rotate = format!("{KEYS}/{}/rotate", key["id"].as_str().unwrap());
    for (method, path) in [
        (Method::GET, "/api/v1/auth/me"),
        (Method::PATCH, "/api/v1/auth/me"),
        (Method::GET, "/api/v1/notifications"),
        (Method::GET, "/api/v1/users"),
        (Method::GET, "/api/v1/oauth/connections"),
        (Method::GET, "/api/v1/portal/tickets"),
        (Method::GET, KEYS),
        (Method::POST, rotate.as_str()),
    ] {
        assert_eq!(
            status_of(&app, method, path, &auth).await,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    let op = json!({ "op": "PUT", "table": "tickets", "id": Uuid::now_v7(), "data": {} });
    assert_eq!(upload(&app, &auth, op).await.0, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn keys_are_not_access_tokens(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin = admin(&pool, &state).await;
    let (_, auth) = create_key(&app, &admin, json!(["tickets:read", "tickets:write"])).await;
    let key = auth.strip_prefix("Bearer ").unwrap();
    // PowerSync verifies tokens against the same key pair.
    assert!(state.jwt.verify_access_token(key).is_err());
    let (status, _, _) = mcp_rpc(&app, Some(key), "tools/list", json!({})).await;
    assert!(status.is_client_error());
}

#[sqlx::test(migrations = "./migrations")]
async fn expired_revoked_and_rotated_keys_stop_working(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin = admin(&pool, &state).await;
    let (key, old) = create_key(&app, &admin, json!(["tickets:read"])).await;
    let id = key["id"].as_str().unwrap();
    let search = format!("{TICKETS}/search");
    let get = |auth: String| {
        let (app, search) = (app.clone(), search.clone());
        async move { call(&app, Method::GET, &search, None, &auth).await.0 }
    };
    assert_eq!(get(old.clone()).await, StatusCode::OK);
    let (_, list) = call(&app, Method::GET, KEYS, None, &admin).await;
    assert!(list["items"][0]["last_used_at"].is_string());

    let rotate = format!("{KEYS}/{id}/rotate");
    let (status, rotated) = call(&app, Method::POST, &rotate, Some(json!({})), &admin).await;
    assert_eq!(status, StatusCode::OK, "{rotated}");
    assert_eq!(
        rotated["api_key"]["service_user_id"],
        key["service_user_id"]
    );
    let new = format!("Bearer {}", rotated["secret"].as_str().unwrap());
    assert_eq!(get(old).await, StatusCode::UNAUTHORIZED);
    assert_eq!(get(new.clone()).await, StatusCode::OK);

    sqlx::query("UPDATE api_keys SET expires_at = NOW() - INTERVAL '1 second'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(get(new).await, StatusCode::UNAUTHORIZED);
    // An expired key needs a new expiry to be rotated.
    let (status, _) = call(&app, Method::POST, &rotate, Some(json!({})), &admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let never = json!({ "expires_at": null });
    let (status, rotated) = call(&app, Method::POST, &rotate, Some(never), &admin).await;
    assert_eq!(status, StatusCode::OK, "{rotated}");
    let new = format!("Bearer {}", rotated["secret"].as_str().unwrap());
    assert_eq!(get(new.clone()).await, StatusCode::OK);

    let revoke = format!("{KEYS}/{id}/revoke");
    for _ in 0..2 {
        let (status, revoked) = call(&app, Method::POST, &revoke, None, &admin).await;
        assert_eq!(status, StatusCode::OK);
        assert!(revoked["revoked_at"].is_string());
    }
    assert_eq!(get(new).await, StatusCode::UNAUTHORIZED);
    let (status, _) = call(&app, Method::POST, &rotate, Some(json!({})), &admin).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let logs = format!("{KEYS}/audit-logs?s=created_at");
    let (_, logs) = call(&app, Method::GET, &logs, None, &admin).await;
    let actions: Vec<&str> = logs["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|log| log["action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, ["created", "rotated", "rotated", "revoked"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn keys_of_a_disabled_tenant_stop_working(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin = admin(&pool, &state).await;
    let (_, auth) = create_key(&app, &admin, json!(["tickets:read"])).await;
    sqlx::query("UPDATE tenants SET is_active = FALSE")
        .execute(&pool)
        .await
        .unwrap();
    let (status, _) = call(&app, Method::GET, &format!("{TICKETS}/search"), None, &auth).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "./migrations")]
async fn an_impersonated_admin_cannot_issue_keys(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin = admin(&pool, &state).await;
    let (key, _) = create_key(&app, &admin, json!(["tickets:read"])).await;
    let target: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE email = 'admin@example.com'")
        .fetch_one(&pool)
        .await
        .unwrap();
    create_local_user(
        &pool,
        "root@example.com",
        "Root",
        "SuperPassword123!",
        Role::SuperAdmin,
        true,
    )
    .await;
    let mut session = common::Session::login(&app, "", "root@example.com", "SuperPassword123!")
        .await
        .unwrap();
    let body = json!({ "user_id": target });
    assert_eq!(
        session.change(&app, "impersonate", Some(body)).await,
        StatusCode::OK
    );
    let body = json!({ "name": "backdoor", "scopes": ["tickets:read"] });
    let (status, _) = session.call(&app, Method::POST, KEYS, Some(body)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let rotate = format!("{KEYS}/{}/rotate", key["id"].as_str().unwrap());
    let (status, _) = session
        .call(&app, Method::POST, &rotate, Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Nor can a service account be impersonated.
    session.change(&app, "impersonate/stop", None).await;
    let body = json!({ "user_id": key["service_user_id"] });
    assert_ne!(
        session.change(&app, "impersonate", Some(body)).await,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn service_accounts_are_not_managed_as_users(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin = admin(&pool, &state).await;
    let (key, _) = create_key(&app, &admin, json!(["tickets:read"])).await;
    let service = key["service_user_id"].as_str().unwrap();

    let (status, users) = call(&app, Method::GET, "/api/v1/users", None, &admin).await;
    assert_eq!((status, &users["total"]), (StatusCode::OK, &json!(1)));
    let password = json!({ "password": "NewServicePassword123!" });
    for (method, path, body) in [
        (
            Method::PATCH,
            service.to_string(),
            json!({ "role": "admin" }),
        ),
        (Method::POST, format!("{service}/reset-password"), password),
        (Method::POST, format!("{service}/reset-totp"), json!({})),
    ] {
        let uri = format!("/api/v1/users/{path}");
        let (status, _) = call(&app, method, &uri, Some(body), &admin).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    // Their names still resolve, for the author of comments and history.
    let ids = json!({ "ids": [service] });
    let uri = "/api/v1/users/resolve-names";
    let (_, names) = call(&app, Method::POST, uri, Some(ids), &admin).await;
    assert_eq!(names[0]["display_name"], "deploy bot");
}

#[sqlx::test(migrations = "./migrations")]
async fn scripts_create_update_and_comment_on_tickets(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin = admin(&pool, &state).await;
    let (key, auth) = create_key(&app, &admin, json!(["tickets:read", "tickets:write"])).await;
    let service = &key["service_user_id"];

    let ticket = create_incident(&app, &auth).await;
    assert_eq!(&ticket["requester_id"], service);
    // The workbench does not sync service accounts, so the ticket carries the name.
    assert_eq!(ticket["requester_name"], "deploy bot");
    assert_eq!(ticket["ticket_key"], "INC-1");
    // Operators hear about it like about any new ticket; the service account does not.
    let recipients: Vec<Uuid> = sqlx::query_scalar("SELECT user_id FROM notifications")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(recipients.len(), 1);
    assert_ne!(json!(recipients[0]), *service);
    // It carries the name too when someone else files it for the service account.
    let body = json!({ "ticket_type": "request", "title": "For the bot", "requester_id": service });
    let (status, filed) = call(&app, Method::POST, TICKETS, Some(body), &admin).await;
    assert_eq!(status, StatusCode::CREATED, "{filed}");
    assert_eq!(filed["requester_name"], "deploy bot");
    // Nobody can assign a ticket to it, though.
    let body = json!({ "ticket_type": "request", "title": "Do it, bot", "assignee_id": service });
    let (status, _) = call(&app, Method::POST, TICKETS, Some(body), &admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let uri = format!("{TICKETS}/{}", ticket["id"].as_str().unwrap());
    let patch = |body: Value| {
        let (app, uri, auth) = (app.clone(), uri.clone(), auth.clone());
        async move { call(&app, Method::PATCH, &uri, Some(body), &auth).await }
    };
    let body = json!({ "priority": "high", "details": { "affected_service": "db" }, "expected_version": 1 });
    let (status, updated) = patch(body).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["priority"], "high");
    assert_eq!(updated["details"]["affected_service"], "db");

    let (status, conflict) = patch(json!({ "title": "Stale", "expected_version": 1 })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    // Also if the ticket already has the value, so that only one of two scripts can claim it.
    let (status, conflict) = patch(json!({ "priority": "high", "expected_version": 1 })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    let (status, updated) = patch(json!({ "title": "Forced", "assignee_id": null })).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["title"], "Forced");
    for bad in [
        json!({}),
        json!({ "status": "nope" }),
        json!({ "expected_version": 3 }),
        json!({ "assignee_id": service }),
    ] {
        assert_eq!(patch(bad).await.0, StatusCode::BAD_REQUEST);
    }

    let comments = format!("{uri}/comments");
    let body = json!({ "body": " Rebooted ", "visibility": "internal" });
    let (status, comment) = call(&app, Method::POST, &comments, Some(body), &auth).await;
    assert_eq!(status, StatusCode::CREATED, "{comment}");
    assert_eq!(comment["body"], "Rebooted");
    assert_eq!(comment["author_display_name"], "deploy bot");

    let (_, logs) = call(
        &app,
        Method::GET,
        &format!("{uri}/audit-logs?s=created_at"),
        None,
        &auth,
    )
    .await;
    let logs = logs["items"].as_array().unwrap();
    let actions: Vec<&str> = logs.iter().map(|l| l["action"].as_str().unwrap()).collect();
    assert_eq!(actions, ["created", "updated", "updated", "comment_added"]);
    assert!(logs.iter().all(|log| log["actor_id"] == *service));
}

/// Calls everything in the API description that needs a token, and returns what does not answer the
/// key with `403`.
async fn operations_open_to(app: &Router, auth: &str, ticket_id: &str) -> Vec<String> {
    let spec = serde_json::to_value(ApiDoc::openapi()).unwrap();
    let mut open = Vec::new();
    let mut called = 0;
    for (path, operations) in spec["paths"].as_object().unwrap() {
        let uri: Vec<&str> = path
            .split('/')
            .map(|part| {
                if part.starts_with('{') {
                    ticket_id
                } else {
                    part
                }
            })
            .collect();
        for (method, operation) in operations.as_object().unwrap() {
            if operation.get("security").is_none() {
                continue;
            }
            called += 1;
            let method: Method = method.to_uppercase().parse().unwrap();
            let status = common::send_request(
                app,
                method.clone(),
                &uri.join("/"),
                Some(json!({})),
                Some(auth),
                None,
            )
            .await
            .status();
            if status != StatusCode::FORBIDDEN {
                open.push(format!("{method} {path}"));
            }
        }
    }
    assert!(called > 100, "only {called} operations need a token");
    open.sort();
    open
}

/// Endpoints a key without `tickets:read` can call must not return what is in a ticket. When this
/// fails because of a new one, check its responses in [`write_only_keys_learn_nothing_about_tickets`]
/// before adding it here.
#[sqlx::test(migrations = "./migrations")]
async fn keys_that_cannot_read_reach_only_known_endpoints(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin = admin(&pool, &state).await;
    let ticket = create_incident(&app, &admin).await;
    let ticket_id = ticket["id"].as_str().unwrap();

    let (_, write) = create_key(&app, &admin, json!(["tickets:write"])).await;
    assert_eq!(
        operations_open_to(&app, &write, ticket_id).await,
        [
            "PATCH /api/v1/tickets/{id}",
            "POST /api/v1/tickets",
            "POST /api/v1/tickets/{id}/comments",
            "POST /api/v1/tickets/{id}/reopen",
        ]
    );

    let body = json!({ "name": "alerts", "source": "generic" });
    let uri = "/api/v1/alert-integrations";
    let (_, integration) = call(&app, Method::POST, uri, Some(body), &admin).await;
    let ingest = format!("Bearer {}", integration["secret"].as_str().unwrap());
    assert_eq!(
        operations_open_to(&app, &ingest, ticket_id).await,
        ["POST /api/v1/integrations/alerts"]
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn write_only_keys_learn_nothing_about_tickets(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin = admin(&pool, &state).await;
    let (_, write) = create_key(&app, &admin, json!(["tickets:write"])).await;
    let receipt = |ticket: &Value, version: i32| json!({ "id": ticket["id"], "ticket_key": ticket["ticket_key"], "version": version });

    let created = create_incident(&app, &write).await;
    assert_eq!(created, receipt(&created, 1));
    let body = json!({
        "ticket_type": "request", "title": "Laptop", "requester_email": "admin@example.com",
    });
    let (status, filed) = call(&app, Method::POST, TICKETS, Some(body), &write).await;
    assert_eq!(status, StatusCode::CREATED, "{filed}");
    assert_eq!(filed, receipt(&filed, 1));

    // Everything people wrote into this ticket contains the word.
    let body = json!({
        "ticket_type": "incident", "title": "Hush title", "description": "Hush description",
        "requester_email": "hush@example.com", "requester_name": "Hush name",
        "details": { "affected_service": "hush service" },
    });
    let (status, ticket) = call(&app, Method::POST, TICKETS, Some(body), &admin).await;
    assert_eq!(status, StatusCode::CREATED, "{ticket}");
    assert_eq!(ticket["title"], "Hush title");
    let uri = format!("{TICKETS}/{}", ticket["id"].as_str().unwrap());
    let (comments, reopen) = (format!("{uri}/comments"), format!("{uri}/reopen"));
    let body = json!({ "body": "Hush comment", "visibility": "internal" });
    let (status, _) = call(&app, Method::POST, &comments, Some(body), &admin).await;
    assert_eq!(status, StatusCode::CREATED);

    let send = |method: Method, uri: &str, body: Value, expected: StatusCode| {
        let (app, uri, write) = (app.clone(), uri.to_string(), write.clone());
        async move {
            let (status, answer) = call(&app, method, &uri, Some(body), &write).await;
            assert_eq!(status, expected, "{uri}: {answer}");
            let text = answer.to_string().to_lowercase();
            assert!(!text.contains("hush"), "{uri}: {answer}");
            answer
        }
    };
    for (body, version) in [
        (json!({ "assignee_id": null }), 1),
        (json!({ "priority": "high" }), 2),
        (json!({ "details": { "severity": "sev2" } }), 3),
        (json!({ "status": "in_progress" }), 4),
    ] {
        let answer = send(Method::PATCH, &uri, body, StatusCode::OK).await;
        assert_eq!(answer, receipt(&ticket, version));
    }
    for (body, status) in [
        (
            json!({ "title": "Mine", "expected_version": 9 }),
            StatusCode::CONFLICT,
        ),
        (json!({ "title": " " }), StatusCode::BAD_REQUEST),
        (json!({ "status": "nope" }), StatusCode::BAD_REQUEST),
        (
            json!({ "details": { "severity": "nope" } }),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        send(Method::PATCH, &uri, body, status).await;
    }

    let body = json!({ "body": "Mine", "visibility": "public" });
    let comment = send(Method::POST, &comments, body, StatusCode::CREATED).await;
    assert_eq!(comment["body"], "Mine");
    assert_eq!(comment["author_display_name"], "deploy bot");
    let body = json!({ "body": " ", "visibility": "public" });
    send(Method::POST, &comments, body, StatusCode::BAD_REQUEST).await;

    send(Method::POST, &reopen, json!({}), StatusCode::BAD_REQUEST).await;
    sqlx::query("UPDATE tickets SET status = 'closed', closed_at = NOW()")
        .execute(&pool)
        .await
        .unwrap();
    let reopened = send(Method::POST, &reopen, json!({}), StatusCode::OK).await;
    assert_eq!(reopened, receipt(&ticket, 5));
}
