//! OAuth 2.1 connection of MCP clients and the ticket tools they get.

mod common;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use common::{
    call, mcp_rpc as rpc, mcp_tool as tool, read_raw_json, Session, CLAUDE_CLIENT_ID,
    CLAUDE_CODE_CLIENT_ID,
};
use kinet_api::auth::{Role, DEFAULT_TENANT_ID};
use kinet_api::captcha::verify::encode_form_urlencoded;
use kinet_api::config::Config;
use kinet_api::AppState;
use reqwest::Url;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const BASE: &str = "https://kinet.example.com";
const VERIFIER: &str = "a-verifier-of-at-least-forty-three-characters-0123";
const REDIRECT: &str = "http://localhost:3118/callback";
const PASSWORD: &str = "SamePassword123!";

fn mcp_app(pool: PgPool) -> (Router, AppState) {
    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.app_base_url = Some(BASE.to_string());
    // Small parts, so that uploads take several; resumable hashing needs whole 64-byte blocks.
    config.attachment_part_bytes = 64;
    common::test_app_with_config(pool, config)
}

async fn user(pool: &PgPool, name: &str, role: Role) -> Uuid {
    let email = format!("{name}@example.com");
    common::create_local_user(pool, &email, name, PASSWORD, role, true).await
}

fn authorization_request() -> Value {
    json!({
        "response_type": "code",
        "client_id": CLAUDE_CODE_CLIENT_ID,
        "redirect_uri": REDIRECT,
        "code_challenge": URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER)),
        "code_challenge_method": "S256",
        "state": "xyz",
        "resource": format!("{BASE}/mcp"),
    })
}

async fn decide(app: &Router, auth: &str, request: Value, approve: bool) -> (StatusCode, Value) {
    let body = json!({ "request": request, "approve": approve });
    call(
        app,
        Method::POST,
        "/api/v1/oauth/authorization",
        Some(body),
        auth,
    )
    .await
}

fn query_of(redirect_to: &Value) -> std::collections::HashMap<String, String> {
    let url = Url::parse(redirect_to.as_str().unwrap()).unwrap();
    url.query_pairs().into_owned().collect()
}

/// Posts to the token endpoint, returning the status and the bare OAuth JSON.
async fn token(app: &Router, form: &[(&str, &str)]) -> (StatusCode, Value) {
    let request = Request::post("/oauth/token")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(encode_form_urlencoded(form)))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let (status, _, body) = read_raw_json(response).await;
    (status, body)
}

fn code_form(code: &str) -> [(&str, &str); 5] {
    [
        ("grant_type", "authorization_code"),
        ("client_id", CLAUDE_CODE_CLIENT_ID),
        ("code", code),
        ("redirect_uri", REDIRECT),
        ("code_verifier", VERIFIER),
    ]
}

async fn redeem(app: &Router, code: &str) -> (StatusCode, Value) {
    token(app, &code_form(code)).await
}

async fn refresh(app: &Router, refresh_token: &str) -> (StatusCode, Value) {
    let form = [
        ("grant_type", "refresh_token"),
        ("client_id", CLAUDE_CODE_CLIENT_ID),
        ("refresh_token", refresh_token),
    ];
    token(app, &form).await
}

async fn authorization_code(app: &Router, auth: &str) -> String {
    let (status, body) = decide(app, auth, authorization_request(), true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    query_of(&body["redirect_to"])["code"].clone()
}

/// Connects Claude Code to the user's account and returns its tokens.
async fn connect(app: &Router, auth: &str) -> Value {
    let code = authorization_code(app, auth).await;
    let (status, tokens) = redeem(app, &code).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    tokens
}

async fn connected(app: &Router, state: &AppState, id: Uuid, role: Role) -> String {
    let tokens = connect(app, &common::bearer_for(state, id, role)).await;
    tokens["access_token"].as_str().unwrap().to_string()
}

#[sqlx::test(migrations = "./migrations")]
async fn discovery_leads_from_the_endpoint_to_the_token_endpoint(pool: PgPool) {
    let (app, _) = mcp_app(pool.clone());
    let (status, headers, _) = rpc(&app, None, "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let metadata_path = "/.well-known/oauth-protected-resource/mcp";
    assert_eq!(
        headers[header::WWW_AUTHENTICATE],
        format!("Bearer resource_metadata=\"{BASE}{metadata_path}\", scope=\"tickets\"")
    );
    let (_, headers, _) = rpc(&app, Some("nonsense"), "tools/list", json!({})).await;
    let challenge = headers[header::WWW_AUTHENTICATE].to_str().unwrap();
    assert!(challenge.contains("error=\"invalid_token\""), "{challenge}");

    let get = |app: Router, path: &'static str| async move {
        let response = common::send_request(&app, Method::GET, path, None, None, None).await;
        let (status, _, body) = read_raw_json(response).await;
        (status, body)
    };
    let (_, resource) = get(app.clone(), metadata_path).await;
    assert_eq!(resource["resource"], format!("{BASE}/mcp"));
    assert_eq!(resource["authorization_servers"], json!([BASE]));
    let (_, server) = get(app, "/.well-known/oauth-authorization-server").await;
    assert_eq!(server["issuer"], BASE);
    assert_eq!(server["token_endpoint"], format!("{BASE}/oauth/token"));
    assert_eq!(server["code_challenge_methods_supported"], json!(["S256"]));
    assert_eq!(server["client_id_metadata_document_supported"], json!(true));

    // Without APP_BASE_URL there is no issuer, so all of it is off.
    let (off, _) = common::test_app(pool);
    assert_eq!(
        get(off.clone(), metadata_path).await.0,
        StatusCode::NOT_FOUND
    );
    let (status, _, _) = rpc(&off, Some("x"), "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn consent_names_the_app_and_answers_only_to_its_own_address(pool: PgPool) {
    let (app, state) = mcp_app(pool.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let auth = common::bearer_for(&state, operator, Role::Operator);

    let request = authorization_request();
    let params = request.as_object().unwrap().iter();
    let params: Vec<_> = params
        .map(|(key, value)| (key.as_str(), value.as_str().unwrap()))
        .collect();
    let query = encode_form_urlencoded(&params);
    let uri = format!("/api/v1/oauth/authorization?{query}");
    let (status, preview) = call(&app, Method::GET, &uri, None, &auth).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(
        preview,
        json!({
            "client_name": "Claude Code", "client_host": "claude.ai",
            "redirect_host": "localhost", "redirect_is_local": true,
        })
    );

    let (_, denied) = decide(&app, &auth, authorization_request(), false).await;
    let denied = query_of(&denied["redirect_to"]);
    assert_eq!(denied["error"], "access_denied");
    assert_eq!((&*denied["state"], &*denied["iss"]), ("xyz", BASE));
    assert!(!denied.contains_key("code"));

    for (field, value) in [
        ("response_type", "token"),
        ("code_challenge_method", "plain"),
        ("code_challenge", "short"),
        ("resource", "https://other.example.com/mcp"),
        ("redirect_uri", "https://evil.example/callback"),
        ("client_id", "https://evil.example/client"),
        ("client_id", "https://claude.ai/impostor"),
    ] {
        let mut request = authorization_request();
        request[field] = json!(value);
        let (status, body) = decide(&app, &auth, request, true).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field}={value}: {body}");
    }

    // The web app's fixed address works too.
    let mut request = authorization_request();
    request["client_id"] = json!(CLAUDE_CLIENT_ID);
    request["redirect_uri"] = json!("https://claude.ai/api/mcp/auth_callback");
    let (status, _) = decide(&app, &auth, request, true).await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn super_admins_and_impersonators_cannot_connect_apps(pool: PgPool) {
    let (app, state) = mcp_app(pool.clone());
    let root = user(&pool, "root", Role::SuperAdmin).await;
    let operator = user(&pool, "operator", Role::Operator).await;
    let auth = common::bearer_for(&state, root, Role::SuperAdmin);
    let (status, _) = decide(&app, &auth, authorization_request(), true).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let mut session = Session::login(&app, "", "root@example.com", PASSWORD)
        .await
        .unwrap();
    let target = Some(json!({ "user_id": operator }));
    assert_eq!(
        session.change(&app, "impersonate", target).await,
        StatusCode::OK
    );
    let (status, _) = decide(&app, &session.bearer, authorization_request(), true).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn codes_need_their_verifier_and_work_once(pool: PgPool) {
    let (app, state) = mcp_app(pool.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let auth = common::bearer_for(&state, operator, Role::Operator);

    let code = authorization_code(&app, &auth).await;
    for (field, value) in [
        (
            "code_verifier",
            "another-verifier-of-at-least-forty-three-chars",
        ),
        ("redirect_uri", "http://localhost:4000/callback"),
        ("client_id", CLAUDE_CLIENT_ID),
        ("code", "unknown"),
    ] {
        let mut form = code_form(&code);
        form.iter_mut().find(|(key, _)| *key == field).unwrap().1 = value;
        let (status, body) = token(&app, &form).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field}");
        assert_eq!(body["error"], "invalid_grant", "{field}");
    }

    let (status, tokens) = redeem(&app, &code).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    let access = tokens["access_token"].as_str().unwrap();
    assert!(tool(&app, access, "get_current_user", json!({}))
        .await
        .is_ok());

    // A replayed code means that it leaked: the tokens it yielded die with it.
    assert_eq!(redeem(&app, &code).await.1["error"], "invalid_grant");
    let (status, _, _) = rpc(&app, Some(access), "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Of two simultaneous attempts only one gets tokens.
    let code = authorization_code(&app, &auth).await;
    let (one, two) = tokio::join!(redeem(&app, &code), redeem(&app, &code));
    let mut statuses = [one.0, two.0];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::BAD_REQUEST]);

    let expired = authorization_code(&app, &auth).await;
    sqlx::query("UPDATE oauth_connections SET created_at = NOW() - INTERVAL '1 minute'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(redeem(&app, &expired).await.1["error"], "invalid_grant");

    let (_, body) = token(&app, &[("grant_type", "password")]).await;
    assert_eq!(body["error"], "unsupported_grant_type");
}

#[sqlx::test(migrations = "./migrations")]
async fn refresh_tokens_rotate_and_a_late_replay_ends_the_connection(pool: PgPool) {
    let (app, state) = mcp_app(pool.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let auth = common::bearer_for(&state, operator, Role::Operator);
    let first = connect(&app, &auth).await;
    let first_refresh = first["refresh_token"].as_str().unwrap();

    let (status, second) = refresh(&app, first_refresh).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_ne!(second["refresh_token"], first["refresh_token"]);
    let access = second["access_token"].as_str().unwrap();

    // A retry right after a lost response is not theft.
    assert_eq!(refresh(&app, first_refresh).await.0, StatusCode::OK);
    sqlx::query("UPDATE oauth_tokens SET used_at = used_at - INTERVAL '1 minute'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        refresh(&app, first_refresh).await.1["error"],
        "invalid_grant"
    );
    let (status, _, _) = rpc(&app, Some(access), "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let second_refresh = second["refresh_token"].as_str().unwrap();
    assert_eq!(
        refresh(&app, second_refresh).await.1["error"],
        "invalid_grant"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn mcp_and_rest_tokens_are_not_interchangeable(pool: PgPool) {
    let (app, state) = mcp_app(pool.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let auth = common::bearer_for(&state, operator, Role::Operator);
    let tokens = connect(&app, &auth).await;

    let rest = auth.strip_prefix("Bearer ").unwrap();
    let refresh_token = tokens["refresh_token"].as_str().unwrap();
    for wrong in [rest, refresh_token] {
        let (status, _, _) = rpc(&app, Some(wrong), "tools/list", json!({})).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let access = format!("Bearer {}", tokens["access_token"].as_str().unwrap());
    let (status, _) = call(&app, Method::GET, "/api/v1/tickets/search", None, &access).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    sqlx::query("UPDATE oauth_tokens SET expires_at = NOW() WHERE kind = 'access'")
        .execute(&pool)
        .await
        .unwrap();
    let access = tokens["access_token"].as_str().unwrap();
    let (status, _, _) = rpc(&app, Some(access), "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "./migrations")]
async fn users_disconnect_their_own_apps_and_a_new_password_disconnects_all(pool: PgPool) {
    let (app, state) = mcp_app(pool.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let other = user(&pool, "other", Role::Operator).await;
    let auth = common::bearer_for(&state, operator, Role::Operator);
    let other_auth = common::bearer_for(&state, other, Role::Operator);
    let list = "/api/v1/oauth/connections";

    // A consent whose code was never redeemed is no connection yet.
    authorization_code(&app, &auth).await;
    let (_, page) = call(&app, Method::GET, list, None, &auth).await;
    assert_eq!(page["total"], 0);

    let access = connected(&app, &state, operator, Role::Operator).await;
    let (_, page) = call(&app, Method::GET, list, None, &auth).await;
    assert_eq!(page["total"], 1, "{page}");
    assert_eq!(page["items"][0]["client_name"], "Claude Code");
    let one = format!("{list}/{}", page["items"][0]["id"].as_str().unwrap());

    let (_, page) = call(&app, Method::GET, list, None, &other_auth).await;
    assert_eq!(page["total"], 0);
    let (status, _) = call(&app, Method::DELETE, &one, None, &other_auth).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&app, Method::DELETE, &one, None, &auth).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = rpc(&app, Some(&access), "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let tokens = connect(&app, &auth).await;
    let body = json!({ "current_password": PASSWORD, "new_password": "AnotherPassword123!" });
    let uri = "/api/v1/auth/me/password";
    let (status, _) = call(&app, Method::POST, uri, Some(body), &auth).await;
    assert_eq!(status, StatusCode::OK);
    let access = tokens["access_token"].as_str().unwrap();
    let (status, _, _) = rpc(&app, Some(access), "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let refresh_token = tokens["refresh_token"].as_str().unwrap();
    assert_eq!(
        refresh(&app, refresh_token).await.1["error"],
        "invalid_grant"
    );
    // Nor can the session that the password change ended connect a new app.
    let (status, _) = decide(&app, &auth, authorization_request(), true).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "./migrations")]
async fn initialize_and_tool_list_follow_the_role(pool: PgPool) {
    let (app, state) = mcp_app(pool.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let requester = user(&pool, "requester", Role::Requester).await;
    let operator = connected(&app, &state, operator, Role::Operator).await;
    let requester = connected(&app, &state, requester, Role::Requester).await;

    let params = json!({
        "protocolVersion": "2025-11-25", "capabilities": {},
        "clientInfo": { "name": "test", "version": "1" },
    });
    let (status, _, body) = rpc(&app, Some(&operator), "initialize", params).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["serverInfo"]["name"], "kinet");
    assert!(body["result"]["capabilities"]["tools"].is_object());

    let names = |body: &Value| -> Vec<String> {
        let tools = body["result"]["tools"].as_array().expect("tools");
        let name = |tool: &Value| tool["name"].as_str().unwrap().to_string();
        tools.iter().map(name).collect()
    };
    let (_, _, body) = rpc(&app, Some(&operator), "tools/list", json!({})).await;
    assert_eq!(
        names(&body),
        [
            "get_current_user",
            "get_ticket_schema",
            "search_tickets",
            "read_attachment",
            "list_notifications",
            "mark_notifications_read",
            "get_ticket",
            "find_assignees",
            "create_ticket",
            "update_ticket",
            "add_comment",
            "upload_attachment",
            "add_link",
            "remove_link",
        ]
    );
    let (_, _, body) = rpc(&app, Some(&requester), "tools/list", json!({})).await;
    assert_eq!(
        names(&body),
        [
            "get_current_user",
            "get_ticket_schema",
            "search_tickets",
            "read_attachment",
            "list_notifications",
            "mark_notifications_read",
            "get_ticket",
            "create_ticket",
            "add_comment",
            "upload_attachment",
        ]
    );
    for hidden in ["update_ticket", "find_assignees", "add_link", "nonsense"] {
        assert!(tool(&app, &requester, hidden, json!({})).await.is_err());
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn operators_manage_a_ticket_through_tools(pool: PgPool) {
    let (app, state) = mcp_app(pool.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let colleague = user(&pool, "colleague", Role::Operator).await;
    let mcp = connected(&app, &state, operator, Role::Operator).await;

    let schema = tool(&app, &mcp, "get_ticket_schema", json!({}))
        .await
        .unwrap();
    let fields = schema["fields"].as_array().unwrap();
    let priority = fields
        .iter()
        .find(|f| f["field_key"] == "priority")
        .unwrap();
    assert!(!priority["options"].as_array().unwrap().is_empty());

    let new = json!({ "ticket_type": "incident", "title": "Mail is down" });
    let ticket = tool(&app, &mcp, "create_ticket", new).await.unwrap();
    assert_eq!(ticket["ticket_key"], "INC-1");
    assert_eq!(ticket["requester_id"], json!(operator));
    let id = ticket["id"].as_str().unwrap();
    assert_eq!(ticket["url"], format!("{BASE}/ops/tickets/{id}"));

    let found = tool(&app, &mcp, "find_assignees", json!({ "text": "COLLEAGUE" })).await;
    let found = found.unwrap();
    assert_eq!(found["users"].as_array().unwrap().len(), 1);
    assert_eq!(found["users"][0]["id"], json!(colleague));
    assert_eq!(found["more_users"], false);

    let new = json!({ "ticket_type": "incident", "title": "For Bob", "requester_name": "Bob" });
    let error = tool(&app, &mcp, "create_ticket", new).await.unwrap_err();
    assert_eq!(error["code"], "validation_error", "whose ticket is it?");

    // Keys are accepted in any case.
    let update = json!({
        "ticket": "inc-1", "expected_version": 1,
        "changes": { "assignee_id": colleague, "title": "Mail is slow" },
        "previous": { "assignee_id": null, "title": "Mail is down" },
    });
    let updated = tool(&app, &mcp, "update_ticket", update).await.unwrap();
    assert_eq!(updated["title"], "Mail is slow");
    assert_eq!(updated["version"], 2);

    // The version is stale and the title changed since: refused, with the current value.
    let stale = json!({
        "ticket": id, "expected_version": 1, "changes": { "title": "Mail is broken" },
        "previous": { "title": "Mail is down" },
    });
    let conflict = tool(&app, &mcp, "update_ticket", stale).await.unwrap_err();
    assert_eq!(conflict["code"], "conflict");
    let field = &conflict["details"]["conflicts"][0];
    assert_eq!(field["field"], "title");
    assert_eq!(field["server_value"], "Mail is slow");

    // The version is just as stale, but nobody touched the description.
    let disjoint = json!({
        "ticket": id, "expected_version": 1, "changes": { "description": "Since 9:00" },
        "previous": { "description": "" },
    });
    let updated = tool(&app, &mcp, "update_ticket", disjoint).await.unwrap();
    assert_eq!(updated["description"], "Since 9:00");
    assert_eq!(updated["title"], "Mail is slow");
    assert_eq!(updated["version"], 3);

    let unassign = json!({
        "ticket": id, "expected_version": 3, "changes": { "assignee_id": null },
        "previous": { "assignee_id": colleague },
    });
    let updated = tool(&app, &mcp, "update_ticket", unassign).await.unwrap();
    assert_eq!(updated["assignee_id"], Value::Null);
    for (args, code) in [
        (
            json!({ "ticket": id, "changes": { "title": "x" }, "previous": {} }),
            "validation_error",
        ),
        (
            json!({ "ticket": id, "expected_version": 4, "changes": {}, "previous": {} }),
            "validation_error",
        ),
        (
            json!({
                "ticket": id, "expected_version": 4,
                "changes": { "status": "bogus" }, "previous": {},
            }),
            "validation_error",
        ),
        (
            json!({
                "ticket": id, "expected_version": 4,
                "changes": { "description": null, "priority": "high" }, "previous": {},
            }),
            "validation_error",
        ),
        (
            json!({
                "ticket": "INC-99", "expected_version": 1,
                "changes": { "title": "x" }, "previous": {},
            }),
            "not_found",
        ),
    ] {
        let error = tool(&app, &mcp, "update_ticket", args).await.unwrap_err();
        assert_eq!(error["code"], code, "{error}");
    }

    let note = json!({ "ticket": "INC-1", "body": "Checking logs", "visibility": "internal" });
    tool(&app, &mcp, "add_comment", note).await.unwrap();
    let args = json!({ "ticket": "INC-1", "include_history": true });
    let detail = tool(&app, &mcp, "get_ticket", args).await.unwrap();
    let comment = &detail["comments"]["items"][0];
    assert_eq!(comment["body"], "Checking logs");
    assert_eq!(comment["visibility"], "internal");
    assert_eq!(comment.get("author_avatar_style"), None);
    // Newest first. All are the user's, marked as MCP.
    let history = detail["history"]["items"].as_array().unwrap();
    let actions: Vec<_> = history.iter().map(|entry| &entry["action"]).collect();
    assert_eq!(
        actions,
        ["comment_added", "updated", "updated", "updated", "created"]
    );
    for entry in history {
        assert_eq!(entry["actor_id"], json!(operator));
        assert!(entry["request_id"].as_str().unwrap().starts_with("mcp-"));
    }

    // Assigning notified the colleague like any other assignment.
    let notified: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications WHERE user_id = $1 AND notification_type = 'ticket_assigned'",
    )
    .bind(colleague)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(notified, 1);

    let search = json!({ "text": "slow", "filters": ["ticket_type:eq:incident"], "limit": 5 });
    let page = tool(&app, &mcp, "search_tickets", search).await.unwrap();
    assert_eq!(page["total"], 1);
    let search = json!({ "text": "a & b=c#d:e" });
    let page = tool(&app, &mcp, "search_tickets", search).await.unwrap();
    assert_eq!(page["total"], 0);
    let bad = json!({ "filters": ["nonsense:eq:1"] });
    let error = tool(&app, &mcp, "search_tickets", bad).await.unwrap_err();
    assert_eq!(error["code"], "validation_error");
}

#[sqlx::test(migrations = "./migrations")]
async fn find_assignees_says_when_it_leaves_some_out(pool: PgPool) {
    let (app, state) = mcp_app(pool.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let mcp = connected(&app, &state, operator, Role::Operator).await;
    for (count, more) in [(50, false), (51, true)] {
        sqlx::query(
            "INSERT INTO user_groups (id, tenant_id, name, slug)
             SELECT gen_random_uuid(), tenant_id, 'Team ' || n, 'team-' || n
             FROM users, generate_series(1, $2) n WHERE users.id = $1
             ON CONFLICT DO NOTHING",
        )
        .bind(operator)
        .bind(count)
        .execute(&pool)
        .await
        .unwrap();
        let args = json!({ "text": "team-" });
        let found = tool(&app, &mcp, "find_assignees", args).await.unwrap();
        assert_eq!(found["groups"].as_array().unwrap().len(), 50);
        assert_eq!(found["more_groups"], more);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn requesters_see_only_their_own_public_side(pool: PgPool) {
    let (app, state) = mcp_app(pool.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let requester = user(&pool, "requester", Role::Requester).await;
    let staff = connected(&app, &state, operator, Role::Operator).await;
    let mcp = connected(&app, &state, requester, Role::Requester).await;

    let new = json!({ "ticket_type": "incident", "title": "Internal outage" });
    let hidden = tool(&app, &staff, "create_ticket", new.clone())
        .await
        .unwrap();
    let error = tool(&app, &mcp, "create_ticket", new).await.unwrap_err();
    assert_eq!(error["code"], "validation_error");

    let new = json!({ "ticket_type": "inquiry", "title": "How do I print?" });
    let ticket = tool(&app, &mcp, "create_ticket", new).await.unwrap();
    assert_eq!(ticket["requester_id"], json!(requester));
    assert_eq!(ticket.get("assignee_id"), None);
    let id = ticket["id"].as_str().unwrap();
    assert_eq!(ticket["url"], format!("{BASE}/portal/tickets/{id}"));

    let note = json!({ "ticket": id, "body": "secret", "visibility": "internal" });
    tool(&app, &staff, "add_comment", note.clone())
        .await
        .unwrap();
    let error = tool(&app, &mcp, "add_comment", note).await.unwrap_err();
    assert_eq!(
        error["code"], "validation_error",
        "visibility is not theirs to choose"
    );
    let reply = json!({ "ticket": "INQ-1", "body": "Any news?" });
    tool(&app, &mcp, "add_comment", reply).await.unwrap();

    let detail = tool(&app, &mcp, "get_ticket", json!({ "ticket": "INQ-1" })).await;
    let detail = detail.unwrap();
    assert_eq!(detail["comments"]["total"], 1);
    assert_eq!(detail["comments"]["items"][0]["body"], "Any news?");

    let page = tool(&app, &mcp, "search_tickets", json!({})).await.unwrap();
    assert_eq!(page["total"], 1);
    for ticket in [&hidden["id"], &hidden["ticket_key"]] {
        let error = tool(&app, &mcp, "get_ticket", json!({ "ticket": ticket })).await;
        assert_eq!(error.unwrap_err()["code"], "not_found");
    }
}

/// Sends `file` to an upload URL the way curl does, but in chunks of 7 bytes.
async fn send_file(app: &Router, url: &Value, file: &[u8]) -> (StatusCode, Value) {
    let path = url.as_str().unwrap().strip_prefix(BASE).expect("our URL");
    let body = common::chunked_body(file, 7).await;
    let request = Request::put(path).body(body).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let (status, _, body) = common::read_response_json(response).await;
    (status, body)
}

#[sqlx::test(migrations = "./migrations")]
async fn operators_link_tickets(pool: PgPool) {
    let (app, state) = mcp_app(pool.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let mcp = connected(&app, &state, operator, Role::Operator).await;
    for kind in ["incident", "problem"] {
        let new = json!({ "ticket_type": kind, "title": kind });
        tool(&app, &mcp, "create_ticket", new).await.unwrap();
    }

    let args = json!({ "ticket": "INC-1", "link_type": "caused_by", "target_ticket": "PRB-1" });
    let link = tool(&app, &mcp, "add_link", args.clone()).await.unwrap();
    assert_eq!(link["direction"], "outgoing");
    assert_eq!(link["peer_ticket_key"], "PRB-1");
    let again = tool(&app, &mcp, "add_link", args).await.unwrap();
    assert_eq!(again["id"], link["id"], "an existing link is kept");
    // The same link type the other way round is another link.
    let args = json!({ "ticket": "PRB-1", "link_type": "caused_by", "target_ticket": "INC-1" });
    let back = tool(&app, &mcp, "add_link", args).await.unwrap();
    assert_eq!(back["direction"], "outgoing");
    assert_ne!(back["id"], link["id"]);

    for (target, code) in [("INC-1", "validation_error"), ("PRB-9", "not_found")] {
        let args = json!({ "ticket": "INC-1", "link_type": "related_to", "target_ticket": target });
        let error = tool(&app, &mcp, "add_link", args).await.unwrap_err();
        assert_eq!(error["code"], code, "{error}");
    }

    // A link can be removed from either end, once.
    let args = json!({ "ticket": "PRB-1", "link_id": link["id"] });
    let removed = tool(&app, &mcp, "remove_link", args.clone()).await;
    assert_eq!(removed.unwrap()["removed"]["id"], link["id"]);
    let error = tool(&app, &mcp, "remove_link", args).await.unwrap_err();
    assert_eq!(error["code"], "not_found");

    let args = json!({ "ticket": "INC-1", "include_history": true });
    let detail = tool(&app, &mcp, "get_ticket", args).await.unwrap();
    assert_eq!(detail["links"]["total"], 1);
    assert_eq!(detail["links"]["items"][0]["direction"], "incoming");
    let history = detail["history"]["items"].as_array().unwrap();
    let actions: Vec<_> = history.iter().map(|entry| &entry["action"]).collect();
    assert_eq!(actions, ["link_removed", "link_added", "created"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn agents_upload_and_read_attachments(pool: PgPool) {
    let (app, state) = mcp_app(pool.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let requester = user(&pool, "requester", Role::Requester).await;
    let staff = connected(&app, &state, operator, Role::Operator).await;
    let mcp = connected(&app, &state, requester, Role::Requester).await;
    let new = json!({ "ticket_type": "inquiry", "title": "Printer" });
    let ticket = tool(&app, &mcp, "create_ticket", new).await.unwrap();

    // Text goes in the arguments, also when it takes several parts.
    let log = "paper jam \u{7d19}\n".repeat(12);
    let args = json!({
        "ticket": "INQ-1", "filename": "print.log", "visibility": "internal", "text": log,
    });
    let stored = tool(&app, &staff, "upload_attachment", args).await.unwrap();
    let internal = &stored["attachment"];
    assert_eq!(internal["content_type"], "text/plain");
    assert_eq!(internal["sha256"], hex::encode(Sha256::digest(&log)));
    let args = json!({ "ticket": "INQ-1", "attachment_id": internal["id"] });
    let read = tool(&app, &staff, "read_attachment", args.clone()).await;
    assert_eq!(read.unwrap()["text"], log);

    // Requesters neither see nor read internal files, nor choose the visibility.
    let detail = tool(&app, &mcp, "get_ticket", json!({ "ticket": "INQ-1" })).await;
    let detail = detail.unwrap();
    assert_eq!(detail["attachments"]["total"], 0);
    assert_eq!(detail.get("links"), None);
    let error = tool(&app, &mcp, "read_attachment", args).await.unwrap_err();
    assert_eq!(error["code"], "not_found");
    let args = json!({
        "ticket": "INQ-1", "filename": "a.txt", "visibility": "internal", "text": "a",
    });
    let error = tool(&app, &mcp, "upload_attachment", args).await;
    assert_eq!(error.unwrap_err()["code"], "validation_error");

    // Other files go to a URL.
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend((0..192u8).chain(0..50));
    let ask = json!({
        "ticket": "INQ-1", "filename": "photo.png", "content_type": "image/png",
        "size_bytes": png.len(),
    });
    let upload = tool(&app, &mcp, "upload_attachment", ask.clone()).await;
    let upload = upload.unwrap();
    let url = &upload["upload_url"];
    let (status, body) = send_file(&app, url, &png[..20]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "too short: {body}");
    let (status, body) = send_file(&app, url, &png).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["id"], upload["attachment_id"]);
    assert_eq!(body["visibility"], "public");
    assert_eq!(body["sha256"], hex::encode(Sha256::digest(&png)));
    let (status, again) = send_file(&app, url, &png).await;
    assert_eq!((status, &again["id"]), (StatusCode::OK, &body["id"]));

    // The agent sees the picture.
    let args = json!({
        "name": "read_attachment",
        "arguments": { "ticket": "INQ-1", "attachment_id": body["id"] },
    });
    let (_, _, read) = rpc(&app, Some(&mcp), "tools/call", args).await;
    let image = &read["result"]["content"][1];
    assert_eq!(image["type"], "image");
    assert_eq!(image["mimeType"], "image/png");
    let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
    assert_eq!(image["data"], encoded);

    // A file of another size than announced is refused, and its session ends.
    for wrong in [&png[..100], &[&png[..], b"more"].concat()[..]] {
        let upload = tool(&app, &mcp, "upload_attachment", ask.clone()).await;
        let url = &upload.unwrap()["upload_url"];
        let (status, body) = send_file(&app, url, wrong).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        let (status, _) = send_file(&app, url, &png).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    let open: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM attachment_upload_sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(open, 0);

    // Files an agent cannot read come with a link that needs no sign-in.
    let args = json!({
        "ticket": "INQ-1", "filename": "a.bin", "text": "a\u{0}b",
        "content_type": "application/octet-stream",
    });
    let stored = tool(&app, &mcp, "upload_attachment", args).await.unwrap();
    let args = json!({ "ticket": "INQ-1", "attachment_id": stored["attachment"]["id"] });
    let error = tool(&app, &mcp, "read_attachment", args).await.unwrap_err();
    assert_eq!(error["code"], "unreadable_attachment");
    let url = error["details"]["download_url"].as_str().unwrap();
    let path = url.strip_prefix(BASE).unwrap();
    let response = common::send_request(&app, Method::GET, path, None, None, None).await;
    assert_eq!(response.status(), StatusCode::OK);

    // Bad arguments and the REST API's own rules.
    let id = &ticket["id"];
    for (extra, code) in [
        (json!({ "filename": "a.txt" }), "validation_error"),
        (
            json!({ "filename": "a.txt", "text": "a", "size_bytes": 1 }),
            "validation_error",
        ),
        (
            json!({ "filename": "a.html", "text": "a" }),
            "validation_error",
        ),
        (
            json!({ "filename": "a.txt", "text": "a", "comment_id": id }),
            "not_found",
        ),
    ] {
        let mut args = extra;
        args["ticket"] = id.clone();
        args["visibility"] = json!("public");
        let error = tool(&app, &staff, "upload_attachment", args).await;
        assert_eq!(error.unwrap_err()["code"], code);
    }

    // History names the uploader and marks the upload as an agent's, whichever way it came.
    let marked: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT actor_id, request_id LIKE 'mcp-%' FROM ticket_audit_logs
         WHERE action = 'attachment_added' ORDER BY created_at",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        marked,
        [(operator, true), (requester, true), (requester, true)]
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn upload_urls_do_one_thing_and_end_with_the_users_access(pool: PgPool) {
    let (app, state) = mcp_app(pool.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let mcp = connected(&app, &state, operator, Role::Operator).await;
    let new = json!({ "ticket_type": "incident", "title": "Mail is down" });
    tool(&app, &mcp, "create_ticket", new).await.unwrap();
    let ask = json!({
        "ticket": "INC-1", "filename": "a.bin", "visibility": "public", "size_bytes": 3,
    });
    let upload = tool(&app, &mcp, "upload_attachment", ask).await.unwrap();
    let url = &upload["upload_url"];
    let (_, token) = url.as_str().unwrap().split_once("token=").unwrap();

    let auth = format!("Bearer {token}");
    let (status, _) = call(&app, Method::GET, "/api/v1/auth/me", None, &auth).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "not an access token");
    let download = format!("/api/v1/attachments/download?token={token}");
    let response = common::send_request(&app, Method::GET, &download, None, None, None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let access = common::bearer_for(&state, operator, Role::Operator);
    let access = access.trim_start_matches("Bearer ");
    let other = json!(format!("{BASE}/api/v1/attachments/upload?token={access}"));
    let (status, _) = send_file(&app, &other, b"abc").await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "access tokens do not upload"
    );

    sqlx::query("UPDATE users SET is_active = FALSE WHERE id = $1")
        .bind(operator)
        .execute(&pool)
        .await
        .unwrap();
    let (status, _) = send_file(&app, url, b"abc").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "the user was deactivated");
}

/// How many upload sessions exist, and whether all of them end soon after an unused URL does.
async fn open_sessions(pool: &PgPool) -> (i64, bool) {
    sqlx::query_as(
        "SELECT COUNT(*), COALESCE(BOOL_AND(expires_at BETWEEN NOW() + INTERVAL '10 minutes'
                                                       AND NOW() + INTERVAL '15 minutes'), TRUE)
         FROM attachment_upload_sessions",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn failed_uploads_can_be_finished_or_leave_nothing_behind(pool: PgPool) {
    let (app, state) = mcp_app(pool.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let mcp = connected(&app, &state, operator, Role::Operator).await;
    let new = json!({ "ticket_type": "incident", "title": "Mail is down" });
    tool(&app, &mcp, "create_ticket", new).await.unwrap();
    let file = [7u8; 150];
    let ask = json!({
        "ticket": "INC-1", "filename": "a.bin", "visibility": "public", "size_bytes": file.len(),
    });
    let execute = |sql: &'static str| {
        let pool = pool.clone();
        async move { sqlx::raw_sql(sql).execute(&pool).await.unwrap() }
    };

    // The file is stored, but the last step fails: sending it again finishes the upload.
    let upload = tool(&app, &mcp, "upload_attachment", ask.clone()).await;
    let url = &upload.unwrap()["upload_url"];
    assert_eq!(open_sessions(&pool).await, (1, true), "unused URL");
    execute("ALTER TABLE tickets RENAME TO tickets_gone").await;
    let (status, body) = send_file(&app, url, &file).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_eq!(open_sessions(&pool).await, (1, true), "stored file");
    execute("ALTER TABLE tickets_gone RENAME TO tickets").await;
    let (status, body) = send_file(&app, url, &file).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["sha256"], hex::encode(Sha256::digest(file)));
    assert_eq!(open_sessions(&pool).await.0, 0);

    // Once the stored parts are used up, trying again cannot help and ends the session.
    execute(
        "CREATE FUNCTION fail() RETURNS trigger LANGUAGE plpgsql
             AS $$ BEGIN RAISE EXCEPTION 'no'; END $$;
         CREATE TRIGGER fail BEFORE INSERT ON ticket_attachments
             FOR EACH ROW EXECUTE FUNCTION fail()",
    )
    .await;
    let upload = tool(&app, &mcp, "upload_attachment", ask).await;
    let url = &upload.unwrap()["upload_url"];
    for (expected, open) in [
        (StatusCode::INTERNAL_SERVER_ERROR, 1),
        (StatusCode::INTERNAL_SERVER_ERROR, 0),
        (StatusCode::NOT_FOUND, 0),
    ] {
        let (status, body) = send_file(&app, url, &file).await;
        assert_eq!(status, expected, "{body}");
        assert_eq!(open_sessions(&pool).await.0, open);
    }

    // An agent that passed text has no URL to try again with.
    let args = json!({
        "ticket": "INC-1", "filename": "a.txt", "visibility": "public", "text": "a",
    });
    let error = tool(&app, &mcp, "upload_attachment", args).await;
    assert_eq!(error.unwrap_err()["code"], "internal_error");
    assert_eq!(open_sessions(&pool).await.0, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_file_keeps_its_tenants_slot_but_shares_the_servers(pool: PgPool) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let (app, state) = mcp_app(pool.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let mcp = connected(&app, &state, operator, Role::Operator).await;
    let new = json!({ "ticket_type": "incident", "title": "Mail is down" });
    tool(&app, &mcp, "create_ticket", new).await.unwrap();
    let ask = json!({
        "ticket": "INC-1", "filename": "a.bin", "visibility": "public", "size_bytes": 200,
    });
    let upload = tool(&app, &mcp, "upload_attachment", ask).await.unwrap();
    let path = upload["upload_url"].as_str().unwrap();
    let path = path.strip_prefix(BASE).unwrap();

    let acquire = |tenant: Uuid| {
        let limiter = state.upload_limiter.clone();
        let wait = std::time::Duration::from_secs(20);
        tokio::spawn(async move { limiter.acquire(tenant, Uuid::now_v7(), None, wait).await })
    };
    let is_waiting = async |task: &mut tokio::task::JoinHandle<_>| {
        let wait = std::time::Duration::from_millis(200);
        tokio::time::timeout(wait, task).await.is_err()
    };
    // Leaves one of the tenant's two slots and one of the server's four.
    let _others = [
        acquire(DEFAULT_TENANT_ID).await.unwrap().unwrap(),
        acquire(Uuid::now_v7()).await.unwrap().unwrap(),
        acquire(Uuid::now_v7()).await.unwrap().unwrap(),
    ];

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut client = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let head = format!(
        "PUT {path} HTTP/1.1\r\nHost: x\r\nContent-Length: 200\r\nConnection: close\r\n\r\n"
    );
    client.write_all(head.as_bytes()).await.unwrap();
    client.write_all(&[1; 10]).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    let mut next = acquire(DEFAULT_TENANT_ID);
    let mut stranger = acquire(Uuid::now_v7());
    assert!(is_waiting(&mut next).await, "the file has the slot");
    assert!(is_waiting(&mut stranger).await, "the server is full");
    client.write_all(&[1; 130]).await.unwrap();
    let wait = std::time::Duration::from_secs(5);
    let stranger = tokio::time::timeout(wait, stranger).await;
    let stranger = stranger.expect("another tenant gets its turn after a part");
    assert!(is_waiting(&mut next).await, "the same tenant does not");
    drop(stranger);
    client.write_all(&[1; 60]).await.unwrap();
    let mut response = String::new();
    client.read_to_string(&mut response).await.unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(next.await.unwrap().is_ok(), "the slot is passed on");
    server.abort();
}

#[sqlx::test(migrations = "./migrations")]
async fn attachment_tools_say_when_there_is_no_storage(pool: PgPool) {
    let (_, mut state) = mcp_app(pool.clone());
    state.storage = None;
    let app = kinet_api::build_router(state.clone());
    let operator = user(&pool, "operator", Role::Operator).await;
    let mcp = connected(&app, &state, operator, Role::Operator).await;
    let new = json!({ "ticket_type": "incident", "title": "Mail is down" });
    tool(&app, &mcp, "create_ticket", new).await.unwrap();
    let args = json!({
        "ticket": "INC-1", "filename": "a.txt", "visibility": "public", "text": "a",
    });
    let error = tool(&app, &mcp, "upload_attachment", args).await;
    assert_eq!(error.unwrap_err()["code"], "service_unavailable");
}
