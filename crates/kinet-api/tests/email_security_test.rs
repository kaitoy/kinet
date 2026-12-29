//! End-to-end security tests for email verification (F6), daily/pending email quotas (F6/F29),
//! replaced-mailbox outbox protection (F36), and SMTP credential re-entry guards (F40).

mod common;

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use kinet_api::auth::{Role, DEFAULT_TENANT_ID};
use kinet_api::config::Config;
use kinet_api::notifications::worker::EmailQueueWorker;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

fn extract_verify_token(body: &str) -> String {
    body.lines()
        .find_map(|line| line.strip_prefix("https://kinet.example.com/verify-email?token="))
        .expect("verification link in email body")
        .to_string()
}

#[sqlx::test(migrations = "./migrations")]
async fn f6_admin_created_user_must_verify_email_before_receiving_notification_mail(pool: PgPool) {
    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.app_base_url = Some("https://kinet.example.com".to_string());
    let mail = Arc::new(common::MockEmailSender::new());
    let (app, state) = common::test_app_with_email_sender(pool.clone(), config, mail.clone());
    common::enable_smtp(&pool).await;

    let admin_id = common::create_local_user(
        &pool,
        "admin@example.com",
        "Tenant Admin",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    // 1. Admin creates a new operator with attacker-controlled display name.
    let (status, created) = common::call(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(json!({
            "display_name": "PHISHING PAYLOAD CLICK HERE",
            "email": "victim@example.com",
            "role": "operator",
            "password": "VictimPassword123!"
        })),
        &admin_auth,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["email_verified"], false);
    assert!(created["email_verified_at"].is_null());
    let victim_id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    let victim_auth = common::bearer_for(&state, victim_id, Role::Operator);

    // Verification email is sent with fixed prose only (no display_name or attacker text).
    let sent = mail.sent_messages();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].message.to, "victim@example.com");
    assert!(!sent[0].message.body.contains("PHISHING PAYLOAD"));
    assert!(!sent[0].message.subject.contains("PHISHING PAYLOAD"));
    let verify_token = extract_verify_token(&sent[0].message.body);
    mail.clear();

    // GET /api/v1/auth/me reports email_verified = false.
    let (me_status, me_body) =
        common::call(&app, Method::GET, "/api/v1/auth/me", None, &victim_auth).await;
    assert_eq!(me_status, StatusCode::OK, "{me_body}");
    assert_eq!(me_body["email_verified"], false);
    assert!(me_body["email_verified_at"].is_null());

    // 2. Assigning a ticket to the unverified user writes an in-app notification,
    //    but suppresses outbound notification_outbox email rows.
    let ticket_1 = Uuid::now_v7();
    let (st, body) = common::upload(
        &app,
        &admin_auth,
        json!({
            "op": "PUT",
            "table": "tickets",
            "id": ticket_1,
            "data": {
                "ticket_type": "incident",
                "title": "Unverified phishing title",
                "description": "Click http://evil.example",
                "requester_email": "ext@example.com",
                "assignee_id": victim_id
            }
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let in_app_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM notifications WHERE user_id = $1")
            .bind(victim_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(in_app_count, 1, "in-app notification must still be created");

    let outbox_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM notification_outbox WHERE recipient_user_id = $1")
            .bind(victim_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        outbox_count, 0,
        "unverified user must not get outbound email"
    );

    // 3. Resend within 60s cooldown is throttled (429).
    let (resend_st, _) = common::call(
        &app,
        Method::POST,
        "/api/v1/auth/me/resend-verification",
        None,
        &victim_auth,
    )
    .await;
    assert_eq!(resend_st, StatusCode::TOO_MANY_REQUESTS);

    // 4. Verify via POST /api/v1/auth/verify-email.
    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/verify-email",
        Some(json!({ "token": verify_token })),
        None,
        None,
    )
    .await;
    let (v_st, _, v_body) = common::read_response_json(resp).await;
    assert_eq!(v_st, StatusCode::OK, "{v_body}");
    assert_eq!(v_body["email_verified"], true);
    assert!(v_body["email_verified_at"].is_string());

    // Reusing the same token fails with 400.
    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/verify-email",
        Some(json!({ "token": verify_token })),
        None,
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // Resend after verification returns 409 Conflict.
    let (resend_after_st, _) = common::call(
        &app,
        Method::POST,
        "/api/v1/auth/me/resend-verification",
        None,
        &victim_auth,
    )
    .await;
    assert_eq!(resend_after_st, StatusCode::CONFLICT);

    // 5. After verification, assigning a ticket DOES enqueue and deliver outbound email.
    let ticket_2 = Uuid::now_v7();
    let (st, body) = common::upload(
        &app,
        &admin_auth,
        json!({
            "op": "PUT",
            "table": "tickets",
            "id": ticket_2,
            "data": {
                "ticket_type": "incident",
                "title": "Verified ticket alert",
                "requester_email": "ext@example.com",
                "assignee_id": victim_id
            }
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let outbox_after_verify: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM notification_outbox WHERE recipient_user_id = $1 AND status = 'pending'",
    )
    .bind(victim_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(outbox_after_verify, 1);

    let worker = EmailQueueWorker::new(
        pool.clone(),
        state.config.email_worker.clone(),
        Arc::clone(&state.cipher),
        Arc::clone(&state.email_sender),
    )
    .with_pacing_disabled();
    assert_eq!(worker.run_once().await.unwrap(), 1);
    assert_eq!(mail.sent_messages().len(), 1);
    assert_eq!(mail.sent_messages()[0].message.to, "victim@example.com");
    mail.clear();

    // 6. Changing the user's email resets email_verified_at = NULL and blocks outbound email until re-verified.
    let (patch_st, patched) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{victim_id}"),
        Some(json!({ "email": "new-victim@example.com" })),
        &admin_auth,
    )
    .await;
    assert_eq!(patch_st, StatusCode::OK, "{patched}");
    assert_eq!(patched["email_verified"], false);
    assert!(patched["email_verified_at"].is_null());

    // A fresh verification email is sent to the new address.
    let sent_reverify = mail.sent_messages();
    assert_eq!(sent_reverify.len(), 1);
    assert_eq!(sent_reverify[0].message.to, "new-victim@example.com");
    let new_token = extract_verify_token(&sent_reverify[0].message.body);
    mail.clear();

    let ticket_3 = Uuid::now_v7();
    let (st, body) = common::upload(
        &app,
        &admin_auth,
        json!({
            "op": "PUT",
            "table": "tickets",
            "id": ticket_3,
            "data": {
                "ticket_type": "incident",
                "title": "After email change before re-verify",
                "requester_email": "ext@example.com",
                "assignee_id": victim_id
            }
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let pending_unverified: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM notification_outbox WHERE recipient_user_id = $1 AND status = 'pending'",
    )
    .bind(victim_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pending_unverified, 0);

    // Re-verifying with the new token re-enables outbound notifications.
    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/verify-email",
        Some(json!({ "token": new_token })),
        None,
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);

    let ticket_4 = Uuid::now_v7();
    let (st, body) = common::upload(
        &app,
        &admin_auth,
        json!({
            "op": "PUT",
            "table": "tickets",
            "id": ticket_4,
            "data": {
                "ticket_type": "incident",
                "title": "After re-verification",
                "requester_email": "ext@example.com",
                "assignee_id": victim_id
            }
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    assert_eq!(worker.run_once().await.unwrap(), 1);
    assert_eq!(mail.sent_messages().len(), 1);
    assert_eq!(mail.sent_messages()[0].message.to, "new-victim@example.com");
}

#[sqlx::test(migrations = "./migrations")]
async fn f6_daily_and_pending_email_quotas_skip_excess_outbox_while_keeping_in_app(pool: PgPool) {
    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.email_worker.max_per_recipient_per_day = 2;
    config.email_worker.max_per_tenant_per_day = 3;
    config.email_worker.max_pending_per_tenant = 3;
    let (app, state) = common::test_app_with_config(pool.clone(), config);
    common::enable_smtp(&pool).await;

    let actor_id = common::create_local_user(
        &pool,
        "actor-q@example.com",
        "Actor Q",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let op1_id = common::create_local_user(
        &pool,
        "op1-q@example.com",
        "Op One",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let op2_id = common::create_local_user(
        &pool,
        "op2-q@example.com",
        "Op Two",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let actor_auth = common::bearer_for(&state, actor_id, Role::Operator);

    // Assign 3 tickets to op1: per-recipient daily quota is 2, so only 2 outbox rows are enqueued,
    // while all 3 in-app notifications are still written.
    for i in 0..3 {
        let (st, body) = common::upload(
            &app,
            &actor_auth,
            json!({
                "op": "PUT",
                "table": "tickets",
                "id": Uuid::now_v7(),
                "data": {
                    "ticket_type": "incident",
                    "title": format!("Op1 ticket {i}"),
                    "requester_email": "ext@example.com",
                    "assignee_id": op1_id
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");
    }

    let op1_in_app: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM notifications WHERE user_id = $1")
            .bind(op1_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let op1_outbox: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM notification_outbox WHERE recipient_user_id = $1")
            .bind(op1_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(op1_in_app, 3);
    assert_eq!(op1_outbox, 2);

    // Now assign 2 tickets to op2: tenant daily/pending cap is 3 total (2 already used),
    // so only 1 outbox row is enqueued for op2 while both in-app notifications are written.
    for i in 0..2 {
        let (st, body) = common::upload(
            &app,
            &actor_auth,
            json!({
                "op": "PUT",
                "table": "tickets",
                "id": Uuid::now_v7(),
                "data": {
                    "ticket_type": "incident",
                    "title": format!("Op2 ticket {i}"),
                    "requester_email": "ext@example.com",
                    "assignee_id": op2_id
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");
    }

    let op2_in_app: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM notifications WHERE user_id = $1")
            .bind(op2_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let op2_outbox: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM notification_outbox WHERE recipient_user_id = $1")
            .bind(op2_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(op2_in_app, 2);
    assert_eq!(op2_outbox, 1);

    let tenant_total_outbox: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM notification_outbox WHERE tenant_id = $1")
            .bind(DEFAULT_TENANT_ID)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(tenant_total_outbox, 3);
}

#[sqlx::test(migrations = "./migrations")]
async fn f36_changing_user_email_purges_pending_outbox_and_blocks_retry_to_old_address(
    pool: PgPool,
) {
    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.app_base_url = Some("https://kinet.example.com".to_string());
    let mail = Arc::new(common::MockEmailSender::new());
    let (app, state) = common::test_app_with_email_sender(pool.clone(), config, mail.clone());
    common::enable_smtp(&pool).await;

    let admin_id = common::create_local_user(
        &pool,
        "admin-f36@example.com",
        "Admin F36",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let op_id = common::create_local_user(
        &pool,
        "old-op@example.com",
        "Operator F36",
        "OpPass123!",
        Role::Operator,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    // Enqueue two notification outbox rows addressed to old-op@example.com.
    for title in ["Pending secret note", "Failed secret note"] {
        let (st, body) = common::upload(
            &app,
            &admin_auth,
            json!({
                "op": "PUT",
                "table": "tickets",
                "id": Uuid::now_v7(),
                "data": {
                    "ticket_type": "incident",
                    "title": title,
                    "requester_email": "ext@example.com",
                    "assignee_id": op_id
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");
    }

    let rows: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM notification_outbox WHERE recipient_user_id = $1 ORDER BY created_at ASC",
    )
    .bind(op_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 2);
    let pending_id = rows[0];
    let failed_id = rows[1];

    // Mark the second row as failed (dead letter).
    sqlx::query("UPDATE notification_outbox SET status = 'failed', attempts = 9 WHERE id = $1")
        .bind(failed_id)
        .execute(&pool)
        .await
        .unwrap();

    // Admin replaces operator's email address.
    let (patch_st, patch_body) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{op_id}"),
        Some(json!({ "email": "new-op@example.com" })),
        &admin_auth,
    )
    .await;
    assert_eq!(patch_st, StatusCode::OK, "{patch_body}");

    // The pending outbox row addressed to the old email was purged in the same transaction.
    let pending_exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM notification_outbox WHERE id = $1)")
            .bind(pending_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        !pending_exists,
        "pending outbox row must be purged on email change"
    );

    // Even after the user verifies their NEW email address, retrying the failed row addressed to
    // old-op@example.com must be rejected with 409 Conflict!
    let verify_token = extract_verify_token(&mail.sent_messages()[0].message.body);
    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/verify-email",
        Some(json!({ "token": verify_token })),
        None,
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    mail.clear();

    let (retry_st, retry_err) = common::call(
        &app,
        Method::POST,
        &format!("/api/v1/admin/notifications/outbox/{failed_id}/retry"),
        None,
        &admin_auth,
    )
    .await;
    assert_eq!(retry_st, StatusCode::CONFLICT, "{retry_err}");

    // Even if a stale row addressed to old-op@example.com were somehow pending, the worker refuses to send it.
    sqlx::query(
        "UPDATE notification_outbox SET status = 'pending', next_attempt_at = NOW() WHERE id = $1",
    )
    .bind(failed_id)
    .execute(&pool)
    .await
    .unwrap();

    let worker = EmailQueueWorker::new(
        pool.clone(),
        state.config.email_worker.clone(),
        Arc::clone(&state.cipher),
        Arc::clone(&state.email_sender),
    )
    .with_pacing_disabled();
    assert_eq!(worker.run_once().await.unwrap(), 0);
    assert!(mail.sent_messages().is_empty());

    let (status, last_error): (String, Option<String>) =
        sqlx::query_as("SELECT status, last_error FROM notification_outbox WHERE id = $1")
            .bind(failed_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "failed");
    assert_eq!(last_error.as_deref(), Some("recipient no longer eligible"));
}

#[sqlx::test(migrations = "./migrations")]
async fn f40_smtp_update_rejects_target_or_security_downgrade_without_password_reentry(
    pool: PgPool,
) {
    let (app, state) = common::test_app(pool.clone());
    let super_admin = common::create_local_user(
        &pool,
        "root-f40@example.com",
        "Root F40",
        "RootPass123!",
        Role::SuperAdmin,
        true,
    )
    .await;
    let auth = common::bearer_for(&state, super_admin, Role::SuperAdmin);

    // Save initial SMTP config with SSL and password.
    let (st, body) = common::call(
        &app,
        Method::PATCH,
        "/api/v1/admin/notifications/smtp",
        Some(json!({
            "enabled": true,
            "host": "smtp.trusted.example",
            "port": 465,
            "security": "ssl",
            "username": "mailer",
            "password": "top-secret-relay-password",
            "from_email": "noreply@trusted.example"
        })),
        &auth,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    // Each of these attempts to keep the stored password while changing host/port/username or weakening security -> 400.
    let blocked_payloads: [Value; 5] = [
        json!({ "host": "evil.attacker.example" }),
        json!({ "port": 2525 }),
        json!({ "username": "attacker-user" }),
        json!({ "security": "starttls" }),
        json!({ "security": "none" }),
    ];
    for payload in blocked_payloads {
        let (st, err) = common::call(
            &app,
            Method::PATCH,
            "/api/v1/admin/notifications/smtp",
            Some(payload.clone()),
            &auth,
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "expected 400 for {payload}, got {st}: {err}"
        );
    }

    // Stored settings remain completely unchanged.
    let (st, current) = common::call(
        &app,
        Method::GET,
        "/api/v1/admin/notifications/smtp",
        None,
        &auth,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(current["host"], "smtp.trusted.example");
    assert_eq!(current["port"], 465);
    assert_eq!(current["security"], "ssl");
    assert_eq!(current["username"], "mailer");
    assert_eq!(current["password_set"], true);

    // Changing host/port/security WITH a fresh password succeeds.
    let (st, updated) = common::call(
        &app,
        Method::PATCH,
        "/api/v1/admin/notifications/smtp",
        Some(json!({
            "host": "smtp.new.example",
            "port": 587,
            "security": "starttls",
            "password": "new-relay-password"
        })),
        &auth,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(updated["host"], "smtp.new.example");
    assert_eq!(updated["port"], 587);
    assert_eq!(updated["security"], "starttls");
    assert_eq!(updated["password_set"], true);
}

#[sqlx::test(migrations = "./migrations")]
async fn unverified_user_sees_status_in_auth_session_and_can_resend_once_smtp_is_enabled(
    pool: PgPool,
) {
    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.app_base_url = Some("https://kinet.example.com".to_string());
    let mail = Arc::new(common::MockEmailSender::new());
    let (app, state) = common::test_app_with_email_sender(pool.clone(), config, mail.clone());

    let admin_id = common::create_local_user(
        &pool,
        "admin-resend@example.com",
        "Admin Resend",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    // 1. Admin creates a user before SMTP is enabled: no verification link can be sent yet.
    let (create_st, created) = common::call(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(json!({
            "display_name": "Pending User",
            "email": "pending@example.com",
            "role": "requester",
            "password": "PendingPassword123!"
        })),
        &admin_auth,
    )
    .await;
    assert_eq!(create_st, StatusCode::CREATED, "{created}");
    assert_eq!(created["email_verified"], false);
    assert!(created["email_verified_at"].is_null());
    assert!(mail.sent_messages().is_empty());

    // 2. Login and refresh both report email_verified = false on AuthUserSummary.
    let login_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default",
            "email": "pending@example.com",
            "password": "PendingPassword123!"
        })),
        None,
        None,
    )
    .await;
    let (login_st, login_headers, login_body) = common::read_response_json(login_resp).await;
    assert_eq!(login_st, StatusCode::OK, "{login_body}");
    assert_eq!(login_body["user"]["email_verified"], false);
    assert!(login_body["user"]["email_verified_at"].is_null());

    let access_token = login_body["access_token"].as_str().unwrap().to_string();
    let bearer = format!("Bearer {access_token}");
    let cookie_1 = common::extract_cookie_value(&login_headers, "kinet_refresh").unwrap();

    let refresh_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={cookie_1}")),
    )
    .await;
    let (refresh_st, refresh_headers, refresh_body) =
        common::read_response_json(refresh_resp).await;
    assert_eq!(refresh_st, StatusCode::OK, "{refresh_body}");
    assert_eq!(refresh_body["user"]["email_verified"], false);
    assert!(refresh_body["user"]["email_verified_at"].is_null());
    let cookie_2 = common::extract_cookie_value(&refresh_headers, "kinet_refresh").unwrap();

    // 3. Resending before SMTP is enabled fails cleanly with 400.
    let (before_smtp_st, _) = common::call(
        &app,
        Method::POST,
        "/api/v1/auth/me/resend-verification",
        None,
        &bearer,
    )
    .await;
    assert_eq!(before_smtp_st, StatusCode::BAD_REQUEST);

    // 4. Enable SMTP later; user can now request a verification link from Profile.
    common::enable_smtp(&pool).await;
    let (resend_st, _) = common::call(
        &app,
        Method::POST,
        "/api/v1/auth/me/resend-verification",
        None,
        &bearer,
    )
    .await;
    assert_eq!(resend_st, StatusCode::NO_CONTENT);

    let sent = mail.sent_messages();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].message.to, "pending@example.com");
    let token = extract_verify_token(&sent[0].message.body);

    // 5. Confirming the link updates both GET /auth/me and subsequent POST /auth/refresh.
    let verify_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/verify-email",
        Some(json!({ "token": token })),
        None,
        None,
    )
    .await;
    assert_eq!(verify_resp.status(), StatusCode::OK);

    let (me_st, me_body) = common::call(&app, Method::GET, "/api/v1/auth/me", None, &bearer).await;
    assert_eq!(me_st, StatusCode::OK, "{me_body}");
    assert_eq!(me_body["email_verified"], true);
    assert!(me_body["email_verified_at"].is_string());

    let refresh_after = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={cookie_2}")),
    )
    .await;
    let (refresh_after_st, _, refresh_after_body) = common::read_response_json(refresh_after).await;
    assert_eq!(refresh_after_st, StatusCode::OK, "{refresh_after_body}");
    assert_eq!(refresh_after_body["user"]["email_verified"], true);
    assert!(refresh_after_body["user"]["email_verified_at"].is_string());

    // 6. Calling resend again once verified returns 409 Conflict.
    let (already_verified_st, _) = common::call(
        &app,
        Method::POST,
        "/api/v1/auth/me/resend-verification",
        None,
        &bearer,
    )
    .await;
    assert_eq!(already_verified_st, StatusCode::CONFLICT);
}
