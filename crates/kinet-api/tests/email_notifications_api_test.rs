mod common;

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use chrono::{DateTime, Duration, Utc};
use kinet_api::auth::Role;
use kinet_api::config::Config;
use kinet_api::crypto::SecretCipher;
use kinet_api::notifications::smtp::EmailSendError;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

async fn insert_test_ticket(
    pool: &PgPool,
    ticket_key: &str,
    ticket_type: &str,
    requester_id: Option<Uuid>,
    title: &str,
) -> Uuid {
    let ticket_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tickets (
             id, ticket_key, ticket_type, title, description, status, priority,
             requester_id, requester_email, requester_name, details, version, is_archived, tenant_id
         )
         VALUES ($1, $2, $3, $4, '', 'new', 'medium', $5, 'req@example.com', 'Req', '{}'::jsonb, 1, FALSE, '01950000-0000-7000-8000-000000000001')",
    )
    .bind(ticket_id)
    .bind(ticket_key)
    .bind(ticket_type)
    .bind(title)
    .bind(requester_id)
    .execute(pool)
    .await
    .expect("insert test ticket");
    ticket_id
}

#[allow(clippy::too_many_arguments)]
async fn insert_outbox_row(
    pool: &PgPool,
    id: Uuid,
    channel: &str,
    ticket_id: Option<Uuid>,
    recipient_user_id: Option<Uuid>,
    notification_type: &str,
    recipient: &str,
    subject: &str,
    payload: Value,
    status: &str,
    attempts: i32,
    max_attempts: i32,
    last_error: Option<&str>,
    lease_expires_at: Option<DateTime<Utc>>,
    sent_at: Option<DateTime<Utc>>,
    next_attempt_at: DateTime<Utc>,
    created_at: DateTime<Utc>,
) {
    sqlx::query(
        "INSERT INTO notification_outbox (
             id, channel, notification_id, ticket_id, recipient_user_id,
             notification_type, recipient, subject, payload, status,
             attempts, max_attempts, next_attempt_at, lease_expires_at,
             last_error, sent_at, created_at, updated_at, tenant_id
         )
         VALUES ($1, $2, NULL, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $16,
                 '01950000-0000-7000-8000-000000000001')",
    )
    .bind(id)
    .bind(channel)
    .bind(ticket_id)
    .bind(recipient_user_id)
    .bind(notification_type)
    .bind(recipient)
    .bind(subject)
    .bind(payload)
    .bind(status)
    .bind(attempts)
    .bind(max_attempts)
    .bind(next_attempt_at)
    .bind(lease_expires_at)
    .bind(last_error)
    .bind(sent_at)
    .bind(created_at)
    .execute(pool)
    .await
    .expect("insert test outbox row");
}

#[sqlx::test(migrations = "./migrations")]
async fn unauthenticated_and_non_admin_requests_are_rejected(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let op_id = common::create_local_user(
        &pool,
        "op@example.com",
        "Operator User",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req@example.com",
        "Requester User",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;

    let op_auth = common::bearer_for(&state, op_id, Role::Operator);
    let req_auth = common::bearer_for(&state, req_id, Role::Requester);
    let random_id = Uuid::now_v7();

    let all_routes = [
        (
            Method::GET,
            "/api/v1/notifications/preferences".to_string(),
            None,
        ),
        (
            Method::PATCH,
            "/api/v1/notifications/preferences".to_string(),
            Some(
                json!({ "items": [{ "notification_type": "ticket_created", "email_enabled": false }] }),
            ),
        ),
        (
            Method::GET,
            "/api/v1/admin/notifications/smtp".to_string(),
            None,
        ),
        (
            Method::PATCH,
            "/api/v1/admin/notifications/smtp".to_string(),
            Some(json!({ "enabled": false })),
        ),
        (
            Method::POST,
            "/api/v1/admin/notifications/smtp/test".to_string(),
            None,
        ),
        (
            Method::GET,
            "/api/v1/admin/notifications/outbox".to_string(),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/admin/notifications/outbox/{random_id}"),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/admin/notifications/outbox/{random_id}/retry"),
            None,
        ),
        (
            Method::DELETE,
            format!("/api/v1/admin/notifications/outbox/{random_id}"),
            None,
        ),
    ];

    for (method, uri, body) in &all_routes {
        let resp = common::send_request(&app, method.clone(), uri, body.clone(), None, None).await;
        let (status, _, _) = common::read_response_json(resp).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "unauth {method} {uri}");
    }

    for (method, uri, body) in &all_routes[2..] {
        for (label, auth) in [("operator", &op_auth), ("requester", &req_auth)] {
            let resp = common::send_request(
                &app,
                method.clone(),
                uri,
                body.clone(),
                Some(auth.as_str()),
                None,
            )
            .await;
            let (status, _, _) = common::read_response_json(resp).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{label} {method} {uri}");
        }
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn admin_smtp_settings_lifecycle_password_semantics_and_validation(pool: PgPool) {
    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.app_base_url = Some("https://kinet.example.com".to_string());
    let (app, state) = common::test_app_with_config(pool.clone(), config);

    let admin_id = common::create_local_user(
        &pool,
        "admin@example.com",
        "Admin User",
        "Password123!",
        Role::SuperAdmin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::SuperAdmin);

    // Default state: disabled, port 587, starttls, no password, app_base_url_configured=true.
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/admin/notifications/smtp",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "get default smtp: {body}");
    assert_eq!(body["enabled"], false);
    assert!(body["host"].is_null());
    assert_eq!(body["port"], 587);
    assert_eq!(body["security"], "starttls");
    assert!(body["username"].is_null());
    assert_eq!(body["password_set"], false);
    assert!(body.get("password").is_none());
    assert!(body.get("password_ciphertext").is_none());
    assert!(body["from_email"].is_null());
    assert!(body["from_name"].is_null());
    assert_eq!(body["app_base_url_configured"], true);
    assert!(body["updated_at"].is_string());

    // Merged validation rejects enabling without host / from_email.
    let resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/admin/notifications/smtp",
        Some(json!({ "enabled": true })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, err) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "enable incomplete: {err}");

    // Enabling with username but no password fails.
    let resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/admin/notifications/smtp",
        Some(json!({
            "enabled": true,
            "host": "smtp.example.com",
            "from_email": "noreply@example.com",
            "username": "mailer"
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, err) = common::read_response_json(resp).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "enable username without password: {err}"
    );

    // Invalid port / email / CRLF fail validation.
    for bad_payload in [
        json!({ "port": 0 }),
        json!({ "port": 65536 }),
        json!({ "from_email": "not-an-email" }),
        json!({ "host": "smtp.example.com\r\nX-Bad: 1" }),
        json!({ "from_name": "kinet\nITSM" }),
    ] {
        let resp = common::send_request(
            &app,
            Method::PATCH,
            "/api/v1/admin/notifications/smtp",
            Some(bad_payload.clone()),
            Some(&admin_auth),
            None,
        )
        .await;
        let (status, _, _) = common::read_response_json(resp).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "expected 400 for {bad_payload}"
        );
    }

    // Save full enabled config with password; plaintext is never echoed back.
    let resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/admin/notifications/smtp",
        Some(json!({
            "enabled": true,
            "host": "smtp.example.com",
            "port": 465,
            "security": "ssl",
            "username": "mailer",
            "password": "super-secret-smtp-password",
            "from_email": "noreply@example.com",
            "from_name": "kinet ITSM"
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "save smtp: {body}");
    assert_eq!(body["enabled"], true);
    assert_eq!(body["host"], "smtp.example.com");
    assert_eq!(body["port"], 465);
    assert_eq!(body["security"], "ssl");
    assert_eq!(body["username"], "mailer");
    assert_eq!(body["password_set"], true);
    assert_eq!(body["from_email"], "noreply@example.com");
    assert_eq!(body["from_name"], "kinet ITSM");
    let serialized = body.to_string();
    assert!(!serialized.contains("super-secret-smtp-password"));
    assert!(!serialized.contains("password_ciphertext"));

    let stored_ct_1: Option<String> = sqlx::query_scalar(
        "SELECT password_ciphertext FROM smtp_settings WHERE id = '00000000-0000-0000-0000-000000000001'",
    )
    .fetch_one(&pool)
    .await
    .expect("read ciphertext");
    let stored_ct_1 = stored_ct_1.expect("ciphertext stored");
    assert_ne!(stored_ct_1, "super-secret-smtp-password");

    // Omitted password preserves existing ciphertext.
    let resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/admin/notifications/smtp",
        Some(json!({ "from_name": "kinet Ops" })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["password_set"], true);
    assert_eq!(body["from_name"], "kinet Ops");

    let stored_ct_2: Option<String> = sqlx::query_scalar(
        "SELECT password_ciphertext FROM smtp_settings WHERE id = '00000000-0000-0000-0000-000000000001'",
    )
    .fetch_one(&pool)
    .await
    .expect("read ciphertext");
    assert_eq!(stored_ct_2.as_deref(), Some(stored_ct_1.as_str()));

    // Blank password string preserves existing ciphertext.
    let resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/admin/notifications/smtp",
        Some(json!({ "password": "" })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["password_set"], true);

    let stored_ct_3: Option<String> = sqlx::query_scalar(
        "SELECT password_ciphertext FROM smtp_settings WHERE id = '00000000-0000-0000-0000-000000000001'",
    )
    .fetch_one(&pool)
    .await
    .expect("read ciphertext");
    assert_eq!(stored_ct_3.as_deref(), Some(stored_ct_1.as_str()));

    // Clearing password while enabled with username is rejected.
    let resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/admin/notifications/smtp",
        Some(json!({ "password": null })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, _) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Explicit null clears password when username is cleared or disabled.
    let resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/admin/notifications/smtp",
        Some(json!({ "username": null, "password": null })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "clear username+password: {body}");
    assert!(body["username"].is_null());
    assert_eq!(body["password_set"], false);

    let stored_ct_4: Option<String> = sqlx::query_scalar(
        "SELECT password_ciphertext FROM smtp_settings WHERE id = '00000000-0000-0000-0000-000000000001'",
    )
    .fetch_one(&pool)
    .await
    .expect("read ciphertext");
    assert!(stored_ct_4.is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn admin_smtp_test_email_behaviors_and_safety(pool: PgPool) {
    let mock_sender = Arc::new(common::MockEmailSender::new());
    let config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    let (app, state) =
        common::test_app_with_email_sender(pool.clone(), config, mock_sender.clone());

    let admin_id = common::create_local_user(
        &pool,
        "admin-smtp@example.com",
        "Admin SMTP",
        "Password123!",
        Role::SuperAdmin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::SuperAdmin);

    // Disabled SMTP -> 400.
    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/admin/notifications/smtp/test",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, _) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(mock_sender.sent_messages().is_empty());

    // Enable SMTP with valid password.
    let resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/admin/notifications/smtp",
        Some(json!({
            "enabled": true,
            "host": "smtp.example.com",
            "port": 587,
            "security": "starttls",
            "username": "mailer",
            "password": "secret-value",
            "from_email": "noreply@example.com"
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, _) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);

    // Undecryptable ciphertext -> 400 (Review Focus #2).
    let wrong_cipher = SecretCipher::for_test_ephemeral();
    let bad_ct = wrong_cipher.encrypt("other-secret").expect("encrypt");
    sqlx::query(
        "UPDATE smtp_settings SET password_ciphertext = $1 WHERE id = '00000000-0000-0000-0000-000000000001'",
    )
    .bind(bad_ct)
    .execute(&pool)
    .await
    .expect("corrupt ciphertext");

    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/admin/notifications/smtp/test",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, err) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "undecryptable: {err}");
    assert!(mock_sender.sent_messages().is_empty());

    // Restore valid password.
    let resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/admin/notifications/smtp",
        Some(json!({ "password": "secret-value" })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, _) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);

    // Sends fixed test email ONLY to calling admin's own email even when a body supplies another recipient.
    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/admin/notifications/smtp/test",
        Some(json!({ "to": "victim@evil.example", "subject": "override" })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "test email send: {body}");
    assert_eq!(body["sent_to"], "admin-smtp@example.com");

    let sent = mock_sender.sent_messages();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].message.to, "admin-smtp@example.com");
    assert_eq!(sent[0].message.subject, "kinet SMTP test");
    assert_eq!(sent[0].config.host, "smtp.example.com");

    // Admin with empty email -> 400.
    sqlx::query("UPDATE users SET email = '' WHERE id = $1")
        .bind(admin_id)
        .execute(&pool)
        .await
        .expect("blank admin email");
    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/admin/notifications/smtp/test",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, _) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(mock_sender.sent_messages().len(), 1);

    // Restore email and simulate relay failure -> 502 Bad Gateway with concise safe message.
    sqlx::query("UPDATE users SET email = 'admin-smtp@example.com' WHERE id = $1")
        .bind(admin_id)
        .execute(&pool)
        .await
        .expect("restore admin email");
    mock_sender.enqueue_send_error(EmailSendError {
        reason: "535 internal secret AUTH trace smtp-internal.local".to_string(),
        permanent: false,
    });
    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/admin/notifications/smtp/test",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, err) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "relay failure: {err}");
    let err_str = err.to_string();
    assert!(!err_str.contains("smtp-internal.local"));
    assert!(!err_str.contains("AUTH trace"));
}

#[sqlx::test(migrations = "./migrations")]
async fn user_notification_preferences_role_scoping_defaults_and_validation(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let admin_id = common::create_local_user(
        &pool,
        "admin-pref@example.com",
        "Admin Pref",
        "Password123!",
        Role::SuperAdmin,
        true,
    )
    .await;
    let op_id = common::create_local_user(
        &pool,
        "op-pref@example.com",
        "Operator Pref",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req-pref@example.com",
        "Requester Pref",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;

    let root_auth = common::bearer_for(&state, admin_id, Role::SuperAdmin);
    let op_auth = common::bearer_for(&state, op_id, Role::Operator);
    let req_auth = common::bearer_for(&state, req_id, Role::Requester);

    // Requester gets exactly 3 defaults, email_delivery_enabled=false while SMTP is disabled.
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications/preferences",
        None,
        Some(&req_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "req prefs: {body}");
    assert_eq!(body["email_delivery_enabled"], false);
    let req_items = body["items"].as_array().unwrap();
    assert_eq!(req_items.len(), 4);
    let req_types: Vec<&str> = req_items
        .iter()
        .map(|v| v["notification_type"].as_str().unwrap())
        .collect();
    assert_eq!(
        req_types,
        vec![
            "ticket_created",
            "ticket_status_changed",
            "public_comment_added",
            "approval_requested"
        ]
    );
    assert!(req_items.iter().all(|v| v["email_enabled"] == true));

    // Requester cannot update workbench-only types, empty list, or duplicates.
    for bad_body in [
        json!({ "items": [] }),
        json!({ "items": [{ "notification_type": "internal_comment_added", "email_enabled": false }] }),
        json!({ "items": [{ "notification_type": "ticket_assigned", "email_enabled": false }] }),
        json!({ "items": [{ "notification_type": "ticket_group_assigned", "email_enabled": false }] }),
        json!({ "items": [{ "notification_type": "priority_escalated", "email_enabled": false }] }),
        json!({
            "items": [
                { "notification_type": "ticket_created", "email_enabled": false },
                { "notification_type": "ticket_created", "email_enabled": true }
            ]
        }),
    ] {
        let resp = common::send_request(
            &app,
            Method::PATCH,
            "/api/v1/notifications/preferences",
            Some(bad_body.clone()),
            Some(&req_auth),
            None,
        )
        .await;
        let (status, _, _) = common::read_response_json(resp).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "expected 400 for requester PATCH {bad_body}"
        );
    }

    // Enable SMTP and verify email_delivery_enabled flips to true.
    let resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/admin/notifications/smtp",
        Some(json!({
            "enabled": true,
            "host": "smtp.example.com",
            "from_email": "noreply@example.com"
        })),
        Some(&root_auth),
        None,
    )
    .await;
    let (status, _, _) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);

    // Operator gets all 9 defaults and email_delivery_enabled=true.
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/notifications/preferences",
        None,
        Some(&op_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["email_delivery_enabled"], true);
    let op_items = body["items"].as_array().unwrap();
    assert_eq!(op_items.len(), 9);
    let op_types: Vec<&str> = op_items
        .iter()
        .map(|v| v["notification_type"].as_str().unwrap())
        .collect();
    assert_eq!(
        op_types,
        vec![
            "ticket_created",
            "ticket_assigned",
            "ticket_group_assigned",
            "ticket_status_changed",
            "public_comment_added",
            "internal_comment_added",
            "priority_escalated",
            "approval_requested",
            "approval_decided",
        ]
    );

    // Operator toggles two types off, then turns one back on.
    let resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/notifications/preferences",
        Some(json!({
            "items": [
                { "notification_type": "internal_comment_added", "email_enabled": false },
                { "notification_type": "priority_escalated", "email_enabled": false }
            ]
        })),
        Some(&op_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["email_delivery_enabled"], true);
    let find_pref = |items: &Value, key: &str| -> bool {
        items
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["notification_type"] == key)
            .unwrap()["email_enabled"]
            .as_bool()
            .unwrap()
    };
    assert!(!find_pref(&body["items"], "internal_comment_added"));
    assert!(!find_pref(&body["items"], "priority_escalated"));
    assert!(find_pref(&body["items"], "ticket_created"));

    let resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/notifications/preferences",
        Some(json!({
            "items": [{ "notification_type": "internal_comment_added", "email_enabled": true }]
        })),
        Some(&op_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert!(find_pref(&body["items"], "internal_comment_added"));
    assert!(!find_pref(&body["items"], "priority_escalated"));
}

#[sqlx::test(migrations = "./migrations")]
async fn admin_outbox_list_filter_sort_counts_and_get(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let admin_id = common::create_local_user(
        &pool,
        "admin-outbox@example.com",
        "Admin Outbox",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    let op_id = common::create_local_user(
        &pool,
        "op-outbox@example.com",
        "Op Outbox",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    let ticket_a = insert_test_ticket(&pool, "INC-10", "incident", Some(op_id), "Alpha").await;
    let ticket_b = insert_test_ticket(&pool, "INQ-20", "inquiry", Some(op_id), "Beta").await;

    let t1 = DateTime::parse_from_rfc3339("2026-12-01T10:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let t2 = t1 + Duration::minutes(10);
    let t3 = t1 + Duration::minutes(20);
    let t4 = t1 + Duration::minutes(30);

    let id_pending = Uuid::parse_str("01900000-0000-7000-8000-000000000001").unwrap();
    let id_sending = Uuid::parse_str("01900000-0000-7000-8000-000000000002").unwrap();
    let id_sent = Uuid::parse_str("01900000-0000-7000-8000-000000000003").unwrap();
    let id_failed = Uuid::parse_str("01900000-0000-7000-8000-000000000004").unwrap();

    insert_outbox_row(
        &pool,
        id_pending,
        "email",
        Some(ticket_a),
        Some(op_id),
        "ticket_created",
        "alpha_100%@example.com",
        "[INC-10] New Incident",
        json!({ "body": "Pending body" }),
        "pending",
        0,
        9,
        None,
        None,
        None,
        t1,
        t1,
    )
    .await;
    insert_outbox_row(
        &pool,
        id_sending,
        "email",
        Some(ticket_a),
        Some(op_id),
        "ticket_assigned",
        "alphax1000@example.com",
        "[INC-10] Assigned",
        json!({ "body": "Sending body" }),
        "sending",
        1,
        9,
        None,
        Some(t2 + Duration::minutes(15)),
        None,
        t2,
        t2,
    )
    .await;
    insert_outbox_row(
        &pool,
        id_sent,
        "email",
        Some(ticket_b),
        Some(op_id),
        "public_comment_added",
        "gamma@example.com",
        "[INQ-20] New comment",
        json!({ "body": "Sent body" }),
        "sent",
        1,
        9,
        None,
        None,
        Some(t3 + Duration::seconds(5)),
        t3,
        t3,
    )
    .await;
    insert_outbox_row(
        &pool,
        id_failed,
        "email",
        Some(ticket_b),
        Some(op_id),
        "internal_comment_added",
        "deadletter@example.com",
        "[INQ-20] New internal note",
        json!({ "body": "Failed body" }),
        "failed",
        9,
        9,
        Some("550 mailbox unavailable"),
        None,
        None,
        t4,
        t4,
    )
    .await;

    // Default list: -created_at, limit=20, accurate status counts.
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/admin/notifications/outbox",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "list outbox: {body}");
    assert_eq!(body["total"], 4);
    assert_eq!(body["pending_count"], 1);
    assert_eq!(body["sending_count"], 1);
    assert_eq!(body["sent_count"], 1);
    assert_eq!(body["failed_count"], 1);
    assert_eq!(body["limit"], 20);
    assert_eq!(body["offset"], 0);
    let ids = |b: &Value| -> Vec<String> {
        b["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(
        ids(&body),
        vec![
            id_failed.to_string(),
            id_sent.to_string(),
            id_sending.to_string(),
            id_pending.to_string()
        ]
    );

    // Filter by status preserves global status counts.
    let resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/admin/notifications/outbox?q=status:eq:failed",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 1);
    assert_eq!(body["pending_count"], 1);
    assert_eq!(body["sending_count"], 1);
    assert_eq!(body["sent_count"], 1);
    assert_eq!(body["failed_count"], 1);
    assert_eq!(ids(&body), vec![id_failed.to_string()]);

    // Filters: channel, notification_type, recipient (with literal _ and %), ticket_id, created_at.
    for (uri, expected) in [
        (
            "/api/v1/admin/notifications/outbox?q=channel:eq:email&limit=2&offset=1",
            vec![id_sent.to_string(), id_sending.to_string()],
        ),
        (
            "/api/v1/admin/notifications/outbox?q=notification_type:in:ticket_created,public_comment_added",
            vec![id_sent.to_string(), id_pending.to_string()],
        ),
        (
            "/api/v1/admin/notifications/outbox?q=recipient:like:alpha_100%25",
            vec![id_pending.to_string()],
        ),
        (
            &format!("/api/v1/admin/notifications/outbox?q=ticket_id:eq:{ticket_b}"),
            vec![id_failed.to_string(), id_sent.to_string()],
        ),
        (
            "/api/v1/admin/notifications/outbox?q=created_at:gte:2026-12-01T10:20:00Z",
            vec![id_failed.to_string(), id_sent.to_string()],
        ),
        (
            "/api/v1/admin/notifications/outbox?s=-attempts,recipient",
            vec![
                id_failed.to_string(),
                id_sending.to_string(),
                id_sent.to_string(),
                id_pending.to_string(),
            ],
        ),
    ] {
        let resp = common::send_request(&app, Method::GET, uri, None, Some(&admin_auth), None).await;
        let (status, _, body) = common::read_response_json(resp).await;
        assert_eq!(status, StatusCode::OK, "query {uri}: {body}");
        assert_eq!(ids(&body), expected, "unexpected IDs for {uri}");
    }

    // Invalid bounds / params -> 400.
    for bad_uri in [
        "/api/v1/admin/notifications/outbox?limit=101",
        "/api/v1/admin/notifications/outbox?limit=0",
        "/api/v1/admin/notifications/outbox?offset=-1",
        "/api/v1/admin/notifications/outbox?field=payload",
        "/api/v1/admin/notifications/outbox?q=attempts:eq:1",
        "/api/v1/admin/notifications/outbox?s=payload",
        "/api/v1/admin/notifications/outbox?q=status:eq:unknown",
    ] {
        let resp =
            common::send_request(&app, Method::GET, bad_uri, None, Some(&admin_auth), None).await;
        let (status, _, _) = common::read_response_json(resp).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "bad query {bad_uri}");
    }

    // Single GET returns full details including payload & last_error; missing returns 404.
    let resp = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/admin/notifications/outbox/{id_failed}"),
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["id"], id_failed.to_string());
    assert_eq!(body["status"], "failed");
    assert_eq!(body["attempts"], 9);
    assert_eq!(body["max_attempts"], 9);
    assert_eq!(body["last_error"], "550 mailbox unavailable");
    assert_eq!(body["payload"]["body"], "Failed body");

    let missing_id = Uuid::now_v7();
    let resp = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/admin/notifications/outbox/{missing_id}"),
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, _) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn admin_outbox_retry_and_delete_enforce_state_and_eligibility(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let admin_id = common::create_local_user(
        &pool,
        "admin-rd@example.com",
        "Admin RD",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    let op_id = common::create_local_user(
        &pool,
        "op-rd@example.com",
        "Op RD",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let inactive_id = common::create_local_user(
        &pool,
        "inactive@example.com",
        "Inactive User",
        "Password123!",
        Role::Operator,
        false,
    )
    .await;
    let demoted_id = common::create_local_user(
        &pool,
        "demoted@example.com",
        "Demoted User",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    let inquiry_ticket =
        insert_test_ticket(&pool, "INQ-90", "inquiry", Some(demoted_id), "Portal Q").await;
    let incident_ticket =
        insert_test_ticket(&pool, "INC-91", "incident", Some(op_id), "Internal Inc").await;
    let now = Utc::now();

    let id_failed_ok = Uuid::now_v7();
    let id_failed_inactive = Uuid::now_v7();
    let id_failed_deleted = Uuid::now_v7();
    let id_failed_demoted_type = Uuid::now_v7();
    let id_failed_demoted_ticket = Uuid::now_v7();
    let id_pending = Uuid::now_v7();
    let id_sending = Uuid::now_v7();
    let id_sent = Uuid::now_v7();

    insert_outbox_row(
        &pool,
        id_failed_ok,
        "email",
        Some(incident_ticket),
        Some(op_id),
        "internal_comment_added",
        "op-rd@example.com",
        "[INC-91] Note",
        json!({ "body": "ok" }),
        "failed",
        9,
        9,
        Some("timeout"),
        Some(now - Duration::minutes(5)),
        None,
        now + Duration::hours(1),
        now,
    )
    .await;
    insert_outbox_row(
        &pool,
        id_failed_inactive,
        "email",
        Some(incident_ticket),
        Some(inactive_id),
        "ticket_assigned",
        "inactive@example.com",
        "[INC-91] Assigned",
        json!({ "body": "inactive" }),
        "failed",
        3,
        9,
        Some("bounced"),
        None,
        None,
        now,
        now,
    )
    .await;
    insert_outbox_row(
        &pool,
        id_failed_deleted,
        "email",
        Some(incident_ticket),
        None,
        "ticket_assigned",
        "gone@example.com",
        "[INC-91] Deleted",
        json!({ "body": "deleted" }),
        "failed",
        3,
        9,
        Some("bounced"),
        None,
        None,
        now,
        now,
    )
    .await;
    insert_outbox_row(
        &pool,
        id_failed_demoted_type,
        "email",
        Some(inquiry_ticket),
        Some(demoted_id),
        "internal_comment_added",
        "demoted@example.com",
        "[INQ-90] Internal",
        json!({ "body": "secret" }),
        "failed",
        3,
        9,
        Some("bounced"),
        None,
        None,
        now,
        now,
    )
    .await;
    insert_outbox_row(
        &pool,
        id_failed_demoted_ticket,
        "email",
        Some(incident_ticket),
        Some(demoted_id),
        "public_comment_added",
        "demoted@example.com",
        "[INC-91] Comment",
        json!({ "body": "incident" }),
        "failed",
        3,
        9,
        Some("bounced"),
        None,
        None,
        now,
        now,
    )
    .await;
    insert_outbox_row(
        &pool,
        id_pending,
        "email",
        Some(inquiry_ticket),
        Some(op_id),
        "ticket_created",
        "op-rd@example.com",
        "[INQ-90] Created",
        json!({ "body": "pending" }),
        "pending",
        0,
        9,
        None,
        None,
        None,
        now,
        now,
    )
    .await;
    insert_outbox_row(
        &pool,
        id_sending,
        "email",
        Some(inquiry_ticket),
        Some(op_id),
        "ticket_created",
        "op-rd@example.com",
        "[INQ-90] Created",
        json!({ "body": "sending" }),
        "sending",
        1,
        9,
        None,
        Some(now + Duration::minutes(15)),
        None,
        now,
        now,
    )
    .await;
    insert_outbox_row(
        &pool,
        id_sent,
        "email",
        Some(inquiry_ticket),
        Some(op_id),
        "ticket_created",
        "op-rd@example.com",
        "[INQ-90] Created",
        json!({ "body": "sent" }),
        "sent",
        1,
        9,
        None,
        None,
        Some(now),
        now,
        now,
    )
    .await;

    // Eligible failed row resets cleanly to pending.
    let resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/admin/notifications/outbox/{id_failed_ok}/retry"),
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "retry eligible: {body}");
    assert_eq!(body["id"], id_failed_ok.to_string());
    assert_eq!(body["status"], "pending");
    assert_eq!(body["attempts"], 0);
    assert!(body["last_error"].is_null());
    assert!(body["lease_expires_at"].is_null());
    let next_at = DateTime::parse_from_rfc3339(body["next_attempt_at"].as_str().unwrap())
        .unwrap()
        .with_timezone(&Utc);
    assert!(next_at <= Utc::now() + Duration::seconds(5));

    // Retry rejects missing (404), non-failed (409), and ineligible recipients (409).
    let missing_id = Uuid::now_v7();
    let resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/admin/notifications/outbox/{missing_id}/retry"),
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(
        common::read_response_json(resp).await.0,
        StatusCode::NOT_FOUND
    );

    for (label, id) in [
        ("pending", id_pending),
        ("sending", id_sending),
        ("sent", id_sent),
        ("inactive_user", id_failed_inactive),
        ("deleted_user", id_failed_deleted),
        ("demoted_event_type", id_failed_demoted_type),
        ("demoted_ticket_type", id_failed_demoted_ticket),
    ] {
        let resp = common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/admin/notifications/outbox/{id}/retry"),
            None,
            Some(&admin_auth),
            None,
        )
        .await;
        let (status, _, _) = common::read_response_json(resp).await;
        assert_eq!(status, StatusCode::CONFLICT, "retry {label} should 409");
    }

    // Delete rejects unknown (404), pending/sending (409), and deletes sent/failed (204).
    let resp = common::send_request(
        &app,
        Method::DELETE,
        &format!("/api/v1/admin/notifications/outbox/{missing_id}"),
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(
        common::read_response_json(resp).await.0,
        StatusCode::NOT_FOUND
    );

    for (label, id) in [("pending", id_pending), ("sending", id_sending)] {
        let resp = common::send_request(
            &app,
            Method::DELETE,
            &format!("/api/v1/admin/notifications/outbox/{id}"),
            None,
            Some(&admin_auth),
            None,
        )
        .await;
        let (status, _, _) = common::read_response_json(resp).await;
        assert_eq!(status, StatusCode::CONFLICT, "delete {label} should 409");
    }

    for (label, id) in [("sent", id_sent), ("failed", id_failed_inactive)] {
        let resp = common::send_request(
            &app,
            Method::DELETE,
            &format!("/api/v1/admin/notifications/outbox/{id}"),
            None,
            Some(&admin_auth),
            None,
        )
        .await;
        let (status, _, body) = common::read_response_json(resp).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "delete {label} should 204");
        assert!(body.is_null());

        let get_resp = common::send_request(
            &app,
            Method::GET,
            &format!("/api/v1/admin/notifications/outbox/{id}"),
            None,
            Some(&admin_auth),
            None,
        )
        .await;
        assert_eq!(
            common::read_response_json(get_resp).await.0,
            StatusCode::NOT_FOUND
        );
    }
}
