//! Self-service sign-up: request, confirmation link, limits, and isolation of the new tenant.

mod common;

use std::sync::Arc;

use axum::http::{header, Method, StatusCode};
use axum::Router;
use common::MockEmailSender;
use kinet_api::auth::{Role, DEFAULT_TENANT_ID};
use kinet_api::config::Config;
use kinet_api::notifications::smtp::EmailSendError;
use kinet_api::AppState;
use serde_json::{json, Value};
use sqlx::PgPool;

const PASSWORD: &str = "SignupPass123!";
const SIGNUP: &str = "/api/v1/auth/signup";
const COMPLETE: &str = "/api/v1/auth/signup/complete";

struct Env {
    app: Router,
    state: AppState,
    mail: Arc<MockEmailSender>,
    pool: PgPool,
}

/// An app offering sign-up, after `adjust` changed its configuration.
async fn setup(pool: &PgPool, adjust: impl FnOnce(&mut Config)) -> Env {
    common::enable_smtp(pool).await;
    let mut config = Config::for_test("postgres://unused");
    config.app_base_url = Some("https://kinet.example.com".to_string());
    config.signup_enabled = true;
    adjust(&mut config);
    let mail = Arc::new(MockEmailSender::new());
    let (app, state) = common::test_app_with_email_sender(pool.clone(), config, mail.clone());
    Env {
        app,
        state,
        mail,
        pool: pool.clone(),
    }
}

fn form(email: &str) -> Value {
    json!({
        "organization_name": "Acme, Inc.", "display_name": "Ann Admin", "email": email
    })
}

impl Env {
    async fn post(&self, uri: &str, body: Value, host: &str) -> (StatusCode, Value) {
        let headers = [(header::HOST, host)];
        let resp =
            common::send_request_with_headers(&self.app, Method::POST, uri, Some(body), headers)
                .await;
        let (status, _, body) = common::read_response_json(resp).await;
        (status, body)
    }

    async fn signup(&self, body: Value) -> StatusCode {
        self.post(SIGNUP, body, "kinet.example.com").await.0
    }

    async fn complete(&self, token: &str) -> (StatusCode, Value) {
        let body = json!({ "token": token, "password": PASSWORD });
        self.post(COMPLETE, body, "kinet.example.com").await
    }

    /// Requests a sign-up and returns the token mailed for it.
    async fn token_for(&self, email: &str) -> String {
        assert_eq!(self.signup(form(email)).await, StatusCode::NO_CONTENT);
        let mail = self.mail.sent_messages().pop().unwrap().message;
        mail.body
            .lines()
            .find_map(|line| line.strip_prefix("https://kinet.example.com/signup/verify#"))
            .expect("link in email")
            .to_string()
    }

    async fn count(&self, table: &str) -> i64 {
        sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn offered(&self, host: &str) -> bool {
        let uri = "/api/v1/auth/login-options";
        let headers = [(header::HOST, host)];
        let resp =
            common::send_request_with_headers(&self.app, Method::GET, uri, None, headers).await;
        let (status, _, body) = common::read_response_json(resp).await;
        assert_eq!(status, StatusCode::OK);
        body["signup"].as_bool().unwrap()
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn a_visitor_becomes_admin_of_a_new_tenant(pool: PgPool) {
    let env = setup(&pool, |_| {}).await;
    common::create_local_user(
        &pool,
        "other@example.com",
        "Other",
        PASSWORD,
        Role::Admin,
        true,
    )
    .await;
    assert!(env.offered("kinet.example.com").await);

    let token = env.token_for(" Ann@Example.com ").await;
    assert_eq!(env.count("tenants").await, 1, "nothing before confirming");
    let sent = env.mail.sent_messages()[0].message.clone();
    assert_eq!(sent.to, "ann@example.com");
    assert!(!sent.body.contains("Acme, Inc."), "no visitor text in mail");
    let stored: String = sqlx::query_scalar("SELECT token_hash FROM pending_signups")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_ne!(stored, token);

    let resp = common::send_request(
        &env.app,
        Method::POST,
        COMPLETE,
        Some(json!({ "token": token, "password": PASSWORD })),
        None,
        None,
    )
    .await;
    let (status, headers, session) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert!(common::extract_cookie_value(&headers, "kinet_refresh").is_some());
    assert_eq!(session["user"]["role"], "admin");
    assert_eq!(session["tenant"]["display_name"], "Acme, Inc.");
    let slug = session["tenant"]["slug"].as_str().unwrap();
    assert!(slug.starts_with("acme-inc-"), "{slug}");
    assert!(sent.body.contains(slug), "the mail names the tenant");
    assert_eq!(env.count("pending_signups").await, 0);

    // The new admin sees only their own tenant, which has the built-in ticket fields.
    let bearer = format!("Bearer {}", session["access_token"].as_str().unwrap());
    let (status, users) = common::call(&env.app, Method::GET, "/api/v1/users", None, &bearer).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(users["total"], 1);
    assert_eq!(users["items"][0]["email"], "ann@example.com");
    let (_, schema) = common::call(&env.app, Method::GET, "/api/v1/schema", None, &bearer).await;
    assert_eq!(schema["fields"].as_array().unwrap().len(), 31);
    let uri = "/api/v1/platform/tenants";
    let (status, _) = common::call(&env.app, Method::GET, uri, None, &bearer).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let login = json!({ "tenant": slug, "email": "ann@example.com", "password": PASSWORD });
    let (status, _) = env
        .post("/api/v1/auth/login", login, "kinet.example.com")
        .await;
    assert_eq!(status, StatusCode::OK);

    // The same address may own several tenants.
    let token = env.token_for("ann@example.com").await;
    assert_eq!(env.complete(&token).await.0, StatusCode::OK);
    assert_eq!(env.count("tenants").await, 3);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_link_works_once_and_only_until_it_expires(pool: PgPool) {
    let env = setup(&pool, |_| {}).await;
    assert_eq!(env.complete("unknown").await.0, StatusCode::BAD_REQUEST);

    let token = env.token_for("a@example.com").await;
    let (one, two) = tokio::join!(env.complete(&token), env.complete(&token));
    let mut statuses = [one.0, two.0];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::BAD_REQUEST]);
    assert_eq!(env.complete(&token).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(env.count("tenants").await, 2);

    let token = env.token_for("b@example.com").await;
    sqlx::query("UPDATE pending_signups SET expires_at = NOW()")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(env.complete(&token).await.0, StatusCode::BAD_REQUEST);
    // The next sign-up removes expired forms.
    env.token_for("c@example.com").await;
    assert_eq!(env.count("pending_signups").await, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn sign_up_needs_its_settings_and_the_main_address(pool: PgPool) {
    type Adjust = fn(&mut Config);
    let off: [Adjust; 2] = [|c| c.signup_enabled = false, |c| c.app_base_url = None];
    for adjust in off {
        let env = setup(&pool, adjust).await;
        assert!(!env.offered("kinet.example.com").await);
        let status = env.signup(form("a@example.com")).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    let env = setup(&pool, |_| {}).await;
    let token = env.token_for("a@example.com").await;
    let host = "acme.kinet.example.com";
    assert!(!env.offered(host).await);
    let (status, _) = env.post(SIGNUP, form("b@example.com"), host).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = env
        .post(
            COMPLETE,
            json!({ "token": token, "password": PASSWORD }),
            host,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Turning sign-up off also stops links that are already mailed.
    let off = setup(&pool, |c| c.signup_enabled = false).await;
    assert_eq!(off.complete(&token).await.0, StatusCode::FORBIDDEN);

    sqlx::query("UPDATE smtp_settings SET enabled = FALSE")
        .execute(&pool)
        .await
        .unwrap();
    assert!(!env.offered("kinet.example.com").await);
    let status = env.signup(form("b@example.com")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(env.count("tenants").await, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn bad_forms_are_rejected(pool: PgPool) {
    let env = setup(&pool, |_| {}).await;
    for (field, value) in [
        ("organization_name", " "),
        ("display_name", ""),
        ("email", "nobody"),
        ("email", "a<victim@example.com>"),
        ("email", "a@example.com,b@example.com"),
        ("email", "a@example.com\r\nBcc: b@example.com"),
    ] {
        let mut body = form("a@example.com");
        body[field] = json!(value);
        assert_eq!(
            env.signup(body).await,
            StatusCode::BAD_REQUEST,
            "{field}: {value}"
        );
    }
    assert!(env.mail.sent_messages().is_empty());
    assert_eq!(env.count("pending_signups").await, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn one_address_gets_one_mail_a_minute(pool: PgPool) {
    let env = setup(&pool, |_| {}).await;
    let (one, two) = tokio::join!(
        env.signup(form("a@example.com")),
        env.signup(form("A@example.com"))
    );
    let mut statuses = [one, two];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::NO_CONTENT, StatusCode::TOO_MANY_REQUESTS]
    );
    assert_eq!(env.mail.sent_messages().len(), 1);
    env.token_for("b@example.com").await;

    sqlx::query("UPDATE pending_signups SET created_at = NOW() - INTERVAL '61 seconds'")
        .execute(&pool)
        .await
        .unwrap();
    env.token_for("a@example.com").await;
}

#[sqlx::test(migrations = "./migrations")]
async fn one_address_gets_ten_mails_a_day(pool: PgPool) {
    let env = setup(&pool, |_| {}).await;
    let age = "UPDATE pending_signups SET created_at = created_at - INTERVAL '61 seconds'";
    for _ in 0..10 {
        env.token_for("a@example.com").await;
        sqlx::query(age).execute(&pool).await.unwrap();
    }
    let status = env.signup(form("a@example.com")).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(env.mail.sent_messages().len(), 10);
    env.token_for("b@example.com").await;

    sqlx::query("UPDATE pending_signups SET expires_at = NOW()")
        .execute(&pool)
        .await
        .unwrap();
    env.token_for("a@example.com").await;
}

#[sqlx::test(migrations = "./migrations")]
async fn a_failed_mail_can_be_retried_at_once(pool: PgPool) {
    let env = setup(&pool, |_| {}).await;
    // A refused message never arrives, but one that timed out may, so its link is kept.
    for (permanent, kept) in [(true, 0), (false, 1)] {
        env.mail.enqueue_send_error(EmailSendError {
            reason: "relay down".to_string(),
            permanent,
        });
        let status = env.signup(form("a@example.com")).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert_eq!(env.count("pending_signups").await, kept);
    }
    env.token_for("a@example.com").await;
}

#[sqlx::test(migrations = "./migrations")]
async fn the_link_holder_chooses_the_password(pool: PgPool) {
    let env = setup(&pool, |_| {}).await;
    // A password sent with the form, perhaps by a stranger, counts for nothing.
    let mut body = form("a@example.com");
    body["password"] = json!("StrangersPass123!");
    assert_eq!(env.signup(body).await, StatusCode::NO_CONTENT);
    let mail = env.mail.sent_messages().pop().unwrap().message.body;
    let token = mail
        .split("/signup/verify#")
        .nth(1)
        .and_then(|rest| rest.lines().next())
        .unwrap();

    let short = json!({ "token": token, "password": "short" });
    let (status, _) = env.post(COMPLETE, short, "kinet.example.com").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, session) = env.complete(token).await;
    assert_eq!(status, StatusCode::OK, "a rejected password keeps the link");

    for (password, expected) in [
        ("StrangersPass123!", StatusCode::UNAUTHORIZED),
        (PASSWORD, StatusCode::OK),
    ] {
        let login = json!({
            "tenant": session["tenant"]["slug"], "email": "a@example.com", "password": password
        });
        let (status, _) = env
            .post("/api/v1/auth/login", login, "kinet.example.com")
            .await;
        assert_eq!(status, expected);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn completing_ends_the_session_it_replaces(pool: PgPool) {
    let env = setup(&pool, |_| {}).await;
    let token = env.token_for("a@example.com").await;
    let target =
        common::create_local_user(&pool, "t@example.com", "T", PASSWORD, Role::Admin, true).await;
    common::create_tenant_user(
        &pool,
        DEFAULT_TENANT_ID,
        "root@example.com",
        "Root",
        PASSWORD,
        Role::SuperAdmin,
        true,
    )
    .await;
    let post = |uri: &'static str, body: Value, cookie: String| {
        let app = env.app.clone();
        async move {
            let headers = [(header::COOKIE, cookie.as_str())];
            let resp =
                common::send_request_with_headers(&app, Method::POST, uri, Some(body), headers)
                    .await;
            let (status, headers, _) = common::read_response_json(resp).await;
            let cookie = common::extract_cookie_value(&headers, "kinet_refresh");
            (
                status,
                format!("kinet_refresh={}", cookie.unwrap_or_default()),
            )
        }
    };
    let login = json!({ "email": "root@example.com", "password": PASSWORD });
    let (_, cookie) = post("/api/v1/auth/login", login, String::new()).await;
    let body = json!({ "user_id": target });
    let (status, cookie) = post("/api/v1/auth/impersonate", body, cookie).await;
    assert_eq!(status, StatusCode::OK);

    let live = "refresh_tokens WHERE revoked_at IS NULL";
    let open = "impersonation_events WHERE ended_at IS NULL";
    // A bad link leaves the session alone.
    let bad = json!({ "token": "unknown", "password": PASSWORD });
    let (status, _) = post(COMPLETE, bad, cookie.clone()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!((env.count(live).await, env.count(open).await), (1, 1));

    let good = json!({ "token": token, "password": PASSWORD });
    let (status, _) = post(COMPLETE, good, cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((env.count(live).await, env.count(open).await), (1, 0));
}

#[sqlx::test(migrations = "./migrations")]
async fn the_tenant_limit_holds_for_everyone(pool: PgPool) {
    // The default tenant counts, so this leaves room for one more.
    let env = setup(&pool, |c| c.max_tenants = Some(2)).await;
    let a = env.token_for("a@example.com").await;
    let b = env.token_for("b@example.com").await;
    let (one, two) = tokio::join!(env.complete(&a), env.complete(&b));
    let mut statuses = [one.0, two.0];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);
    assert_eq!(env.count("tenants").await, 2);

    assert!(!env.offered("kinet.example.com").await);
    let status = env.signup(form("c@example.com")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let root = common::create_tenant_user(
        &pool,
        DEFAULT_TENANT_ID,
        "root@example.com",
        "Root",
        PASSWORD,
        Role::SuperAdmin,
        true,
    )
    .await;
    let bearer = common::bearer_for(&env.state, root, Role::SuperAdmin);
    let tenant = json!({
        "slug": "beta", "display_name": "Beta", "admin_email": "x@example.com",
        "admin_display_name": "X", "admin_password": PASSWORD
    });
    let uri = "/api/v1/platform/tenants";
    let (status, _) =
        common::call(&env.app, Method::POST, uri, Some(tenant.clone()), &bearer).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // The refused link still works once the limit is raised.
    let raised = setup(&pool, |c| c.max_tenants = Some(4)).await;
    let refused = if one.0 == StatusCode::CONFLICT { a } else { b };
    assert_eq!(raised.complete(&refused).await.0, StatusCode::OK);
    let bearer = common::bearer_for(&raised.state, root, Role::SuperAdmin);
    let (status, _) = common::call(&raised.app, Method::POST, uri, Some(tenant), &bearer).await;
    assert_eq!(status, StatusCode::CREATED);
}
