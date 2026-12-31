mod common;

use std::path::Path;
use std::sync::Arc;

use axum::http::{header, Method, StatusCode};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::Utc;
use kinet_api::auth::rate_limit::account_scope_key;
use kinet_api::auth::totp::{
    generate_secret_base32, generate_totp_code, rotate_totp_secrets, TOTP_CHALLENGE_COOKIE_NAME,
    TOTP_CHALLENGE_TTL_SECS, TOTP_DEVICE_COOKIE_NAME, TOTP_DEVICE_TTL_SECS, TOTP_PERIOD_SECS,
};
use kinet_api::auth::{seed_user_with_role, Role, DEFAULT_TENANT_ID};
use kinet_api::config::Config;
use kinet_api::crypto::SecretCipher;
use serde_json::{json, Value};
use uuid::Uuid;

fn current_step() -> i64 {
    Utc::now().timestamp().div_euclid(TOTP_PERIOD_SECS as i64)
}

fn code_for_step(secret: &str, step: i64) -> String {
    generate_totp_code(secret, step).expect("generate TOTP code")
}

fn wrong_code(secret: &str, step: i64) -> String {
    let valid_window = [
        code_for_step(secret, step - 1),
        code_for_step(secret, step),
        code_for_step(secret, step + 1),
    ];
    for candidate in ["000000", "111111", "222222", "333333"] {
        if !valid_window.iter().any(|code| code == candidate) {
            return candidate.to_string();
        }
    }
    "999999".to_string()
}

fn assert_no_secret_fields(value: &Value) {
    let obj = value.as_object().expect("JSON object expected");
    assert!(
        !obj.contains_key("totp_secret"),
        "must not leak totp_secret"
    );
    assert!(
        !obj.contains_key("totp_last_step"),
        "must not leak totp_last_step"
    );
    assert!(
        !obj.contains_key("totp_device_epoch"),
        "must not leak totp_device_epoch"
    );
}

fn find_set_cookie(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    common::extract_set_cookies(headers)
        .into_iter()
        .find(|cookie| cookie.starts_with(&prefix))
}

fn assert_cookie_cleared(headers: &axum::http::HeaderMap, name: &str) {
    let cookie = find_set_cookie(headers, name)
        .unwrap_or_else(|| panic!("expected clearing Set-Cookie for {name}"));
    assert!(
        cookie.starts_with(&format!("{name}=;")) && cookie.contains("Max-Age=0"),
        "expected {name} to be cleared with Max-Age=0, got: {cookie}"
    );
}

async fn login_raw(
    app: &axum::Router,
    tenant: &str,
    email: &str,
    password: &str,
    cookie: Option<&str>,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let resp = common::send_request(
        app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({ "tenant": tenant, "email": email, "password": password })),
        None,
        cookie,
    )
    .await;
    common::read_response_json(resp).await
}

async fn login_totp_raw(
    app: &axum::Router,
    code: &str,
    remember_device: bool,
    challenge_cookie: Option<&str>,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let cookie = challenge_cookie.map(|val| format!("{TOTP_CHALLENGE_COOKIE_NAME}={val}"));
    let resp = common::send_request(
        app,
        Method::POST,
        "/api/v1/auth/login/totp",
        Some(json!({ "code": code, "remember_device": remember_device })),
        None,
        cookie.as_deref(),
    )
    .await;
    common::read_response_json(resp).await
}

async fn create_tenant(
    pool: &sqlx::PgPool,
    slug: &str,
    is_active: bool,
    require_mfa: bool,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tenants (id, slug, display_name, is_active, require_mfa)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(slug)
    .bind(format!("{slug} Corp"))
    .bind(is_active)
    .bind(require_mfa)
    .execute(pool)
    .await
    .expect("insert tenant");
    id
}

#[sqlx::test(migrations = "./migrations")]
async fn login_enroll_verify_and_replay_rejection(pool: sqlx::PgPool) {
    let (app, _state) = common::test_app(pool.clone());
    let tenant_id = create_tenant(&pool, "acme", true, true).await;
    let user_id = common::create_tenant_user(
        &pool,
        tenant_id,
        "alice@acme.example",
        "Alice Ops",
        "AlicePassword123!",
        Role::Operator,
        true,
    )
    .await;
    let super_id = common::create_tenant_user(
        &pool,
        DEFAULT_TENANT_ID,
        "root@platform.example",
        "Root Admin",
        "RootPassword123!",
        Role::SuperAdmin,
        true,
    )
    .await;

    // 1. Tenant requires MFA and user is not enrolled -> step 1 returns enroll challenge.
    let (status, headers, body) = login_raw(
        &app,
        "acme",
        "alice@acme.example",
        "AlicePassword123!",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login challenge: {body}");
    assert_eq!(body["totp_required"], true);
    assert_eq!(body["mode"], "enroll");
    assert_eq!(body["expires_in"], TOTP_CHALLENGE_TTL_SECS as u64);
    assert!(body.get("access_token").is_none());
    let secret = body["secret"].as_str().expect("enroll secret").to_string();
    let otpauth_uri = body["otpauth_uri"].as_str().expect("otpauth_uri");
    assert!(otpauth_uri.starts_with("otpauth://totp/"));
    assert!(otpauth_uri.contains(&secret));
    assert!(find_set_cookie(&headers, "kinet_refresh").is_none());

    let raw_challenge_set =
        find_set_cookie(&headers, TOTP_CHALLENGE_COOKIE_NAME).expect("challenge Set-Cookie");
    assert!(raw_challenge_set.contains("HttpOnly; SameSite=Lax; Path=/api/v1/auth; Max-Age=300"));
    assert!(!raw_challenge_set.contains(&secret));
    let challenge_cookie = common::extract_cookie_value(&headers, TOTP_CHALLENGE_COOKIE_NAME)
        .expect("challenge cookie value");

    // 2. Malformed code returns 400 without counting toward lockout or clearing challenge.
    let (bad_status, bad_headers, bad_body) =
        login_totp_raw(&app, "12ab56", false, Some(&challenge_cookie)).await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST, "body: {bad_body}");
    assert!(find_set_cookie(&bad_headers, TOTP_CHALLENGE_COOKIE_NAME).is_none());
    let failed_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM login_attempts WHERE scope = 'account' AND scope_key = $1",
    )
    .bind(account_scope_key("acme", "alice@acme.example"))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(failed_rows, 0, "malformed code must not record failure");

    // 3. Space-formatted valid code completes enrollment and returns session + clears challenge.
    let step = current_step();
    let valid_code = code_for_step(&secret, step);
    let spaced_code = format!("{} {}", &valid_code[..3], &valid_code[3..]);
    let (ok_status, ok_headers, ok_body) =
        login_totp_raw(&app, &spaced_code, false, Some(&challenge_cookie)).await;
    assert_eq!(ok_status, StatusCode::OK, "enroll complete: {ok_body}");
    assert_eq!(ok_body["user"]["id"], user_id.to_string());
    assert_eq!(ok_body["user"]["totp_enabled"], true);
    assert_eq!(ok_body["user"]["totp_enrolled"], true);
    assert_eq!(ok_body["user"]["totp_required_by_tenant"], true);
    assert_no_secret_fields(&ok_body["user"]);
    assert_cookie_cleared(&ok_headers, TOTP_CHALLENGE_COOKIE_NAME);
    assert!(find_set_cookie(&ok_headers, TOTP_DEVICE_COOKIE_NAME).is_none());

    let access_token = ok_body["access_token"].as_str().unwrap();
    let refresh_cookie = common::extract_cookie_value(&ok_headers, "kinet_refresh").unwrap();

    // GET /me, PATCH /me, and /refresh expose the same MFA status and omit secret columns.
    let (me_status, me_body) = common::call(
        &app,
        Method::GET,
        "/api/v1/auth/me",
        None,
        &format!("Bearer {access_token}"),
    )
    .await;
    assert_eq!(me_status, StatusCode::OK);
    assert_eq!(me_body["totp_enabled"], true);
    assert_eq!(me_body["totp_enrolled"], true);
    assert_eq!(me_body["totp_required_by_tenant"], true);
    assert_no_secret_fields(&me_body);

    let (patch_status, patch_body) = common::call(
        &app,
        Method::PATCH,
        "/api/v1/auth/me",
        Some(json!({ "avatar_style": "critter" })),
        &format!("Bearer {access_token}"),
    )
    .await;
    assert_eq!(patch_status, StatusCode::OK);
    assert_eq!(patch_body["totp_enabled"], true);
    assert_eq!(patch_body["totp_enrolled"], true);
    assert_eq!(patch_body["totp_required_by_tenant"], true);
    assert_no_secret_fields(&patch_body);

    let refresh_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={refresh_cookie}")),
    )
    .await;
    let (ref_status, _, ref_body) = common::read_response_json(refresh_resp).await;
    assert_eq!(ref_status, StatusCode::OK);
    assert_eq!(ref_body["user"]["totp_enabled"], true);
    assert_eq!(ref_body["user"]["totp_enrolled"], true);
    assert_eq!(ref_body["user"]["totp_required_by_tenant"], true);
    assert_no_secret_fields(&ref_body["user"]);

    // Secret in database is encrypted, never plaintext.
    let stored_secret: Option<String> =
        sqlx::query_scalar("SELECT totp_secret FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let stored_secret = stored_secret.expect("totp_secret stored");
    assert!(stored_secret.starts_with("v1:"));
    assert_ne!(stored_secret, secret);

    // 4. Subsequent login returns verify challenge (no secret or otpauth_uri).
    let (v_status, v_headers, v_body) = login_raw(
        &app,
        "acme",
        "alice@acme.example",
        "AlicePassword123!",
        None,
    )
    .await;
    assert_eq!(v_status, StatusCode::OK, "verify challenge: {v_body}");
    assert_eq!(v_body["totp_required"], true);
    assert_eq!(v_body["mode"], "verify");
    assert!(v_body.get("secret").is_none());
    assert!(v_body.get("otpauth_uri").is_none());
    let verify_challenge = common::extract_cookie_value(&v_headers, TOTP_CHALLENGE_COOKIE_NAME)
        .expect("verify challenge cookie");

    // 5. Replaying the exact same step's code is rejected with 401 totp_invalid and keeps cookie.
    let (replay_status, replay_headers, replay_body) =
        login_totp_raw(&app, &valid_code, false, Some(&verify_challenge)).await;
    assert_eq!(replay_status, StatusCode::UNAUTHORIZED);
    assert_eq!(replay_body["code"], "totp_invalid");
    assert!(find_set_cookie(&replay_headers, TOTP_CHALLENGE_COOKIE_NAME).is_none());

    // Next time step succeeds.
    let next_code = code_for_step(&secret, step + 1);
    let (v_ok_status, v_ok_headers, v_ok_body) =
        login_totp_raw(&app, &next_code, false, Some(&verify_challenge)).await;
    assert_eq!(v_ok_status, StatusCode::OK, "verify ok: {v_ok_body}");
    assert_cookie_cleared(&v_ok_headers, TOTP_CHALLENGE_COOKIE_NAME);

    // 6. Super admin browsing a tenant with require_mfa = TRUE always has totp_required_by_tenant = false.
    let mut super_session =
        common::Session::login(&app, "", "root@platform.example", "RootPassword123!")
            .await
            .expect("super admin login");
    assert_eq!(super_session.body["user"]["id"], super_id.to_string());
    assert_eq!(super_session.body["user"]["totp_required_by_tenant"], false);
    let sel_status = super_session
        .change(&app, "tenant", Some(json!({ "tenant_id": tenant_id })))
        .await;
    assert_eq!(sel_status, StatusCode::OK);
    assert_eq!(super_session.body["tenant"]["id"], tenant_id.to_string());
    assert_eq!(super_session.body["user"]["totp_required_by_tenant"], false);
    let (sa_me_status, sa_me_body) = super_session
        .call(&app, Method::GET, "/api/v1/auth/me", None)
        .await;
    assert_eq!(sa_me_status, StatusCode::OK);
    assert_eq!(sa_me_body["totp_required_by_tenant"], false);
}

#[sqlx::test(migrations = "./migrations")]
async fn totp_failures_integrate_with_rate_limit_and_password_alone_does_not_reset(
    pool: sqlx::PgPool,
) {
    let mut cfg = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    cfg.login_rate_limit.account_max_attempts = 3;
    cfg.login_rate_limit.lockout_base_secs = 60;
    let (app, state) = common::test_app_with_config(pool.clone(), cfg);

    let secret = generate_secret_base32();
    let user_id = common::create_local_user(
        &pool,
        "locked@example.com",
        "Locked User",
        "LockedPass123!",
        Role::Operator,
        true,
    )
    .await;
    sqlx::query("UPDATE users SET totp_enabled = TRUE, totp_secret = $1 WHERE id = $2")
        .bind(state.cipher.encrypt(&secret).unwrap())
        .bind(user_id)
        .execute(&pool)
        .await
        .unwrap();

    // Step 1 succeeds and issues verify challenge.
    let (status, headers, _) = login_raw(
        &app,
        "default",
        "locked@example.com",
        "LockedPass123!",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let challenge = common::extract_cookie_value(&headers, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    let step = current_step();
    let bad = wrong_code(&secret, step);

    // Two failed TOTP attempts return 401 totp_invalid and retain challenge cookie.
    for _ in 0..2 {
        let (st, hdrs, body) = login_totp_raw(&app, &bad, false, Some(&challenge)).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        assert_eq!(body["code"], "totp_invalid");
        assert!(find_set_cookie(&hdrs, TOTP_CHALLENGE_COOKIE_NAME).is_none());
    }

    let count_before: i32 = sqlx::query_scalar(
        "SELECT failed_count FROM login_attempts WHERE scope = 'account' AND scope_key = $1",
    )
    .bind(account_scope_key("default", "locked@example.com"))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count_before, 2);

    // Valid step 1 password alone must NOT reset failed_count.
    let (re_status, re_headers, re_body) = login_raw(
        &app,
        "default",
        "locked@example.com",
        "LockedPass123!",
        None,
    )
    .await;
    assert_eq!(re_status, StatusCode::OK);
    assert_eq!(re_body["totp_required"], true);
    let challenge_2 =
        common::extract_cookie_value(&re_headers, TOTP_CHALLENGE_COOKIE_NAME).unwrap();

    let count_after_pw: i32 = sqlx::query_scalar(
        "SELECT failed_count FROM login_attempts WHERE scope = 'account' AND scope_key = $1",
    )
    .bind(account_scope_key("default", "locked@example.com"))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        count_after_pw, 2,
        "password-only step 1 must not reset account failures"
    );

    // Third failed TOTP attempt triggers lockout.
    let (st3, _, body3) = login_totp_raw(&app, &bad, false, Some(&challenge_2)).await;
    assert_eq!(st3, StatusCode::UNAUTHORIZED);
    assert_eq!(body3["code"], "totp_invalid");

    // Both /login and /login/totp now return 429 with Retry-After.
    let (locked_pw_status, locked_pw_headers, _) = login_raw(
        &app,
        "default",
        "locked@example.com",
        "LockedPass123!",
        None,
    )
    .await;
    assert_eq!(locked_pw_status, StatusCode::TOO_MANY_REQUESTS);
    assert!(locked_pw_headers.get(header::RETRY_AFTER).is_some());

    let valid_code = code_for_step(&secret, step);
    let (locked_totp_status, locked_totp_headers, _) =
        login_totp_raw(&app, &valid_code, false, Some(&challenge_2)).await;
    assert_eq!(locked_totp_status, StatusCode::TOO_MANY_REQUESTS);
    assert!(locked_totp_headers.get(header::RETRY_AFTER).is_some());

    // After lockout expires, valid TOTP clears account failures.
    sqlx::query("UPDATE login_attempts SET locked_until = NOW() - INTERVAL '1 second'")
        .execute(&pool)
        .await
        .unwrap();
    let (ok_status, _, _) = login_totp_raw(&app, &valid_code, false, Some(&challenge_2)).await;
    assert_eq!(ok_status, StatusCode::OK);
    let remaining: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM login_attempts WHERE scope = 'account' AND scope_key = $1",
    )
    .bind(account_scope_key("default", "locked@example.com"))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(remaining, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn remembered_device_skips_totp_and_invalidates_on_password_change_reset_reenroll_and_cross_user(
    pool: sqlx::PgPool,
) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin@example.com",
        "Admin User",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    let user_a_id = common::create_local_user(
        &pool,
        "user-a@example.com",
        "User A",
        "UserAPass123!",
        Role::Operator,
        true,
    )
    .await;
    sqlx::query("UPDATE users SET totp_enabled = TRUE WHERE id = $1")
        .bind(user_a_id)
        .execute(&pool)
        .await
        .unwrap();

    let user_b_id = common::create_local_user(
        &pool,
        "user-b@example.com",
        "User B",
        "UserBPass123!",
        Role::Operator,
        true,
    )
    .await;
    let secret_b = generate_secret_base32();
    sqlx::query("UPDATE users SET totp_enabled = TRUE, totp_secret = $1 WHERE id = $2")
        .bind(state.cipher.encrypt(&secret_b).unwrap())
        .bind(user_b_id)
        .execute(&pool)
        .await
        .unwrap();

    // 1. Enroll User A with remember_device = true.
    let (st, hdrs, body) =
        login_raw(&app, "default", "user-a@example.com", "UserAPass123!", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["mode"], "enroll");
    let secret_a = body["secret"].as_str().unwrap().to_string();
    let challenge = common::extract_cookie_value(&hdrs, TOTP_CHALLENGE_COOKIE_NAME).unwrap();

    let (ok_st, ok_hdrs, ok_body) = login_totp_raw(
        &app,
        &code_for_step(&secret_a, current_step()),
        true,
        Some(&challenge),
    )
    .await;
    assert_eq!(ok_st, StatusCode::OK, "enroll A: {ok_body}");
    let device_set = find_set_cookie(&ok_hdrs, TOTP_DEVICE_COOKIE_NAME).expect("device Set-Cookie");
    assert!(device_set.contains(&format!(
        "HttpOnly; SameSite=Lax; Path=/api/v1/auth; Max-Age={TOTP_DEVICE_TTL_SECS}"
    )));
    let device_cookie_1 = common::extract_cookie_value(&ok_hdrs, TOTP_DEVICE_COOKIE_NAME).unwrap();
    let refresh_1 = common::extract_cookie_value(&ok_hdrs, "kinet_refresh").unwrap();
    let bearer_1 = format!("Bearer {}", ok_body["access_token"].as_str().unwrap());

    // 2. Logout clears kinet_refresh and kinet_totp_challenge, NOT kinet_totp_device.
    let logout_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/logout",
        None,
        None,
        Some(&format!(
            "kinet_refresh={refresh_1}; {TOTP_CHALLENGE_COOKIE_NAME}={challenge}; {TOTP_DEVICE_COOKIE_NAME}={device_cookie_1}"
        )),
    )
    .await;
    assert_eq!(logout_resp.status(), StatusCode::NO_CONTENT);
    assert_cookie_cleared(logout_resp.headers(), "kinet_refresh");
    assert_cookie_cleared(logout_resp.headers(), TOTP_CHALLENGE_COOKIE_NAME);
    assert!(find_set_cookie(logout_resp.headers(), TOTP_DEVICE_COOKIE_NAME).is_none());

    // 3. Logging in User A with remembered device cookie skips TOTP and returns session directly.
    let (skip_st, skip_hdrs, skip_body) = login_raw(
        &app,
        "default",
        "user-a@example.com",
        "UserAPass123!",
        Some(&format!("{TOTP_DEVICE_COOKIE_NAME}={device_cookie_1}")),
    )
    .await;
    assert_eq!(skip_st, StatusCode::OK, "skip login: {skip_body}");
    assert!(skip_body["access_token"].is_string());
    assert!(skip_body.get("totp_required").is_none());
    assert_cookie_cleared(&skip_hdrs, TOTP_CHALLENGE_COOKIE_NAME);

    // 4. User A's device cookie MUST NOT skip TOTP for User B.
    let (b_st, _, b_body) = login_raw(
        &app,
        "default",
        "user-b@example.com",
        "UserBPass123!",
        Some(&format!("{TOTP_DEVICE_COOKIE_NAME}={device_cookie_1}")),
    )
    .await;
    assert_eq!(b_st, StatusCode::OK);
    assert_eq!(b_body["totp_required"], true);
    assert_eq!(b_body["mode"], "verify");

    // 5. Self password change bumps totp_device_epoch and invalidates device_cookie_1.
    let (pw_st, _pw_body) = common::call(
        &app,
        Method::POST,
        "/api/v1/auth/me/password",
        Some(json!({
            "current_password": "UserAPass123!",
            "new_password": "UserANewPass123!"
        })),
        &bearer_1,
    )
    .await;
    assert_eq!(pw_st, StatusCode::OK);

    let (after_pw_st, after_pw_hdrs, after_pw_body) = login_raw(
        &app,
        "default",
        "user-a@example.com",
        "UserANewPass123!",
        Some(&format!("{TOTP_DEVICE_COOKIE_NAME}={device_cookie_1}")),
    )
    .await;
    assert_eq!(after_pw_st, StatusCode::OK);
    assert_eq!(after_pw_body["totp_required"], true);
    assert_eq!(after_pw_body["mode"], "verify");

    // Re-authenticate with remember_device = true (reset last_step to avoid 30s wait).
    sqlx::query("UPDATE users SET totp_last_step = NULL WHERE id = $1")
        .bind(user_a_id)
        .execute(&pool)
        .await
        .unwrap();
    let ch2 = common::extract_cookie_value(&after_pw_hdrs, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    let (ok2_st, ok2_hdrs, _) = login_totp_raw(
        &app,
        &code_for_step(&secret_a, current_step()),
        true,
        Some(&ch2),
    )
    .await;
    assert_eq!(ok2_st, StatusCode::OK);
    let device_cookie_2 = common::extract_cookie_value(&ok2_hdrs, TOTP_DEVICE_COOKIE_NAME).unwrap();

    // 6. Admin password reset bumps totp_device_epoch and invalidates device_cookie_2.
    let (reset_st, _) = common::call(
        &app,
        Method::POST,
        &format!("/api/v1/users/{user_a_id}/reset-password"),
        Some(json!({ "password": "UserAResetPass123!" })),
        &admin_auth,
    )
    .await;
    assert_eq!(reset_st, StatusCode::NO_CONTENT);

    let (after_reset_st, after_reset_hdrs, after_reset_body) = login_raw(
        &app,
        "default",
        "user-a@example.com",
        "UserAResetPass123!",
        Some(&format!("{TOTP_DEVICE_COOKIE_NAME}={device_cookie_2}")),
    )
    .await;
    assert_eq!(after_reset_st, StatusCode::OK);
    assert_eq!(after_reset_body["totp_required"], true);
    assert_eq!(after_reset_body["mode"], "verify");

    // Obtain device_cookie_3 before testing direct re-enrollment invalidation.
    sqlx::query("UPDATE users SET totp_last_step = NULL WHERE id = $1")
        .bind(user_a_id)
        .execute(&pool)
        .await
        .unwrap();
    let ch3 = common::extract_cookie_value(&after_reset_hdrs, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    let (ok3_st, ok3_hdrs, _) = login_totp_raw(
        &app,
        &code_for_step(&secret_a, current_step()),
        true,
        Some(&ch3),
    )
    .await;
    assert_eq!(ok3_st, StatusCode::OK);
    let device_cookie_3 = common::extract_cookie_value(&ok3_hdrs, TOTP_DEVICE_COOKIE_NAME).unwrap();

    // 7. Re-enrollment itself bumps totp_device_epoch and invalidates device_cookie_3 even if
    //    totp_secret was cleared without bumping epoch beforehand.
    sqlx::query("UPDATE users SET totp_secret = NULL, totp_last_step = NULL WHERE id = $1")
        .bind(user_a_id)
        .execute(&pool)
        .await
        .unwrap();
    let (reenroll_st, reenroll_hdrs, reenroll_body) = login_raw(
        &app,
        "default",
        "user-a@example.com",
        "UserAResetPass123!",
        Some(&format!("{TOTP_DEVICE_COOKIE_NAME}={device_cookie_3}")),
    )
    .await;
    assert_eq!(reenroll_st, StatusCode::OK);
    assert_eq!(reenroll_body["totp_required"], true);
    assert_eq!(reenroll_body["mode"], "enroll");
    let secret_a2 = reenroll_body["secret"].as_str().unwrap().to_string();
    let ch4 = common::extract_cookie_value(&reenroll_hdrs, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    let (ok4_st, ok4_hdrs, _) = login_totp_raw(
        &app,
        &code_for_step(&secret_a2, current_step()),
        true,
        Some(&ch4),
    )
    .await;
    assert_eq!(ok4_st, StatusCode::OK);
    let device_cookie_4 = common::extract_cookie_value(&ok4_hdrs, TOTP_DEVICE_COOKIE_NAME).unwrap();

    // Old device_cookie_3 must fail after re-enrollment; new device_cookie_4 skips TOTP.
    let (old3_st, _, old3_body) = login_raw(
        &app,
        "default",
        "user-a@example.com",
        "UserAResetPass123!",
        Some(&format!("{TOTP_DEVICE_COOKIE_NAME}={device_cookie_3}")),
    )
    .await;
    assert_eq!(old3_st, StatusCode::OK);
    assert_eq!(old3_body["totp_required"], true);

    let (new4_st, _, new4_body) = login_raw(
        &app,
        "default",
        "user-a@example.com",
        "UserAResetPass123!",
        Some(&format!("{TOTP_DEVICE_COOKIE_NAME}={device_cookie_4}")),
    )
    .await;
    assert_eq!(new4_st, StatusCode::OK);
    assert!(new4_body["access_token"].is_string());

    // 8. CLI recovery (`seed_user_with_role`) clears totp_secret & totp_last_step, bumps epoch,
    //    preserves totp_enabled = true, invalidates device_cookie_4, and prompts re-enrollment.
    let recovered_id = seed_user_with_role(
        &pool,
        "user-a@example.com",
        "User A Recovered",
        "UserACliPass123!",
        Role::Operator,
    )
    .await
    .unwrap();
    assert_eq!(recovered_id, user_a_id);
    let (totp_enabled, totp_secret, totp_last_step): (bool, Option<String>, Option<i64>) =
        sqlx::query_as("SELECT totp_enabled, totp_secret, totp_last_step FROM users WHERE id = $1")
            .bind(user_a_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(totp_enabled);
    assert!(totp_secret.is_none());
    assert!(totp_last_step.is_none());

    let (after_cli_st, _, after_cli_body) = login_raw(
        &app,
        "default",
        "user-a@example.com",
        "UserACliPass123!",
        Some(&format!("{TOTP_DEVICE_COOKIE_NAME}={device_cookie_4}")),
    )
    .await;
    assert_eq!(after_cli_st, StatusCode::OK);
    assert_eq!(after_cli_body["totp_required"], true);
    assert_eq!(after_cli_body["mode"], "enroll");
}

#[sqlx::test(migrations = "./migrations")]
async fn inactive_user_or_tenant_gets_403_before_totp_challenge(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let active_tenant = create_tenant(&pool, "activeco", true, true).await;
    let inactive_tenant = create_tenant(&pool, "pausedco", false, true).await;

    let inactive_user = common::create_tenant_user(
        &pool,
        active_tenant,
        "inactive@activeco.example",
        "Inactive User",
        "InactivePass123!",
        Role::Operator,
        false,
    )
    .await;
    let paused_user = common::create_tenant_user(
        &pool,
        inactive_tenant,
        "user@pausedco.example",
        "Paused User",
        "PausedPass123!",
        Role::Operator,
        true,
    )
    .await;
    let mid_user = common::create_tenant_user(
        &pool,
        active_tenant,
        "mid@activeco.example",
        "Mid User",
        "MidUserPass123!",
        Role::Operator,
        true,
    )
    .await;
    let secret = generate_secret_base32();
    for uid in [inactive_user, paused_user, mid_user] {
        sqlx::query("UPDATE users SET totp_enabled = TRUE, totp_secret = $1 WHERE id = $2")
            .bind(state.cipher.encrypt(&secret).unwrap())
            .bind(uid)
            .execute(&pool)
            .await
            .unwrap();
    }

    // Step 1: inactive user -> 403, no challenge cookie.
    let (st1, hdrs1, _) = login_raw(
        &app,
        "activeco",
        "inactive@activeco.example",
        "InactivePass123!",
        None,
    )
    .await;
    assert_eq!(st1, StatusCode::FORBIDDEN);
    assert!(find_set_cookie(&hdrs1, TOTP_CHALLENGE_COOKIE_NAME).is_none());

    // Step 1: inactive tenant -> 403, no challenge cookie.
    let (st2, hdrs2, _) = login_raw(
        &app,
        "pausedco",
        "user@pausedco.example",
        "PausedPass123!",
        None,
    )
    .await;
    assert_eq!(st2, StatusCode::FORBIDDEN);
    assert!(find_set_cookie(&hdrs2, TOTP_CHALLENGE_COOKIE_NAME).is_none());

    // Step 2: user deactivated mid-challenge -> 403 and challenge cleared.
    let (st3, hdrs3, _) = login_raw(
        &app,
        "activeco",
        "mid@activeco.example",
        "MidUserPass123!",
        None,
    )
    .await;
    assert_eq!(st3, StatusCode::OK);
    let ch_user = common::extract_cookie_value(&hdrs3, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    sqlx::query("UPDATE users SET is_active = FALSE WHERE id = $1")
        .bind(mid_user)
        .execute(&pool)
        .await
        .unwrap();
    let (res_u, res_u_hdrs, _) = login_totp_raw(
        &app,
        &code_for_step(&secret, current_step()),
        false,
        Some(&ch_user),
    )
    .await;
    assert_eq!(res_u, StatusCode::FORBIDDEN);
    assert_cookie_cleared(&res_u_hdrs, TOTP_CHALLENGE_COOKIE_NAME);

    // Step 2: tenant deactivated mid-challenge -> 403 and challenge cleared.
    sqlx::query("UPDATE users SET is_active = TRUE WHERE id = $1")
        .bind(mid_user)
        .execute(&pool)
        .await
        .unwrap();
    let (st4, hdrs4, _) = login_raw(
        &app,
        "activeco",
        "mid@activeco.example",
        "MidUserPass123!",
        None,
    )
    .await;
    assert_eq!(st4, StatusCode::OK);
    let ch_tenant = common::extract_cookie_value(&hdrs4, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    sqlx::query("UPDATE tenants SET is_active = FALSE WHERE id = $1")
        .bind(active_tenant)
        .execute(&pool)
        .await
        .unwrap();
    let (res_t, res_t_hdrs, _) = login_totp_raw(
        &app,
        &code_for_step(&secret, current_step()),
        false,
        Some(&ch_tenant),
    )
    .await;
    assert_eq!(res_t, StatusCode::FORBIDDEN);
    assert_cookie_cleared(&res_t_hdrs, TOTP_CHALLENGE_COOKIE_NAME);
}

#[sqlx::test(migrations = "./migrations")]
async fn mid_challenge_mutations_return_totp_challenge_expired_and_clear_cookie(
    pool: sqlx::PgPool,
) {
    let (app, state) = common::test_app(pool.clone());
    let user_id = common::create_local_user(
        &pool,
        "race@example.com",
        "Race User",
        "RacePass123!",
        Role::Operator,
        true,
    )
    .await;
    sqlx::query("UPDATE users SET totp_enabled = TRUE WHERE id = $1")
        .bind(user_id)
        .execute(&pool)
        .await
        .unwrap();

    // 1. Missing challenge cookie.
    let (miss_st, miss_hdrs, miss_body) = login_totp_raw(&app, "123456", false, None).await;
    assert_eq!(miss_st, StatusCode::UNAUTHORIZED);
    assert_eq!(miss_body["code"], "totp_challenge_expired");
    assert_cookie_cleared(&miss_hdrs, TOTP_CHALLENGE_COOKIE_NAME);

    // 2. Corrupt challenge cookie.
    let (bad_st, bad_hdrs, bad_body) =
        login_totp_raw(&app, "123456", false, Some("v1:corrupted")).await;
    assert_eq!(bad_st, StatusCode::UNAUTHORIZED);
    assert_eq!(bad_body["code"], "totp_challenge_expired");
    assert_cookie_cleared(&bad_hdrs, TOTP_CHALLENGE_COOKIE_NAME);

    // 3. Concurrent enrollment: two enroll challenges start; first completes, second expires.
    let (_, h1, b1) = login_raw(&app, "default", "race@example.com", "RacePass123!", None).await;
    let (_, h2, b2) = login_raw(&app, "default", "race@example.com", "RacePass123!", None).await;
    let ch1 = common::extract_cookie_value(&h1, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    let ch2 = common::extract_cookie_value(&h2, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    let secret1 = b1["secret"].as_str().unwrap();
    let secret2 = b2["secret"].as_str().unwrap();

    let (win_st, _, _) = login_totp_raw(
        &app,
        &code_for_step(secret1, current_step()),
        false,
        Some(&ch1),
    )
    .await;
    assert_eq!(win_st, StatusCode::OK);

    let (lose_st, lose_hdrs, lose_body) = login_totp_raw(
        &app,
        &code_for_step(secret2, current_step()),
        false,
        Some(&ch2),
    )
    .await;
    assert_eq!(lose_st, StatusCode::UNAUTHORIZED);
    assert_eq!(lose_body["code"], "totp_challenge_expired");
    assert_cookie_cleared(&lose_hdrs, TOTP_CHALLENGE_COOKIE_NAME);

    // 4. Admin/CLI clears totp_secret mid-verify-challenge.
    let (_, hv, _) = login_raw(&app, "default", "race@example.com", "RacePass123!", None).await;
    let chv = common::extract_cookie_value(&hv, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    sqlx::query("UPDATE users SET totp_secret = NULL, totp_last_step = NULL WHERE id = $1")
        .bind(user_id)
        .execute(&pool)
        .await
        .unwrap();
    let (cleared_st, cleared_hdrs, cleared_body) = login_totp_raw(
        &app,
        &code_for_step(secret1, current_step()),
        false,
        Some(&chv),
    )
    .await;
    assert_eq!(cleared_st, StatusCode::UNAUTHORIZED);
    assert_eq!(cleared_body["code"], "totp_challenge_expired");
    assert_cookie_cleared(&cleared_hdrs, TOTP_CHALLENGE_COOKIE_NAME);

    // 5. Password changed mid-challenge.
    let new_secret = generate_secret_base32();
    sqlx::query("UPDATE users SET totp_secret = $1 WHERE id = $2")
        .bind(state.cipher.encrypt(&new_secret).unwrap())
        .bind(user_id)
        .execute(&pool)
        .await
        .unwrap();
    let (_, hp, _) = login_raw(&app, "default", "race@example.com", "RacePass123!", None).await;
    let chp = common::extract_cookie_value(&hp, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    let new_hash = kinet_api::auth::password::hash_password("RaceNewPass123!").unwrap();
    sqlx::query("UPDATE user_credentials SET password_hash = $1 WHERE user_id = $2")
        .bind(new_hash)
        .bind(user_id)
        .execute(&pool)
        .await
        .unwrap();
    let (pw_st, pw_hdrs, pw_body) = login_totp_raw(
        &app,
        &code_for_step(&new_secret, current_step()),
        false,
        Some(&chp),
    )
    .await;
    assert_eq!(pw_st, StatusCode::UNAUTHORIZED);
    assert_eq!(pw_body["code"], "totp_challenge_expired");
    assert_cookie_cleared(&pw_hdrs, TOTP_CHALLENGE_COOKIE_NAME);
}

#[sqlx::test(migrations = "./migrations")]
async fn startup_key_rotation_reencrypts_totp_secret(pool: sqlx::PgPool) {
    let key_a = URL_SAFE_NO_PAD.encode([0x11_u8; 32]);
    let key_b = URL_SAFE_NO_PAD.encode([0x22_u8; 32]);
    let missing = Path::new("nonexistent-test-secret-key-file");
    let cipher_a = SecretCipher::from_config(Some(&key_a), missing, &[]).unwrap();
    let cipher_b_with_fallback =
        SecretCipher::from_config(Some(&key_b), missing, std::slice::from_ref(&key_a)).unwrap();
    let cipher_b_only = SecretCipher::from_config(Some(&key_b), missing, &[]).unwrap();

    let secret = generate_secret_base32();
    let user_id = common::create_local_user(
        &pool,
        "rotate@example.com",
        "Rotate User",
        "RotatePass123!",
        Role::Operator,
        true,
    )
    .await;
    let encrypted_a = cipher_a.encrypt(&secret).unwrap();
    sqlx::query("UPDATE users SET totp_enabled = TRUE, totp_secret = $1 WHERE id = $2")
        .bind(&encrypted_a)
        .bind(user_id)
        .execute(&pool)
        .await
        .unwrap();

    let rotated = rotate_totp_secrets(&pool, &cipher_b_with_fallback)
        .await
        .expect("rotate totp secrets");
    assert_eq!(rotated, 1);

    let rotated_again = rotate_totp_secrets(&pool, &cipher_b_with_fallback)
        .await
        .expect("second rotation is idempotent");
    assert_eq!(rotated_again, 0);

    let stored_after: String = sqlx::query_scalar("SELECT totp_secret FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_ne!(stored_after, encrypted_a);
    assert_eq!(cipher_b_only.decrypt(&stored_after).unwrap(), secret);

    let cfg = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    let (app, _) = common::test_app_with_services(
        pool,
        cfg,
        Arc::new(common::MockEmailSender::new()),
        Arc::new(common::MockCaptchaVerifier::new()),
        Arc::new(cipher_b_only),
    );
    let (st, hdrs, body) = login_raw(
        &app,
        "default",
        "rotate@example.com",
        "RotatePass123!",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["mode"], "verify");
    let ch = common::extract_cookie_value(&hdrs, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    let (ok_st, _, _) = login_totp_raw(
        &app,
        &code_for_step(&secret, current_step()),
        false,
        Some(&ch),
    )
    .await;
    assert_eq!(ok_st, StatusCode::OK);
}

async fn wait_for_blocked_lock(pool: &sqlx::PgPool) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let blocked: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1
                 FROM pg_locks l
                 JOIN pg_stat_activity a ON a.pid = l.pid
                 WHERE a.datname = current_database()
                   AND NOT l.granted
             )",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        if blocked {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for login() to block on FOR UPDATE OF u"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn login_rechecks_mfa_and_device_epoch_under_row_lock(pool: sqlx::PgPool) {
    let (app, _state) = common::test_app(pool.clone());
    let user_id = common::create_local_user(
        &pool,
        "toctou@example.com",
        "Toctou User",
        "ToctouPass123!",
        Role::Operator,
        true,
    )
    .await;

    // 1. Enabling totp_enabled while login() waits for FOR UPDATE OF u must return a challenge, not a session.
    let mut blocker_tx = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(user_id)
        .fetch_one(&mut *blocker_tx)
        .await
        .unwrap();

    let app_clone = app.clone();
    let login_task = tokio::spawn(async move {
        login_raw(
            &app_clone,
            "default",
            "toctou@example.com",
            "ToctouPass123!",
            None,
        )
        .await
    });
    wait_for_blocked_lock(&pool).await;

    sqlx::query("UPDATE users SET totp_enabled = TRUE WHERE id = $1")
        .bind(user_id)
        .execute(&mut *blocker_tx)
        .await
        .unwrap();
    blocker_tx.commit().await.unwrap();

    let (st1, hdrs1, body1) = login_task.await.unwrap();
    assert_eq!(st1, StatusCode::OK, "expected challenge, got: {body1}");
    assert_eq!(body1["totp_required"], true);
    assert_eq!(body1["mode"], "enroll");
    assert!(body1.get("access_token").is_none());
    assert!(find_set_cookie(&hdrs1, "kinet_refresh").is_none());

    // Complete enrollment with remember_device = true to obtain a valid device cookie.
    let secret = body1["secret"].as_str().unwrap().to_string();
    let ch1 = common::extract_cookie_value(&hdrs1, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    let (en_st, en_hdrs, _) = login_totp_raw(
        &app,
        &code_for_step(&secret, current_step()),
        true,
        Some(&ch1),
    )
    .await;
    assert_eq!(en_st, StatusCode::OK);
    let device_cookie = common::extract_cookie_value(&en_hdrs, TOTP_DEVICE_COOKIE_NAME).unwrap();

    // 2. Clearing totp_secret and bumping totp_device_epoch (reset-totp) while remembered-device
    //    login() waits for FOR UPDATE OF u must return an enroll challenge, not bypass MFA.
    let mut blocker_tx2 = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(user_id)
        .fetch_one(&mut *blocker_tx2)
        .await
        .unwrap();

    let app_clone2 = app.clone();
    let cookie_header = format!("{TOTP_DEVICE_COOKIE_NAME}={device_cookie}");
    let login_task2 = tokio::spawn(async move {
        login_raw(
            &app_clone2,
            "default",
            "toctou@example.com",
            "ToctouPass123!",
            Some(&cookie_header),
        )
        .await
    });
    wait_for_blocked_lock(&pool).await;

    sqlx::query(
        "UPDATE users
         SET totp_secret = NULL,
             totp_last_step = NULL,
             totp_device_epoch = totp_device_epoch + 1
         WHERE id = $1",
    )
    .bind(user_id)
    .execute(&mut *blocker_tx2)
    .await
    .unwrap();
    blocker_tx2.commit().await.unwrap();

    let (st2, hdrs2, body2) = login_task2.await.unwrap();
    assert_eq!(
        st2,
        StatusCode::OK,
        "expected enroll challenge, got: {body2}"
    );
    assert_eq!(body2["totp_required"], true);
    assert_eq!(body2["mode"], "enroll");
    assert!(body2.get("access_token").is_none());
    assert!(find_set_cookie(&hdrs2, "kinet_refresh").is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn self_service_profile_totp_enable_disable_and_impersonation_guard(pool: sqlx::PgPool) {
    let (app, _state) = common::test_app(pool.clone());
    let tenant_id = create_tenant(&pool, "selfco", true, false).await;
    let user_id = common::create_tenant_user(
        &pool,
        tenant_id,
        "self@selfco.example",
        "Self User",
        "SelfPass123!",
        Role::Operator,
        true,
    )
    .await;
    common::create_tenant_user(
        &pool,
        DEFAULT_TENANT_ID,
        "sa-self@platform.example",
        "Super Self",
        "SuperPass123!",
        Role::SuperAdmin,
        true,
    )
    .await;

    let session = common::Session::login(&app, "selfco", "self@selfco.example", "SelfPass123!")
        .await
        .expect("initial login");

    // 1. Wrong current password -> 400 and records a login failure.
    let (bad_st, bad_body) = session
        .call(
            &app,
            Method::PATCH,
            "/api/v1/auth/me/totp",
            Some(json!({ "enabled": true, "current_password": "WrongPassword123!" })),
        )
        .await;
    assert_eq!(bad_st, StatusCode::BAD_REQUEST, "body: {bad_body}");
    assert_eq!(bad_body["message"], "current password is incorrect");
    let failed_count: i32 = sqlx::query_scalar(
        "SELECT failed_count FROM login_attempts WHERE scope = 'account' AND scope_key = $1",
    )
    .bind(account_scope_key("selfco", "self@selfco.example"))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(failed_count, 1);

    // 2. Valid password enables MFA without revoking the active session and clears failures.
    let (en_st, en_body) = session
        .call(
            &app,
            Method::PATCH,
            "/api/v1/auth/me/totp",
            Some(json!({ "enabled": true, "current_password": "SelfPass123!" })),
        )
        .await;
    assert_eq!(en_st, StatusCode::OK, "enable: {en_body}");
    assert_eq!(en_body["totp_enabled"], true);
    assert_eq!(en_body["totp_enrolled"], false);
    assert_eq!(en_body["totp_required_by_tenant"], false);
    assert_no_secret_fields(&en_body);

    let remaining_failures: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM login_attempts WHERE scope = 'account' AND scope_key = $1",
    )
    .bind(account_scope_key("selfco", "self@selfco.example"))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(remaining_failures, 0);

    let (me_st, me_body) = session
        .call(&app, Method::GET, "/api/v1/auth/me", None)
        .await;
    assert_eq!(me_st, StatusCode::OK);
    assert_eq!(me_body["totp_enabled"], true);
    assert_eq!(me_body["totp_enrolled"], false);

    // 3. Enroll with remember_device = true and confirm enabling again preserves secret.
    let (l_st, l_hdrs, l_body) =
        login_raw(&app, "selfco", "self@selfco.example", "SelfPass123!", None).await;
    assert_eq!(l_st, StatusCode::OK);
    assert_eq!(l_body["mode"], "enroll");
    let secret = l_body["secret"].as_str().unwrap().to_string();
    let ch = common::extract_cookie_value(&l_hdrs, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    let (v_st, v_hdrs, v_body) = login_totp_raw(
        &app,
        &code_for_step(&secret, current_step()),
        true,
        Some(&ch),
    )
    .await;
    assert_eq!(v_st, StatusCode::OK, "enroll complete: {v_body}");
    let device_cookie = common::extract_cookie_value(&v_hdrs, TOTP_DEVICE_COOKIE_NAME).unwrap();
    let enrolled_bearer = format!("Bearer {}", v_body["access_token"].as_str().unwrap());

    let secret_before: String = sqlx::query_scalar("SELECT totp_secret FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    let (keep_st, keep_body) = common::call(
        &app,
        Method::PATCH,
        "/api/v1/auth/me/totp",
        Some(json!({ "enabled": true, "current_password": "SelfPass123!" })),
        &enrolled_bearer,
    )
    .await;
    assert_eq!(keep_st, StatusCode::OK);
    assert_eq!(keep_body["totp_enabled"], true);
    assert_eq!(keep_body["totp_enrolled"], true);
    let secret_after: String = sqlx::query_scalar("SELECT totp_secret FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(secret_after, secret_before);

    let epoch_before: i64 = sqlx::query_scalar("SELECT totp_device_epoch FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(&pool)
        .await
        .unwrap();

    // 4. Disabling clears secret & last_step, bumps epoch, clears device cookie, keeps session.
    let dis_resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/auth/me/totp",
        Some(json!({ "enabled": false, "current_password": "SelfPass123!" })),
        Some(&enrolled_bearer),
        Some(&format!("{TOTP_DEVICE_COOKIE_NAME}={device_cookie}")),
    )
    .await;
    let (dis_st, dis_hdrs, dis_body) = common::read_response_json(dis_resp).await;
    assert_eq!(dis_st, StatusCode::OK, "disable: {dis_body}");
    assert_eq!(dis_body["totp_enabled"], false);
    assert_eq!(dis_body["totp_enrolled"], false);
    assert_no_secret_fields(&dis_body);
    assert_cookie_cleared(&dis_hdrs, TOTP_DEVICE_COOKIE_NAME);

    let (db_enabled, db_secret, db_last_step, db_epoch): (bool, Option<String>, Option<i64>, i64) =
        sqlx::query_as(
            "SELECT totp_enabled, totp_secret, totp_last_step, totp_device_epoch
             FROM users WHERE id = $1",
        )
        .bind(user_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!db_enabled);
    assert!(db_secret.is_none());
    assert!(db_last_step.is_none());
    assert_eq!(db_epoch, epoch_before + 1);

    let (still_st, _) =
        common::call(&app, Method::GET, "/api/v1/auth/me", None, &enrolled_bearer).await;
    assert_eq!(still_st, StatusCode::OK);

    // Re-enabling MFA must not allow the old remembered-device cookie to skip enrollment.
    let (re_st, _) = common::call(
        &app,
        Method::PATCH,
        "/api/v1/auth/me/totp",
        Some(json!({ "enabled": true, "current_password": "SelfPass123!" })),
        &enrolled_bearer,
    )
    .await;
    assert_eq!(re_st, StatusCode::OK);
    let (after_re_st, _, after_re_body) = login_raw(
        &app,
        "selfco",
        "self@selfco.example",
        "SelfPass123!",
        Some(&format!("{TOTP_DEVICE_COOKIE_NAME}={device_cookie}")),
    )
    .await;
    assert_eq!(after_re_st, StatusCode::OK);
    assert_eq!(after_re_body["totp_required"], true);
    assert_eq!(after_re_body["mode"], "enroll");

    // 5. Impersonated sessions are rejected with 403 Forbidden.
    let mut sa = common::Session::login(&app, "", "sa-self@platform.example", "SuperPass123!")
        .await
        .expect("super admin login");
    let imp_st = sa
        .change(&app, "impersonate", Some(json!({ "user_id": user_id })))
        .await;
    assert_eq!(imp_st, StatusCode::OK);
    let (imp_totp_st, _) = sa
        .call(
            &app,
            Method::PATCH,
            "/api/v1/auth/me/totp",
            Some(json!({ "enabled": false, "current_password": "SelfPass123!" })),
        )
        .await;
    assert_eq!(imp_totp_st, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn tenant_mfa_enforcement_from_tenant_admin_and_super_admin(pool: sqlx::PgPool) {
    let (app, _state) = common::test_app(pool.clone());
    let tenant_id = create_tenant(&pool, "enforceco", true, false).await;
    common::create_tenant_user(
        &pool,
        tenant_id,
        "admin@enforceco.example",
        "Tenant Admin",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    common::create_tenant_user(
        &pool,
        tenant_id,
        "op@enforceco.example",
        "Tenant Operator",
        "OperatorPass123!",
        Role::Operator,
        true,
    )
    .await;
    common::create_tenant_user(
        &pool,
        DEFAULT_TENANT_ID,
        "sa-enforce@platform.example",
        "Root Admin",
        "RootPass123!",
        Role::SuperAdmin,
        true,
    )
    .await;

    let admin_session = common::Session::login(
        &app,
        "enforceco",
        "admin@enforceco.example",
        "AdminPass123!",
    )
    .await
    .expect("admin login");
    let op_session = common::Session::login(
        &app,
        "enforceco",
        "op@enforceco.example",
        "OperatorPass123!",
    )
    .await
    .expect("op login");

    // Initial settings show require_mfa = false.
    let (get_st, get_body) = admin_session
        .call(&app, Method::GET, "/api/v1/tenant/settings", None)
        .await;
    assert_eq!(get_st, StatusCode::OK, "get settings: {get_body}");
    assert_eq!(get_body["require_mfa"], false);
    assert!(get_body["updated_at"].is_string());

    // Empty PATCH returns 400.
    let (empty_st, _) = admin_session
        .call(
            &app,
            Method::PATCH,
            "/api/v1/tenant/settings",
            Some(json!({})),
        )
        .await;
    assert_eq!(empty_st, StatusCode::BAD_REQUEST);

    // Tenant admin enables require_mfa; active sessions remain valid.
    let (patch_st, patch_body) = admin_session
        .call(
            &app,
            Method::PATCH,
            "/api/v1/tenant/settings",
            Some(json!({ "require_mfa": true })),
        )
        .await;
    assert_eq!(patch_st, StatusCode::OK, "patch settings: {patch_body}");
    assert_eq!(patch_body["require_mfa"], true);

    let (op_me_st, op_me_body) = op_session
        .call(&app, Method::GET, "/api/v1/auth/me", None)
        .await;
    assert_eq!(op_me_st, StatusCode::OK);
    assert_eq!(op_me_body["totp_required_by_tenant"], true);
    assert_eq!(op_me_body["totp_enrolled"], false);

    // Self-disable is rejected with 409 while tenant requires MFA.
    let (dis_st, dis_body) = op_session
        .call(
            &app,
            Method::PATCH,
            "/api/v1/auth/me/totp",
            Some(json!({ "enabled": false, "current_password": "OperatorPass123!" })),
        )
        .await;
    assert_eq!(dis_st, StatusCode::CONFLICT, "conflict: {dis_body}");

    // Next login prompts enroll challenge.
    let (login_st, _, login_body) = login_raw(
        &app,
        "enforceco",
        "op@enforceco.example",
        "OperatorPass123!",
        None,
    )
    .await;
    assert_eq!(login_st, StatusCode::OK);
    assert_eq!(login_body["totp_required"], true);
    assert_eq!(login_body["mode"], "enroll");

    // Super admin sees require_mfa on platform tenant endpoints, can toggle it without revoking sessions.
    let mut sa_session =
        common::Session::login(&app, "", "sa-enforce@platform.example", "RootPass123!")
            .await
            .expect("super admin login");
    let (t_list_st, t_list_body) = sa_session
        .call(
            &app,
            Method::GET,
            "/api/v1/platform/tenants?q=require_mfa:eq:true",
            None,
        )
        .await;
    assert_eq!(t_list_st, StatusCode::OK, "list tenants: {t_list_body}");
    assert_eq!(t_list_body["total"], 1);
    assert_eq!(t_list_body["items"][0]["id"], tenant_id.to_string());
    assert_eq!(t_list_body["items"][0]["require_mfa"], true);

    let (t_off_st, t_off_body) = sa_session
        .call(
            &app,
            Method::PATCH,
            &format!("/api/v1/platform/tenants/{tenant_id}"),
            Some(json!({ "require_mfa": false })),
        )
        .await;
    assert_eq!(t_off_st, StatusCode::OK, "platform off: {t_off_body}");
    assert_eq!(t_off_body["require_mfa"], false);

    let (op_me2_st, op_me2_body) = op_session
        .call(&app, Method::GET, "/api/v1/auth/me", None)
        .await;
    assert_eq!(op_me2_st, StatusCode::OK);
    assert_eq!(op_me2_body["totp_required_by_tenant"], false);

    let (t_on_st, t_on_body) = sa_session
        .call(
            &app,
            Method::PATCH,
            &format!("/api/v1/platform/tenants/{tenant_id}"),
            Some(json!({ "require_mfa": true })),
        )
        .await;
    assert_eq!(t_on_st, StatusCode::OK, "platform on: {t_on_body}");
    assert_eq!(t_on_body["require_mfa"], true);

    // Super admin browsing the enforced tenant remains independent of tenant MFA enforcement.
    assert_eq!(
        sa_session
            .change(&app, "tenant", Some(json!({ "tenant_id": tenant_id })))
            .await,
        StatusCode::OK
    );
    let (sa_me_st, sa_me_body) = sa_session
        .call(&app, Method::GET, "/api/v1/auth/me", None)
        .await;
    assert_eq!(sa_me_st, StatusCode::OK);
    assert_eq!(sa_me_body["totp_required_by_tenant"], false);

    let (sa_en_st, sa_en_body) = sa_session
        .call(
            &app,
            Method::PATCH,
            "/api/v1/auth/me/totp",
            Some(json!({ "enabled": true, "current_password": "RootPass123!" })),
        )
        .await;
    assert_eq!(sa_en_st, StatusCode::OK, "sa enable: {sa_en_body}");
    assert_eq!(sa_en_body["totp_enabled"], true);

    let (sa_dis_st, sa_dis_body) = sa_session
        .call(
            &app,
            Method::PATCH,
            "/api/v1/auth/me/totp",
            Some(json!({ "enabled": false, "current_password": "RootPass123!" })),
        )
        .await;
    assert_eq!(sa_dis_st, StatusCode::OK, "sa disable: {sa_dis_body}");
    assert_eq!(sa_dis_body["totp_enabled"], false);
}

#[sqlx::test(migrations = "./migrations")]
async fn admin_user_mfa_toggle_and_reset_totp(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let tenant_id = create_tenant(&pool, "adminmfa", true, false).await;
    let admin_id = common::create_tenant_user(
        &pool,
        tenant_id,
        "admin@adminmfa.example",
        "Admin",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let op1_id = common::create_tenant_user(
        &pool,
        tenant_id,
        "op1@adminmfa.example",
        "Op One",
        "OpOnePass123!",
        Role::Operator,
        true,
    )
    .await;
    let op2_id = common::create_tenant_user(
        &pool,
        tenant_id,
        "op2@adminmfa.example",
        "Op Two",
        "OpTwoPass123!",
        Role::Operator,
        true,
    )
    .await;
    let admin_auth = format!(
        "Bearer {}",
        state
            .jwt
            .issue_access_token(admin_id, Role::Admin, tenant_id)
            .unwrap()
    );

    // Enroll op1 with a remembered device cookie and active session.
    sqlx::query("UPDATE users SET totp_enabled = TRUE WHERE id = $1")
        .bind(op1_id)
        .execute(&pool)
        .await
        .unwrap();
    let (l1_st, l1_hdrs, l1_body) = login_raw(
        &app,
        "adminmfa",
        "op1@adminmfa.example",
        "OpOnePass123!",
        None,
    )
    .await;
    assert_eq!(l1_st, StatusCode::OK);
    let secret1 = l1_body["secret"].as_str().unwrap().to_string();
    let ch1 = common::extract_cookie_value(&l1_hdrs, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    let (en1_st, en1_hdrs, en1_body) = login_totp_raw(
        &app,
        &code_for_step(&secret1, current_step()),
        true,
        Some(&ch1),
    )
    .await;
    assert_eq!(en1_st, StatusCode::OK);
    let op1_device_1 = common::extract_cookie_value(&en1_hdrs, TOTP_DEVICE_COOKIE_NAME).unwrap();
    let op1_refresh_1 = common::extract_cookie_value(&en1_hdrs, "kinet_refresh").unwrap();
    let op1_bearer_1 = format!("Bearer {}", en1_body["access_token"].as_str().unwrap());

    let op2_session =
        common::Session::login(&app, "adminmfa", "op2@adminmfa.example", "OpTwoPass123!")
            .await
            .expect("op2 login");

    // 1. List users with filter and sort on totp_enrolled / totp_enabled.
    let (filter_st, filter_body) = common::call(
        &app,
        Method::GET,
        "/api/v1/users?q=totp_enrolled:eq:true",
        None,
        &admin_auth,
    )
    .await;
    assert_eq!(filter_st, StatusCode::OK, "filter: {filter_body}");
    assert_eq!(filter_body["total"], 1);
    assert_eq!(filter_body["items"][0]["id"], op1_id.to_string());
    assert_eq!(filter_body["items"][0]["totp_enabled"], true);
    assert_eq!(filter_body["items"][0]["totp_enrolled"], true);
    assert_no_secret_fields(&filter_body["items"][0]);

    let (sort_st, sort_body) = common::call(
        &app,
        Method::GET,
        "/api/v1/users?s=-totp_enabled,email",
        None,
        &admin_auth,
    )
    .await;
    assert_eq!(sort_st, StatusCode::OK, "sort: {sort_body}");
    assert_eq!(sort_body["total"], 3);
    assert_eq!(sort_body["items"][0]["id"], op1_id.to_string());

    // 2. Enabling MFA for op2 leaves active session valid and prompts enroll on next login.
    let (on_st, on_body) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{op2_id}"),
        Some(json!({ "totp_enabled": true })),
        &admin_auth,
    )
    .await;
    assert_eq!(on_st, StatusCode::OK, "enable op2: {on_body}");
    assert_eq!(on_body["totp_enabled"], true);
    assert_eq!(on_body["totp_enrolled"], false);
    assert_no_secret_fields(&on_body);

    let (op2_me_st, _) = op2_session
        .call(&app, Method::GET, "/api/v1/auth/me", None)
        .await;
    assert_eq!(op2_me_st, StatusCode::OK);
    let (op2_login_st, _, op2_login_body) = login_raw(
        &app,
        "adminmfa",
        "op2@adminmfa.example",
        "OpTwoPass123!",
        None,
    )
    .await;
    assert_eq!(op2_login_st, StatusCode::OK);
    assert_eq!(op2_login_body["totp_required"], true);
    assert_eq!(op2_login_body["mode"], "enroll");

    // 3. Setting totp_enabled: true on already-enrolled op1 preserves secret.
    let (op1_secret_before, op1_epoch_before): (String, i64) =
        sqlx::query_as("SELECT totp_secret, totp_device_epoch FROM users WHERE id = $1")
            .bind(op1_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let (keep_st, keep_body) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{op1_id}"),
        Some(json!({ "totp_enabled": true })),
        &admin_auth,
    )
    .await;
    assert_eq!(keep_st, StatusCode::OK);
    assert_eq!(keep_body["totp_enrolled"], true);
    let (op1_secret_after, op1_epoch_after): (String, i64) =
        sqlx::query_as("SELECT totp_secret, totp_device_epoch FROM users WHERE id = $1")
            .bind(op1_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(op1_secret_after, op1_secret_before);
    assert_eq!(op1_epoch_after, op1_epoch_before);

    // 4. Turning totp_enabled: false while tenant requires MFA returns 409 Conflict.
    let (req_on_st, _) = common::call(
        &app,
        Method::PATCH,
        "/api/v1/tenant/settings",
        Some(json!({ "require_mfa": true })),
        &admin_auth,
    )
    .await;
    assert_eq!(req_on_st, StatusCode::OK);

    let (conf_st, conf_body) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{op1_id}"),
        Some(json!({ "totp_enabled": false })),
        &admin_auth,
    )
    .await;
    assert_eq!(conf_st, StatusCode::CONFLICT, "conflict: {conf_body}");

    // 5. With require_mfa = false, turning totp_enabled: false clears secret, bumps epoch, keeps sessions.
    let (req_off_st, _) = common::call(
        &app,
        Method::PATCH,
        "/api/v1/tenant/settings",
        Some(json!({ "require_mfa": false })),
        &admin_auth,
    )
    .await;
    assert_eq!(req_off_st, StatusCode::OK);

    let (off_st, off_body) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{op1_id}"),
        Some(json!({ "totp_enabled": false })),
        &admin_auth,
    )
    .await;
    assert_eq!(off_st, StatusCode::OK, "disable op1: {off_body}");
    assert_eq!(off_body["totp_enabled"], false);
    assert_eq!(off_body["totp_enrolled"], false);

    let (db_en, db_sec, db_last, db_ep): (bool, Option<String>, Option<i64>, i64) = sqlx::query_as(
        "SELECT totp_enabled, totp_secret, totp_last_step, totp_device_epoch
         FROM users WHERE id = $1",
    )
    .bind(op1_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!db_en);
    assert!(db_sec.is_none());
    assert!(db_last.is_none());
    assert_eq!(db_ep, op1_epoch_before + 1);

    let (still_me_st, _) =
        common::call(&app, Method::GET, "/api/v1/auth/me", None, &op1_bearer_1).await;
    assert_eq!(still_me_st, StatusCode::OK);
    let still_ref = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={op1_refresh_1}")),
    )
    .await;
    assert_eq!(still_ref.status(), StatusCode::OK);

    // 6. Re-enable & enroll op1, then POST /api/v1/users/{id}/reset-totp:
    //    preserves totp_enabled, clears secret/last_step, invalidates device, revokes ALL sessions.
    let (reen_st, _) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{op1_id}"),
        Some(json!({ "totp_enabled": true })),
        &admin_auth,
    )
    .await;
    assert_eq!(reen_st, StatusCode::OK);

    // Old device cookie cannot bypass MFA after admin disabled it earlier.
    let (l2_st, l2_hdrs, l2_body) = login_raw(
        &app,
        "adminmfa",
        "op1@adminmfa.example",
        "OpOnePass123!",
        Some(&format!("{TOTP_DEVICE_COOKIE_NAME}={op1_device_1}")),
    )
    .await;
    assert_eq!(l2_st, StatusCode::OK);
    assert_eq!(l2_body["totp_required"], true);
    assert_eq!(l2_body["mode"], "enroll");
    let secret2 = l2_body["secret"].as_str().unwrap().to_string();
    let ch2 = common::extract_cookie_value(&l2_hdrs, TOTP_CHALLENGE_COOKIE_NAME).unwrap();
    let (en2_st, en2_hdrs, en2_body) = login_totp_raw(
        &app,
        &code_for_step(&secret2, current_step()),
        true,
        Some(&ch2),
    )
    .await;
    assert_eq!(en2_st, StatusCode::OK);
    let op1_device_2 = common::extract_cookie_value(&en2_hdrs, TOTP_DEVICE_COOKIE_NAME).unwrap();
    let op1_refresh_2 = common::extract_cookie_value(&en2_hdrs, "kinet_refresh").unwrap();
    let op1_bearer_2 = format!("Bearer {}", en2_body["access_token"].as_str().unwrap());

    let (rst_st, rst_body) = common::call(
        &app,
        Method::POST,
        &format!("/api/v1/users/{op1_id}/reset-totp"),
        None,
        &admin_auth,
    )
    .await;
    assert_eq!(rst_st, StatusCode::OK, "reset-totp: {rst_body}");
    assert_eq!(rst_body["totp_enabled"], true);
    assert_eq!(rst_body["totp_enrolled"], false);
    assert_no_secret_fields(&rst_body);

    let (r_en, r_sec, r_last): (bool, Option<String>, Option<i64>) =
        sqlx::query_as("SELECT totp_enabled, totp_secret, totp_last_step FROM users WHERE id = $1")
            .bind(op1_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(r_en);
    assert!(r_sec.is_none());
    assert!(r_last.is_none());

    // Active access and refresh tokens are revoked immediately.
    let (rev_me_st, _) =
        common::call(&app, Method::GET, "/api/v1/auth/me", None, &op1_bearer_2).await;
    assert_eq!(rev_me_st, StatusCode::UNAUTHORIZED);
    let rev_ref = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={op1_refresh_2}")),
    )
    .await;
    assert_eq!(rev_ref.status(), StatusCode::UNAUTHORIZED);

    // Remembered device is invalidated and next login prompts enroll.
    let (l3_st, _, l3_body) = login_raw(
        &app,
        "adminmfa",
        "op1@adminmfa.example",
        "OpOnePass123!",
        Some(&format!("{TOTP_DEVICE_COOKIE_NAME}={op1_device_2}")),
    )
    .await;
    assert_eq!(l3_st, StatusCode::OK);
    assert_eq!(l3_body["totp_required"], true);
    assert_eq!(l3_body["mode"], "enroll");
}

#[sqlx::test(migrations = "./migrations")]
async fn update_my_totp_waits_for_concurrent_tenant_mfa_enforcement(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let tenant_id = create_tenant(&pool, "raceco", true, false).await;
    let user_id = common::create_tenant_user(
        &pool,
        tenant_id,
        "user@raceco.example",
        "Race Member",
        "RaceMemberPass123!",
        Role::Operator,
        true,
    )
    .await;
    let secret = generate_secret_base32();
    sqlx::query("UPDATE users SET totp_enabled = TRUE, totp_secret = $1 WHERE id = $2")
        .bind(state.cipher.encrypt(&secret).unwrap())
        .bind(user_id)
        .execute(&pool)
        .await
        .unwrap();
    let user_auth = format!(
        "Bearer {}",
        state
            .jwt
            .issue_access_token(user_id, Role::Operator, tenant_id)
            .unwrap()
    );

    // Hold a row-level update lock on the tenant setting require_mfa = TRUE, then try to disable
    // self MFA concurrently. `update_my_totp` must block on `tenants FOR SHARE` and return 409
    // once enforcement commits, leaving `totp_secret` intact.
    let mut blocker_tx = pool.begin().await.unwrap();
    sqlx::query("UPDATE tenants SET require_mfa = TRUE WHERE id = $1")
        .bind(tenant_id)
        .execute(&mut *blocker_tx)
        .await
        .unwrap();

    let app_clone = app.clone();
    let disable_task = tokio::spawn(async move {
        common::call(
            &app_clone,
            Method::PATCH,
            "/api/v1/auth/me/totp",
            Some(json!({ "enabled": false, "current_password": "RaceMemberPass123!" })),
            &user_auth,
        )
        .await
    });
    wait_for_blocked_lock(&pool).await;
    blocker_tx.commit().await.unwrap();

    let (status, body) = disable_task.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "expected 409, got: {body}");

    let (still_enabled, still_secret): (bool, Option<String>) =
        sqlx::query_as("SELECT totp_enabled, totp_secret FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(still_enabled);
    assert!(still_secret.is_some());
}

#[sqlx::test(migrations = "./migrations")]
async fn enroll_challenge_rejected_after_mfa_disable_reset_or_tenant_policy_relax(
    pool: sqlx::PgPool,
) {
    let (app, state) = common::test_app(pool.clone());
    let tenant_id = create_tenant(&pool, "enrollguard", true, false).await;
    let admin_id = common::create_tenant_user(
        &pool,
        tenant_id,
        "admin@enrollguard.example",
        "Guard Admin",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let user_id = common::create_tenant_user(
        &pool,
        tenant_id,
        "user@enrollguard.example",
        "Guard User",
        "UserPass123!",
        Role::Operator,
        true,
    )
    .await;
    let admin_auth = format!(
        "Bearer {}",
        state
            .jwt
            .issue_access_token(admin_id, Role::Admin, tenant_id)
            .unwrap()
    );
    let user_session = common::Session::login(
        &app,
        "enrollguard",
        "user@enrollguard.example",
        "UserPass123!",
    )
    .await
    .expect("initial user session");

    // 1. Admin disables MFA mid-enroll-challenge via PATCH /api/v1/users/{id}.
    let (en_st, _) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{user_id}"),
        Some(json!({ "totp_enabled": true })),
        &admin_auth,
    )
    .await;
    assert_eq!(en_st, StatusCode::OK);

    let (l1_st, l1_hdrs, l1_body) = login_raw(
        &app,
        "enrollguard",
        "user@enrollguard.example",
        "UserPass123!",
        None,
    )
    .await;
    assert_eq!(l1_st, StatusCode::OK, "login 1: {l1_body}");
    assert_eq!(l1_body["mode"], "enroll");
    let secret1 = l1_body["secret"].as_str().unwrap().to_string();
    let ch1 = common::extract_cookie_value(&l1_hdrs, TOTP_CHALLENGE_COOKIE_NAME).unwrap();

    let (dis1_st, _) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{user_id}"),
        Some(json!({ "totp_enabled": false })),
        &admin_auth,
    )
    .await;
    assert_eq!(dis1_st, StatusCode::OK);

    let (v1_st, v1_hdrs, v1_body) = login_totp_raw(
        &app,
        &code_for_step(&secret1, current_step()),
        false,
        Some(&ch1),
    )
    .await;
    assert_eq!(v1_st, StatusCode::UNAUTHORIZED, "verify 1: {v1_body}");
    assert_eq!(v1_body["code"], "totp_challenge_expired");
    assert_cookie_cleared(&v1_hdrs, TOTP_CHALLENGE_COOKIE_NAME);
    let (db_en1, db_sec1): (bool, Option<String>) =
        sqlx::query_as("SELECT totp_enabled, totp_secret FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!db_en1);
    assert!(db_sec1.is_none());

    // 2. User disables MFA in another session mid-enroll-challenge via PATCH /api/v1/auth/me/totp.
    let (en2_st, _) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{user_id}"),
        Some(json!({ "totp_enabled": true })),
        &admin_auth,
    )
    .await;
    assert_eq!(en2_st, StatusCode::OK);

    let (l2_st, l2_hdrs, l2_body) = login_raw(
        &app,
        "enrollguard",
        "user@enrollguard.example",
        "UserPass123!",
        None,
    )
    .await;
    assert_eq!(l2_st, StatusCode::OK, "login 2: {l2_body}");
    assert_eq!(l2_body["mode"], "enroll");
    let secret2 = l2_body["secret"].as_str().unwrap().to_string();
    let ch2 = common::extract_cookie_value(&l2_hdrs, TOTP_CHALLENGE_COOKIE_NAME).unwrap();

    let (dis2_st, dis2_body) = user_session
        .call(
            &app,
            Method::PATCH,
            "/api/v1/auth/me/totp",
            Some(json!({ "enabled": false, "current_password": "UserPass123!" })),
        )
        .await;
    assert_eq!(dis2_st, StatusCode::OK, "self disable: {dis2_body}");

    let (v2_st, v2_hdrs, v2_body) = login_totp_raw(
        &app,
        &code_for_step(&secret2, current_step()),
        false,
        Some(&ch2),
    )
    .await;
    assert_eq!(v2_st, StatusCode::UNAUTHORIZED, "verify 2: {v2_body}");
    assert_eq!(v2_body["code"], "totp_challenge_expired");
    assert_cookie_cleared(&v2_hdrs, TOTP_CHALLENGE_COOKIE_NAME);
    let (db_en2, db_sec2): (bool, Option<String>) =
        sqlx::query_as("SELECT totp_enabled, totp_secret FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!db_en2);
    assert!(db_sec2.is_none());

    // 3. Admin runs POST /api/v1/users/{id}/reset-totp mid-enroll-challenge (totp_enabled stays true).
    let (en3_st, _) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{user_id}"),
        Some(json!({ "totp_enabled": true })),
        &admin_auth,
    )
    .await;
    assert_eq!(en3_st, StatusCode::OK);

    let (l3_st, l3_hdrs, l3_body) = login_raw(
        &app,
        "enrollguard",
        "user@enrollguard.example",
        "UserPass123!",
        None,
    )
    .await;
    assert_eq!(l3_st, StatusCode::OK, "login 3: {l3_body}");
    assert_eq!(l3_body["mode"], "enroll");
    let secret3 = l3_body["secret"].as_str().unwrap().to_string();
    let ch3 = common::extract_cookie_value(&l3_hdrs, TOTP_CHALLENGE_COOKIE_NAME).unwrap();

    let (rst_st, rst_body) = common::call(
        &app,
        Method::POST,
        &format!("/api/v1/users/{user_id}/reset-totp"),
        None,
        &admin_auth,
    )
    .await;
    assert_eq!(rst_st, StatusCode::OK, "reset-totp: {rst_body}");

    let (v3_st, v3_hdrs, v3_body) = login_totp_raw(
        &app,
        &code_for_step(&secret3, current_step()),
        false,
        Some(&ch3),
    )
    .await;
    assert_eq!(v3_st, StatusCode::UNAUTHORIZED, "verify 3: {v3_body}");
    assert_eq!(v3_body["code"], "totp_challenge_expired");
    assert_cookie_cleared(&v3_hdrs, TOTP_CHALLENGE_COOKIE_NAME);
    let (db_en3, db_sec3): (bool, Option<String>) =
        sqlx::query_as("SELECT totp_enabled, totp_secret FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(db_en3);
    assert!(db_sec3.is_none());

    // 4. Tenant disables require_mfa mid-enroll-challenge while user.totp_enabled is false
    //    (epoch is unchanged, exercising the totp_enabled || tenant_require_mfa guard directly).
    let (off_user_st, _) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{user_id}"),
        Some(json!({ "totp_enabled": false })),
        &admin_auth,
    )
    .await;
    assert_eq!(off_user_st, StatusCode::OK);
    let (req_on_st, _) = common::call(
        &app,
        Method::PATCH,
        "/api/v1/tenant/settings",
        Some(json!({ "require_mfa": true })),
        &admin_auth,
    )
    .await;
    assert_eq!(req_on_st, StatusCode::OK);

    let (l4_st, l4_hdrs, l4_body) = login_raw(
        &app,
        "enrollguard",
        "user@enrollguard.example",
        "UserPass123!",
        None,
    )
    .await;
    assert_eq!(l4_st, StatusCode::OK, "login 4: {l4_body}");
    assert_eq!(l4_body["mode"], "enroll");
    let secret4 = l4_body["secret"].as_str().unwrap().to_string();
    let ch4 = common::extract_cookie_value(&l4_hdrs, TOTP_CHALLENGE_COOKIE_NAME).unwrap();

    let (req_off_st, _) = common::call(
        &app,
        Method::PATCH,
        "/api/v1/tenant/settings",
        Some(json!({ "require_mfa": false })),
        &admin_auth,
    )
    .await;
    assert_eq!(req_off_st, StatusCode::OK);

    let (v4_st, v4_hdrs, v4_body) = login_totp_raw(
        &app,
        &code_for_step(&secret4, current_step()),
        false,
        Some(&ch4),
    )
    .await;
    assert_eq!(v4_st, StatusCode::UNAUTHORIZED, "verify 4: {v4_body}");
    assert_eq!(v4_body["code"], "totp_challenge_expired");
    assert_cookie_cleared(&v4_hdrs, TOTP_CHALLENGE_COOKIE_NAME);
    let (db_en4, db_sec4): (bool, Option<String>) =
        sqlx::query_as("SELECT totp_enabled, totp_secret FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!db_en4);
    assert!(db_sec4.is_none());
}
