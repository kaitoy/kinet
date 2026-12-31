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
use kinet_api::auth::Role;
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
            "get_ticket",
            "find_assignees",
            "create_ticket",
            "update_ticket",
            "add_comment",
        ]
    );
    let (_, _, body) = rpc(&app, Some(&requester), "tools/list", json!({})).await;
    assert_eq!(
        names(&body),
        [
            "get_current_user",
            "get_ticket_schema",
            "search_tickets",
            "get_ticket",
            "create_ticket",
            "add_comment",
        ]
    );
    for hidden in ["update_ticket", "find_assignees", "nonsense"] {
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
