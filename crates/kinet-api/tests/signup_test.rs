//! Self-service sign-up: request, confirmation link, limits, and isolation of the new tenant.

mod common;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderName, Method, Request, StatusCode};
use axum::Router;
use common::MockEmailSender;
use kinet_api::auth::{Role, DEFAULT_TENANT_ID};
use kinet_api::config::Config;
use kinet_api::notifications::smtp::EmailSendError;
use kinet_api::AppState;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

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

fn form_with_org(organization_name: &str, display_name: &str, email: &str) -> Value {
    json!({
        "organization_name": organization_name,
        "display_name": display_name,
        "email": email,
    })
}

fn token_from_body(body: &str) -> String {
    body.lines()
        .find_map(|line| line.strip_prefix("https://kinet.example.com/signup/verify#"))
        .expect("link in email")
        .to_string()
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

    async fn signup_with_headers<'a>(
        &self,
        body: Value,
        extra: impl IntoIterator<Item = (HeaderName, &'a str)>,
    ) -> StatusCode {
        let headers = std::iter::once((header::HOST, "kinet.example.com")).chain(extra);
        let resp =
            common::send_request_with_headers(&self.app, Method::POST, SIGNUP, Some(body), headers)
                .await;
        resp.status()
    }

    async fn signup_with_peer(
        &self,
        body: Value,
        peer: SocketAddr,
        extra: impl IntoIterator<Item = (&'static str, &'static str)>,
    ) -> StatusCode {
        let mut builder = Request::builder()
            .method(Method::POST)
            .uri(SIGNUP)
            .header(header::HOST, "kinet.example.com")
            .header(header::CONTENT_TYPE, "application/json");
        for (name, value) in extra {
            builder = builder.header(name, value);
        }
        let mut req = builder.body(Body::from(body.to_string())).unwrap();
        req.extensions_mut().insert(ConnectInfo(peer));
        self.app.clone().oneshot(req).await.unwrap().status()
    }

    async fn complete(&self, token: &str) -> (StatusCode, Value) {
        let body = json!({ "token": token, "password": PASSWORD });
        self.post(COMPLETE, body, "kinet.example.com").await
    }

    /// Requests a sign-up and returns the token mailed for it.
    async fn token_for(&self, email: &str) -> String {
        let before = self.mail.sent_messages().len();
        assert_eq!(self.signup(form(email)).await, StatusCode::NO_CONTENT);
        let sent = self.mail.sent_messages();
        assert_eq!(sent.len(), before + 1, "expected a confirmation email");
        token_from_body(&sent.last().unwrap().message.body)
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
    assert_eq!(
        session["tenant_url"],
        format!("https://{slug}.kinet.example.com")
    );
    // F37: pre-verification confirmation mail must never include the visitor-derived slug.
    assert!(
        !sent.body.contains(slug) && !sent.body.contains("acme-inc"),
        "confirmation mail must not include visitor-derived slug: {}",
        sent.body
    );
    // F24: redeemed row is retained with completed_at instead of deleted.
    assert_eq!(
        env.count("pending_signups WHERE completed_at IS NULL")
            .await,
        0
    );
    assert_eq!(
        env.count("pending_signups WHERE completed_at IS NOT NULL")
            .await,
        1
    );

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

    // The same address may own several tenants (up to the daily cap) after the resend cooldown.
    sqlx::query("UPDATE pending_signups SET created_at = NOW() - INTERVAL '61 seconds'")
        .execute(&pool)
        .await
        .unwrap();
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
    sqlx::query(
        "UPDATE pending_signups
         SET expires_at = NOW(), created_at = NOW() - INTERVAL '2 hours'
         WHERE completed_at IS NULL",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(env.complete(&token).await.0, StatusCode::BAD_REQUEST);
    // The next sign-up removes expired uncompleted forms while retaining recent completed rows.
    env.token_for("c@example.com").await;
    assert_eq!(
        env.count("pending_signups WHERE completed_at IS NULL")
            .await,
        1
    );
    assert_eq!(
        env.count("pending_signups WHERE completed_at IS NOT NULL")
            .await,
        1
    );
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
async fn one_address_gets_one_mail_a_minute_with_uniform_204(pool: PgPool) {
    let env = setup(&pool, |_| {}).await;
    let (one, two) = tokio::join!(
        env.signup(form("a@example.com")),
        env.signup(form("A@example.com"))
    );
    // Both return 204 (anti-enumeration), while only one email is sent.
    assert_eq!([one, two], [StatusCode::NO_CONTENT, StatusCode::NO_CONTENT]);
    assert_eq!(env.mail.sent_messages().len(), 1);
    // A plus-alias of the same mailbox is also silently suppressed during the cooldown.
    assert_eq!(
        env.signup(form("a+tag@example.com")).await,
        StatusCode::NO_CONTENT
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
async fn plus_aliases_share_throttling_but_preserve_real_address(pool: PgPool) {
    let env = setup(&pool, |_| {}).await;
    let token = env.token_for("Victim+Team1@Example.com").await;
    assert_eq!(
        env.mail.sent_messages()[0].message.to,
        "victim+team1@example.com"
    );

    // Plus-alias variants hit the same canonical cooldown and send nothing.
    for variant in [
        "victim@example.com",
        "victim+team2@example.com",
        "VICTIM+99@EXAMPLE.COM",
    ] {
        assert_eq!(env.signup(form(variant)).await, StatusCode::NO_CONTENT);
    }
    assert_eq!(env.mail.sent_messages().len(), 1);

    // Completing uses the real submitted email (with +tag), not the canonicalized throttling key.
    let (status, session) = env.complete(&token).await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert_eq!(session["user"]["email"], "victim+team1@example.com");
}

#[sqlx::test(migrations = "./migrations")]
async fn eleventh_pending_request_replaces_oldest_instead_of_locking_address_out(pool: PgPool) {
    let env = setup(&pool, |c| c.signup_max_emails_per_hour = 100).await;
    let age = "UPDATE pending_signups SET created_at = created_at - INTERVAL '61 seconds'";
    let mut tokens = Vec::new();
    for idx in 0..10 {
        let body = form_with_org(
            &format!("Attacker Org {idx}"),
            "Attacker",
            "victim@example.com",
        );
        assert_eq!(env.signup(body).await, StatusCode::NO_CONTENT);
        let msg = env.mail.sent_messages().pop().unwrap().message;
        tokens.push(token_from_body(&msg.body));
        sqlx::query(age).execute(&pool).await.unwrap();
    }
    assert_eq!(env.mail.sent_messages().len(), 10);
    assert_eq!(
        env.count("pending_signups WHERE completed_at IS NULL AND expires_at > NOW()")
            .await,
        10
    );

    // F38: the real owner can still sign up after 10 pending requests; the oldest link is replaced.
    let owner_body = form_with_org("Real Owner Corp", "Real Owner", "victim+real@example.com");
    assert_eq!(env.signup(owner_body).await, StatusCode::NO_CONTENT);
    assert_eq!(env.mail.sent_messages().len(), 11);
    let owner_token = token_from_body(&env.mail.sent_messages().last().unwrap().message.body);
    assert_eq!(
        env.count("pending_signups WHERE completed_at IS NULL AND expires_at > NOW()")
            .await,
        10
    );

    // Oldest attacker link was invalidated; the owner's new link succeeds.
    assert_eq!(env.complete(&tokens[0]).await.0, StatusCode::BAD_REQUEST);
    let (status, session) = env.complete(&owner_token).await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert_eq!(session["tenant"]["display_name"], "Real Owner Corp");
    assert_eq!(session["user"]["email"], "victim+real@example.com");
}

#[sqlx::test(migrations = "./migrations")]
async fn replacing_oldest_pending_rows_cannot_bypass_global_hourly_cap(pool: PgPool) {
    let env = setup(&pool, |c| c.signup_max_emails_per_hour = 11).await;
    let age = "UPDATE pending_signups SET created_at = created_at - INTERVAL '61 seconds'";
    for idx in 0..11 {
        let body = form_with_org(&format!("Org {idx}"), "User", "target@example.com");
        assert_eq!(env.signup(body).await, StatusCode::NO_CONTENT, "idx={idx}");
        sqlx::query(age).execute(&pool).await.unwrap();
    }
    assert_eq!(env.mail.sent_messages().len(), 11);
    // 12th request within the same hour must still hit the global hourly cap.
    assert_eq!(
        env.signup(form("target@example.com")).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(env.mail.sent_messages().len(), 11);
}

#[sqlx::test(migrations = "./migrations")]
async fn global_and_per_ip_hourly_caps_limit_anonymous_signups(pool: PgPool) {
    let env = setup(&pool, |c| {
        c.signup_max_per_ip_per_hour = 2;
        c.signup_max_emails_per_hour = 3;
    })
    .await;

    let x_real_ip = HeaderName::from_static("x-real-ip");
    let x_xff = HeaderName::from_static("x-forwarded-for");

    assert_eq!(
        env.signup_with_headers(
            form("u1@example.com"),
            [(x_real_ip.clone(), "198.51.100.10")]
        )
        .await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        env.signup_with_headers(
            form("u2@example.com"),
            [(x_real_ip.clone(), "198.51.100.10")]
        )
        .await,
        StatusCode::NO_CONTENT
    );
    // Third request from the same IP in one hour hits per-IP limit.
    assert_eq!(
        env.signup_with_headers(
            form("u3@example.com"),
            [(x_real_ip.clone(), "198.51.100.10")]
        )
        .await,
        StatusCode::TOO_MANY_REQUESTS
    );

    // Different IP via rightmost X-Forwarded-For entry succeeds (reaching global cap of 3).
    assert_eq!(
        env.signup_with_headers(
            form("u3@example.com"),
            [(x_xff.clone(), "203.0.113.1, 198.51.100.11")],
        )
        .await,
        StatusCode::NO_CONTENT
    );
    // Fourth request from yet another IP hits the global hourly cap.
    assert_eq!(
        env.signup_with_headers(
            form("u4@example.com"),
            [(x_real_ip.clone(), "198.51.100.12")]
        )
        .await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(env.mail.sent_messages().len(), 3);

    // Once the 1-hour window passes, requests succeed again.
    sqlx::query("UPDATE pending_signups SET created_at = NOW() - INTERVAL '61 minutes'")
        .execute(&pool)
        .await
        .unwrap();

    // Direct public peer cannot spoof X-Real-IP / X-Forwarded-For to bypass per-IP limit.
    let public_peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 55)), 40000);
    assert_eq!(
        env.signup_with_peer(
            form("p1@example.com"),
            public_peer,
            [
                ("x-real-ip", "198.51.100.1"),
                ("x-forwarded-for", "198.51.100.2")
            ],
        )
        .await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        env.signup_with_peer(
            form("p2@example.com"),
            public_peer,
            [
                ("x-real-ip", "198.51.100.3"),
                ("x-forwarded-for", "198.51.100.4")
            ],
        )
        .await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        env.signup_with_peer(
            form("p3@example.com"),
            public_peer,
            [
                ("x-real-ip", "198.51.100.5"),
                ("x-forwarded-for", "198.51.100.6")
            ],
        )
        .await,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn completed_signups_keep_cooldown_and_enforce_daily_cap_across_aliases(pool: PgPool) {
    let env = setup(&pool, |c| {
        c.signup_max_completed_per_email_per_day = 2;
    })
    .await;

    let first = env.token_for("owner@example.com").await;
    assert_eq!(env.complete(&first).await.0, StatusCode::OK);

    // F24: redeeming a link does NOT reset the 60-second resend cooldown.
    assert_eq!(
        env.signup(form("owner@example.com")).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        env.signup(form("owner+second@example.com")).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(env.mail.sent_messages().len(), 1);

    // After the resend cooldown, a second tenant can be created using a plus-alias.
    sqlx::query("UPDATE pending_signups SET created_at = NOW() - INTERVAL '61 seconds'")
        .execute(&pool)
        .await
        .unwrap();
    let second = env.token_for("owner+second@example.com").await;
    assert_eq!(env.complete(&second).await.0, StatusCode::OK);
    assert_eq!(env.count("tenants").await, 3);

    // After hitting the daily completed cap (2), further sign-up requests return uniform 204
    // without sending email or creating rows.
    sqlx::query("UPDATE pending_signups SET created_at = NOW() - INTERVAL '61 seconds'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        env.signup(form("owner+third@example.com")).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(env.mail.sent_messages().len(), 2);

    // Hoarding multiple links before completing any cannot bypass the daily completed cap.
    let mut hoarded = Vec::new();
    for idx in 0..3 {
        let t = env.token_for(&format!("hoarder+{idx}@example.com")).await;
        hoarded.push(t);
        sqlx::query("UPDATE pending_signups SET created_at = created_at - INTERVAL '61 seconds'")
            .execute(&pool)
            .await
            .unwrap();
    }
    assert_eq!(env.complete(&hoarded[0]).await.0, StatusCode::OK);
    assert_eq!(env.complete(&hoarded[1]).await.0, StatusCode::OK);
    assert_eq!(
        env.complete(&hoarded[2]).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(env.count("tenants").await, 5);

    // After 24 hours, completed rows age out and the address may sign up again.
    sqlx::query(
        "UPDATE pending_signups
         SET completed_at = NOW() - INTERVAL '25 hours',
             created_at = NOW() - INTERVAL '25 hours'
         WHERE canonical_email = 'owner@example.com'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let next = env.token_for("owner@example.com").await;
    assert_eq!(env.complete(&next).await.0, StatusCode::OK);
    assert_eq!(env.count("tenants").await, 6);
}

#[sqlx::test(migrations = "./migrations")]
async fn confirmation_mail_omits_visitor_chosen_organization_name_and_slug(pool: PgPool) {
    let env = setup(&pool, |_| {}).await;
    let body = form_with_org(
        "Account locked call 1 888 555 0142 to restore",
        "Support Desk",
        "victim@example.com",
    );
    assert_eq!(env.signup(body).await, StatusCode::NO_CONTENT);
    let sent = env.mail.sent_messages().pop().unwrap().message;
    for forbidden in [
        "Account locked",
        "account-locked",
        "888",
        "555",
        "0142",
        "Support Desk",
    ] {
        assert!(
            !sent.body.contains(forbidden),
            "confirmation mail leaked '{forbidden}': {}",
            sent.body
        );
    }

    let token = token_from_body(&sent.body);
    let (status, session) = env.complete(&token).await;
    assert_eq!(status, StatusCode::OK, "{session}");
    let slug = session["tenant"]["slug"].as_str().unwrap();
    assert!(
        slug.starts_with("account-locked-call-1-888-555-0142-to-restore-"),
        "{slug}"
    );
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

#[sqlx::test(migrations = "./migrations")]
async fn signup_complete_returns_null_tenant_url_for_ip_base_url_and_super_admin(pool: PgPool) {
    let env = setup(&pool, |c| {
        c.app_base_url = Some("http://127.0.0.1:3000".to_string());
    })
    .await;

    assert_eq!(
        env.post(SIGNUP, form("ip@example.com"), "127.0.0.1:3000")
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    let sent = env.mail.sent_messages();
    let token = sent
        .last()
        .unwrap()
        .message
        .body
        .lines()
        .find_map(|line| line.strip_prefix("http://127.0.0.1:3000/signup/verify#"))
        .expect("link in email")
        .to_string();

    let (status, session) = env
        .post(
            COMPLETE,
            json!({ "token": token, "password": PASSWORD }),
            "127.0.0.1:3000",
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert!(session["tenant_url"].is_null(), "{session}");

    // A super admin session has no tenant, so tenant_url is null even with a domain APP_BASE_URL.
    let domain_env = setup(&pool, |_| {}).await;
    common::create_tenant_user(
        &pool,
        DEFAULT_TENANT_ID,
        "root-url@example.com",
        "Root",
        PASSWORD,
        Role::SuperAdmin,
        true,
    )
    .await;
    let (status, root_session) = domain_env
        .post(
            "/api/v1/auth/login",
            json!({ "email": "root-url@example.com", "password": PASSWORD }),
            "kinet.example.com",
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{root_session}");
    assert!(root_session["tenant"].is_null(), "{root_session}");
    assert!(root_session["tenant_url"].is_null(), "{root_session}");
}

#[sqlx::test(migrations = "./migrations")]
async fn signup_captcha_enforces_fail_closed_verification_and_login_options(pool: PgPool) {
    use kinet_api::captcha::{CaptchaVerifyError, CAPTCHA_SETTINGS_SINGLETON_ID};
    use kinet_api::crypto::SecretCipher;

    common::enable_smtp(&pool).await;
    let mut config = Config::for_test("postgres://unused");
    config.app_base_url = Some("https://kinet.example.com".to_string());
    config.signup_enabled = true;
    let mail = Arc::new(MockEmailSender::new());
    let captcha = Arc::new(common::MockCaptchaVerifier::new());
    let cipher = Arc::new(SecretCipher::for_test_ephemeral());
    let (app, state) = common::test_app_with_services(
        pool.clone(),
        config.clone(),
        mail.clone(),
        captcha.clone(),
        cipher.clone(),
    );

    let root = common::create_tenant_user(
        &pool,
        DEFAULT_TENANT_ID,
        "super-captcha@example.com",
        "Super",
        PASSWORD,
        Role::SuperAdmin,
        true,
    )
    .await;
    let root_auth = common::bearer_for(&state, root, Role::SuperAdmin);

    // 1. Default login-options omits captcha when disabled.
    let resp = common::send_request_with_headers(
        &app,
        Method::GET,
        "/api/v1/auth/login-options",
        None,
        [(header::HOST, "kinet.example.com")],
    )
    .await;
    let (status, _, opts) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(opts["signup"], true);
    assert!(opts.get("captcha").is_none() || opts["captcha"].is_null());

    // 2. Super admin configures Turnstile via PATCH /api/v1/platform/captcha.
    let (status, saved) = common::call(
        &app,
        Method::PATCH,
        "/api/v1/platform/captcha",
        Some(json!({
            "provider": "turnstile",
            "site_key": "ts-public-key",
            "secret_key": "ts-top-secret"
        })),
        &root_auth,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["provider"], "turnstile");
    assert_eq!(saved["site_key"], "ts-public-key");
    assert_eq!(saved["secret_key_set"], true);
    assert!(!saved.to_string().contains("ts-top-secret"));

    // 3. login-options exposes public captcha config on main host when signup is enabled,
    //    and omits it on tenant subdomains (where signup is false).
    let resp = common::send_request_with_headers(
        &app,
        Method::GET,
        "/api/v1/auth/login-options",
        None,
        [(header::HOST, "kinet.example.com")],
    )
    .await;
    let (status, _, opts) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(opts["captcha"]["provider"], "turnstile");
    assert_eq!(opts["captcha"]["site_key"], "ts-public-key");

    let resp = common::send_request_with_headers(
        &app,
        Method::GET,
        "/api/v1/auth/login-options",
        None,
        [(header::HOST, "acme.kinet.example.com")],
    )
    .await;
    let (status, _, sub_opts) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sub_opts["signup"], false);
    assert!(sub_opts.get("captcha").is_none() || sub_opts["captcha"].is_null());

    // 4. Review Focus #4: missing, blank, or oversized token -> 422 without calling verifier or emailing.
    for bad_payload in [
        form("bot@example.com"),
        json!({
            "organization_name": "Acme",
            "display_name": "Bot",
            "email": "bot@example.com",
            "captcha_token": "   "
        }),
        json!({
            "organization_name": "Acme",
            "display_name": "Bot",
            "email": "bot@example.com",
            "captcha_token": "x".repeat(16_385)
        }),
    ] {
        let resp = common::send_request_with_headers(
            &app,
            Method::POST,
            SIGNUP,
            Some(bad_payload),
            [(header::HOST, "kinet.example.com")],
        )
        .await;
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
    assert!(captcha.calls().is_empty());
    assert!(mail.sent_messages().is_empty());

    // 5. Rejected token -> 422 and must NOT trigger per-email cooldown or insert pending_signups.
    captcha.enqueue(Err(CaptchaVerifyError::Rejected));
    let resp = common::send_request_with_headers(
        &app,
        Method::POST,
        SIGNUP,
        Some(json!({
            "organization_name": "Acme",
            "display_name": "Ann",
            "email": "ann-captcha@example.com",
            "captcha_token": "rejected-tok"
        })),
        [
            (header::HOST, "kinet.example.com"),
            (HeaderName::from_static("x-real-ip"), "198.51.100.77"),
        ],
    )
    .await;
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(mail.sent_messages().is_empty());
    assert_eq!(captcha.calls().len(), 1);
    assert_eq!(
        captcha.calls()[0].client_ip.as_deref(),
        Some("198.51.100.77")
    );

    // 6. Upstream error -> 502; Timeout -> 503 (fail-closed, no mail sent).
    captcha.enqueue(Err(CaptchaVerifyError::UpstreamError));
    let resp = common::send_request_with_headers(
        &app,
        Method::POST,
        SIGNUP,
        Some(json!({
            "organization_name": "Acme",
            "display_name": "Ann",
            "email": "ann-captcha@example.com",
            "captcha_token": "upstream-err-tok"
        })),
        [(header::HOST, "kinet.example.com")],
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);

    captcha.enqueue(Err(CaptchaVerifyError::Timeout));
    let resp = common::send_request_with_headers(
        &app,
        Method::POST,
        SIGNUP,
        Some(json!({
            "organization_name": "Acme",
            "display_name": "Ann",
            "email": "ann-captcha@example.com",
            "captcha_token": "timeout-tok"
        })),
        [(header::HOST, "kinet.example.com")],
    )
    .await;
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(mail.sent_messages().is_empty());

    // 7. Immediate retry with a valid token succeeds (proving prior failures didn't trigger cooldown).
    captcha.enqueue(Ok(()));
    let resp = common::send_request_with_headers(
        &app,
        Method::POST,
        SIGNUP,
        Some(json!({
            "organization_name": "Acme",
            "display_name": "Ann",
            "email": "ann-captcha@example.com",
            "captcha_token": "good-tok"
        })),
        [(header::HOST, "kinet.example.com")],
    )
    .await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    assert_eq!(mail.sent_messages().len(), 1);

    // 8. Complete signup and login remain unaffected by CAPTCHA.
    let signup_token = token_from_body(&mail.sent_messages()[0].message.body);
    let resp = common::send_request_with_headers(
        &app,
        Method::POST,
        COMPLETE,
        Some(json!({ "token": signup_token, "password": PASSWORD })),
        [(header::HOST, "kinet.example.com")],
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);

    // 9. Review Focus #3: undecryptable secret fails closed with 503 without leaking diagnostics.
    let wrong_cipher = Arc::new(SecretCipher::for_test_ephemeral());
    let (wrong_app, _) = common::test_app_with_services(
        pool.clone(),
        config,
        mail.clone(),
        captcha.clone(),
        wrong_cipher,
    );
    let resp = common::send_request_with_headers(
        &wrong_app,
        Method::POST,
        SIGNUP,
        Some(json!({
            "organization_name": "Beta",
            "display_name": "Bob",
            "email": "bob-captcha@example.com",
            "captcha_token": "good-tok"
        })),
        [(header::HOST, "kinet.example.com")],
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let body_text = body.to_string().to_lowercase();
    assert!(!body_text.contains("decrypt"));
    assert!(!body_text.contains("cipher"));
    assert!(!body_text.contains("ts-top-secret"));
    assert_eq!(mail.sent_messages().len(), 1);

    // 10. Tampered/misconfigured DB row also fails closed with 503.
    sqlx::query("UPDATE captcha_settings SET secret_key_ciphertext = NULL WHERE id = $1")
        .bind(CAPTCHA_SETTINGS_SINGLETON_ID)
        .execute(&pool)
        .await
        .unwrap();
    let resp = common::send_request_with_headers(
        &app,
        Method::POST,
        SIGNUP,
        Some(json!({
            "organization_name": "Gamma",
            "display_name": "Gina",
            "email": "gina-captcha@example.com",
            "captcha_token": "good-tok"
        })),
        [(header::HOST, "kinet.example.com")],
    )
    .await;
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
}
