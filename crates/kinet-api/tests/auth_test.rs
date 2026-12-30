mod common;

use std::collections::HashSet;

use axum::http::{Method, StatusCode};
use common::Session;
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use kinet_api::auth::jwt::JwtService;
use kinet_api::auth::{seed_admin, seed_operator, Role, DEFAULT_TENANT_ID};
use kinet_api::config::Config;
use rand::rngs::OsRng;
use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey, LineEnding};
use rsa::RsaPrivateKey;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
struct VerifiedClaims {
    sub: String,
    iss: String,
    aud: Vec<String>,
    kinet_role: String,
    iat: usize,
    exp: usize,
    jti: String,
}

#[sqlx::test(migrations = "./migrations")]
async fn login_issues_rs256_jwt_verifiable_by_jwks_and_rotates_refresh_cookie(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = seed_operator(&pool, "ops@example.com", "Ops Lead", "OpsPassword123!")
        .await
        .expect("seed operator should succeed");

    // 1. Login issues RS256 access_token + HttpOnly kinet_refresh cookie
    let login_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default", "email": "ops@example.com",
            "password": "OpsPassword123!"
        })),
        None,
        None,
    )
    .await;
    let (status, headers, login_body) = common::read_response_json(login_resp).await;
    assert_eq!(status, StatusCode::OK, "login body: {login_body}");
    assert_eq!(login_body["token_type"], "Bearer");
    assert_eq!(login_body["expires_in"], 900);
    assert_eq!(login_body["user"]["id"], ops_id.to_string());
    assert_eq!(login_body["user"]["email"], "ops@example.com");
    assert_eq!(login_body["user"]["display_name"], "Ops Lead");
    assert_eq!(login_body["user"]["role"], "operator");

    let access_token = login_body["access_token"]
        .as_str()
        .expect("missing access_token")
        .to_string();

    let set_cookies = common::extract_set_cookies(&headers);
    let raw_cookie_header = set_cookies
        .iter()
        .find(|c| c.starts_with("kinet_refresh="))
        .expect("expected Set-Cookie with kinet_refresh=");
    assert!(raw_cookie_header.contains("HttpOnly"));
    assert!(raw_cookie_header.contains("SameSite=Lax"));
    assert!(raw_cookie_header.contains("Path=/api/v1/auth"));
    assert!(!raw_cookie_header.contains("; Secure"));

    let refresh_cookie_1 = common::extract_cookie_value(&headers, "kinet_refresh")
        .expect("kinet_refresh value should exist");
    assert!(!refresh_cookie_1.is_empty());

    // 2. Fetch /.well-known/jwks.json and cryptographically verify JWT using JWK n/e
    let jwks_resp = common::send_request(
        &app,
        Method::GET,
        "/.well-known/jwks.json",
        None,
        None,
        None,
    )
    .await;
    let (jwks_status, _, jwks_body) = common::read_raw_json(jwks_resp).await;
    assert_eq!(jwks_status, StatusCode::OK);

    let jwt_header = decode_header(&access_token).expect("valid JWT header");
    assert_eq!(jwt_header.alg, Algorithm::RS256);
    let token_kid = jwt_header.kid.expect("JWT header must include kid");

    let keys = jwks_body["keys"].as_array().expect("jwks keys array");
    let matching_jwk = keys
        .iter()
        .find(|k| k["kid"].as_str() == Some(token_kid.as_str()))
        .expect("JWKS must contain key matching token kid");
    assert_eq!(matching_jwk["kty"], "RSA");
    assert_eq!(matching_jwk["use"], "sig");
    assert_eq!(matching_jwk["alg"], "RS256");

    let n = matching_jwk["n"].as_str().expect("JWK modulus n");
    let e = matching_jwk["e"].as_str().expect("JWK exponent e");
    assert!(!n.contains('=') && !n.contains('+') && !n.contains('/'));
    assert!(!e.contains('=') && !e.contains('+') && !e.contains('/'));

    let decoding_key = DecodingKey::from_rsa_components(n, e).expect("valid RSA components in JWK");
    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_issuer(&["kinet-api"]);
    validation.set_audience(&["kinet-api"]);
    let verified = decode::<VerifiedClaims>(&access_token, &decoding_key, &validation)
        .expect("JWT signature & kinet-api audience must verify using JWKS n/e");

    // Also verify PowerSync audience independently
    let mut ps_validation = Validation::new(Algorithm::RS256);
    ps_validation.set_issuer(&["kinet-api"]);
    ps_validation.set_audience(&["kinet-powersync"]);
    decode::<VerifiedClaims>(&access_token, &decoding_key, &ps_validation)
        .expect("JWT must also verify for kinet-powersync audience");

    assert_eq!(verified.claims.sub, ops_id.to_string());
    assert_eq!(verified.claims.iss, "kinet-api");
    let auds: HashSet<&str> = verified.claims.aud.iter().map(String::as_str).collect();
    assert!(auds.contains("kinet-api"));
    assert!(auds.contains("kinet-powersync"));
    assert_eq!(verified.claims.kinet_role, "operator");
    assert!(!verified.claims.jti.is_empty());
    assert!(verified.claims.exp > verified.claims.iat);
    assert!(verified.claims.exp - verified.claims.iat <= 900);

    // 3. GET /api/v1/auth/me with and without Bearer
    let me_unauth =
        common::send_request(&app, Method::GET, "/api/v1/auth/me", None, None, None).await;
    assert_eq!(me_unauth.status(), StatusCode::UNAUTHORIZED);

    let me_auth = common::send_request(
        &app,
        Method::GET,
        "/api/v1/auth/me",
        None,
        Some(&format!("Bearer {access_token}")),
        None,
    )
    .await;
    let (me_status, _, me_body) = common::read_response_json(me_auth).await;
    assert_eq!(me_status, StatusCode::OK);
    assert_eq!(me_body["id"], ops_id.to_string());
    assert_eq!(me_body["email"], "ops@example.com");
    assert_eq!(me_body["display_name"], "Ops Lead");
    assert_eq!(me_body["role"], "operator");
    assert_eq!(me_body["is_active"], true);

    // 4. Refresh rotates cookie and issues new access token
    let refresh_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={refresh_cookie_1}")),
    )
    .await;
    let (refresh_status, refresh_headers, refresh_body) =
        common::read_response_json(refresh_resp).await;
    assert_eq!(
        refresh_status,
        StatusCode::OK,
        "refresh body: {refresh_body}"
    );
    let rotated_access_token = refresh_body["access_token"]
        .as_str()
        .expect("refreshed access_token");
    let verified_user = state
        .jwt
        .verify_access_token(rotated_access_token)
        .expect("rotated access token must verify");
    assert_eq!(verified_user.user_id, ops_id);
    assert_eq!(verified_user.role, Role::Operator);

    let refresh_cookie_2 = common::extract_cookie_value(&refresh_headers, "kinet_refresh")
        .expect("rotated kinet_refresh cookie");
    assert_ne!(refresh_cookie_2, refresh_cookie_1);

    // 5. Reuse detection: replaying OLD revoked cookie returns 401 AND revokes all active tokens
    let replay_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={refresh_cookie_1}")),
    )
    .await;
    assert_eq!(replay_resp.status(), StatusCode::UNAUTHORIZED);

    let active_after_reuse: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM refresh_tokens WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(ops_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        active_after_reuse, 0,
        "reuse detection must revoke all active refresh tokens for the user"
    );

    let victim_cookie_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={refresh_cookie_2}")),
    )
    .await;
    assert_eq!(victim_cookie_resp.status(), StatusCode::UNAUTHORIZED);

    // 6. Logout revokes refresh token, clears cookie, and subsequent refresh fails with 401
    let relogin_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default", "email": "ops@example.com",
            "password": "OpsPassword123!"
        })),
        None,
        None,
    )
    .await;
    let (_, relogin_headers, _) = common::read_response_json(relogin_resp).await;
    let refresh_cookie_3 = common::extract_cookie_value(&relogin_headers, "kinet_refresh").unwrap();

    let logout_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/logout",
        None,
        None,
        Some(&format!("kinet_refresh={refresh_cookie_3}")),
    )
    .await;
    assert_eq!(logout_resp.status(), StatusCode::NO_CONTENT);
    let logout_set_cookies = common::extract_set_cookies(logout_resp.headers());
    let cleared = logout_set_cookies
        .iter()
        .find(|c| c.starts_with("kinet_refresh="))
        .expect("logout must set clearing cookie");
    assert!(cleared.contains("Max-Age=0"));

    let after_logout_refresh = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={refresh_cookie_3}")),
    )
    .await;
    assert_eq!(after_logout_refresh.status(), StatusCode::UNAUTHORIZED);
}

// Review Focus #1: Shadow requester email normalization & multi-ticket auto-linking
#[sqlx::test(migrations = "./migrations")]
async fn first_login_auto_links_all_shadow_requester_tickets_case_insensitively(
    pool: sqlx::PgPool,
) {
    let (app, _state) = common::test_app(pool.clone());

    let shadow_t1 = Uuid::now_v7();
    let shadow_t2 = Uuid::now_v7();
    let other_shadow = Uuid::now_v7();

    sqlx::query(
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, status, requester_email, requester_name, tenant_id)
         VALUES
           ($1, 'INQ-1', 'inquiry', 'VPN issue', 'new', ' Alice@Example.COM ', 'Alice', '01950000-0000-7000-8000-000000000001'),
           ($2, 'REQ-1', 'request', 'Laptop setup', 'new', 'alice@example.com', 'Alice', '01950000-0000-7000-8000-000000000001'),
           ($3, 'INQ-2', 'inquiry', 'Other user ticket', 'new', 'bob@example.com', 'Bob', '01950000-0000-7000-8000-000000000001')",
    )
    .bind(shadow_t1)
    .bind(shadow_t2)
    .bind(other_shadow)
    .execute(&pool)
    .await
    .unwrap();

    // Create Alice directly in DB without auto-linking first to test login-time linking explicitly
    let alice_id = common::create_local_user(
        &pool,
        "alice@example.com",
        "Alice Requester",
        "AlicePass123!",
        Role::Requester,
        true,
    )
    .await;

    let linked_before: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM tickets WHERE requester_id = $1")
            .bind(alice_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(linked_before, 0);

    // Login with padded mixed-case email
    let login_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default", "email": "  ALICE@example.com  ",
            "password": "AlicePass123!"
        })),
        None,
        None,
    )
    .await;
    let (status, _, login_body) = common::read_response_json(login_resp).await;
    assert_eq!(status, StatusCode::OK, "login body: {login_body}");
    assert_eq!(login_body["user"]["role"], "requester");

    let req1: Option<Uuid> = sqlx::query_scalar("SELECT requester_id FROM tickets WHERE id = $1")
        .bind(shadow_t1)
        .fetch_one(&pool)
        .await
        .unwrap();
    let req2: Option<Uuid> = sqlx::query_scalar("SELECT requester_id FROM tickets WHERE id = $1")
        .bind(shadow_t2)
        .fetch_one(&pool)
        .await
        .unwrap();
    let req_other: Option<Uuid> =
        sqlx::query_scalar("SELECT requester_id FROM tickets WHERE id = $1")
            .bind(other_shadow)
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(req1, Some(alice_id));
    assert_eq!(req2, Some(alice_id));
    assert_eq!(req_other, None);
}

#[sqlx::test(migrations = "./migrations")]
async fn login_rejects_invalid_credentials_and_inactive_users_and_honors_secure_cookie(
    pool: sqlx::PgPool,
) {
    let mut cfg = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    cfg.cookie_secure = true;
    let (app, _state) = common::test_app_with_config(pool.clone(), cfg);

    common::create_local_user(
        &pool,
        "active@example.com",
        "Active User",
        "CorrectPass123!",
        Role::Operator,
        true,
    )
    .await;
    common::create_local_user(
        &pool,
        "disabled@example.com",
        "Disabled User",
        "DisabledPass123!",
        Role::Requester,
        false,
    )
    .await;

    // Wrong password -> 401
    let wrong_pw = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({ "tenant": "default", "email": "active@example.com", "password": "WrongPassword!" })),
        None,
        None,
    )
    .await;
    assert_eq!(wrong_pw.status(), StatusCode::UNAUTHORIZED);

    // Unknown user -> 401
    let unknown = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({ "tenant": "default", "email": "nobody@example.com", "password": "CorrectPass123!" })),
        None,
        None,
    )
    .await;
    assert_eq!(unknown.status(), StatusCode::UNAUTHORIZED);

    // Inactive user with valid password -> 403 Forbidden
    let inactive = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({ "tenant": "default", "email": "disabled@example.com", "password": "DisabledPass123!" })),
        None,
        None,
    )
    .await;
    assert_eq!(inactive.status(), StatusCode::FORBIDDEN);

    // Valid login sets Secure attribute when config.cookie_secure is true
    let ok = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({ "tenant": "default", "email": "active@example.com", "password": "CorrectPass123!" })),
        None,
        None,
    )
    .await;
    let (status, headers, _) = common::read_response_json(ok).await;
    assert_eq!(status, StatusCode::OK);
    let set_cookie = common::extract_set_cookies(&headers)
        .into_iter()
        .find(|c| c.starts_with("kinet_refresh="))
        .unwrap();
    assert!(
        set_cookie.contains("; Secure"),
        "expected Secure flag on cookie: {set_cookie}"
    );
}

#[test]
fn jwt_service_supports_pem_keys_rotation_and_rejects_invalid_tokens() {
    let mut rng = OsRng;
    let old_key = RsaPrivateKey::new(&mut rng, 2048).unwrap();
    let new_key = RsaPrivateKey::new(&mut rng, 2048).unwrap();

    let old_priv_pem = old_key.to_pkcs8_pem(LineEnding::LF).unwrap().to_string();
    let old_pub_pem = old_key
        .to_public_key()
        .to_public_key_pem(LineEnding::LF)
        .unwrap();
    let new_priv_pem = new_key.to_pkcs8_pem(LineEnding::LF).unwrap().to_string();

    let old_svc = JwtService::from_pem(&old_priv_pem, "key-old", "kinet-api".into(), 900, None)
        .expect("old JwtService from_pem");
    let new_svc = JwtService::from_pem(
        &new_priv_pem,
        "key-new",
        "kinet-api".into(),
        900,
        Some(&old_pub_pem),
    )
    .expect("new JwtService with secondary key");

    let jwks = new_svc.jwks_json();
    let keys = jwks["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 2, "JWKS must expose primary and secondary keys");
    assert!(keys.iter().any(|k| k["kid"] == "key-new"));

    let uid = Uuid::now_v7();
    let old_token = old_svc
        .issue_access_token(uid, Role::Operator, DEFAULT_TENANT_ID)
        .unwrap();
    let new_token = new_svc
        .issue_access_token(uid, Role::Requester, DEFAULT_TENANT_ID)
        .unwrap();

    let verified_old = new_svc
        .verify_access_token(&old_token)
        .expect("secondary public key should verify old token during rotation");
    assert_eq!(verified_old.user_id, uid);
    assert_eq!(verified_old.role, Role::Operator);

    let verified_new = new_svc
        .verify_access_token(&new_token)
        .expect("primary key should verify new token");
    assert_eq!(verified_new.user_id, uid);
    assert_eq!(verified_new.role, Role::Requester);

    // Wrong issuer rejected
    let other_issuer =
        JwtService::from_pem(&new_priv_pem, "key-new", "evil-iss".into(), 900, None).unwrap();
    let wrong_iss_token = other_issuer
        .issue_access_token(uid, Role::Operator, DEFAULT_TENANT_ID)
        .unwrap();
    assert!(new_svc.verify_access_token(&wrong_iss_token).is_err());

    // Tampered token rejected
    let mut parts: Vec<String> = new_token.split('.').map(ToString::to_string).collect();
    parts[2] = "AAAA".to_string();
    assert!(new_svc.verify_access_token(&parts.join(".")).is_err());
}

#[sqlx::test(migrations = "./migrations")]
async fn refresh_rejects_expired_token_deactivated_user_and_parses_multi_cookie_header(
    pool: sqlx::PgPool,
) {
    let (app, _state) = common::test_app(pool.clone());
    let uid = seed_operator(
        &pool,
        "  Ops@Example.COM ",
        "Ops Initial",
        "PasswordOne123!",
    )
    .await
    .unwrap();
    // Idempotent re-seed updates operator password & name without duplicating user
    let uid_again = seed_operator(&pool, "ops@example.com", "Ops Updated", "PasswordTwo123!")
        .await
        .unwrap();
    assert_eq!(uid, uid_again);

    let login_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({ "tenant": "default", "email": "ops@example.com", "password": "PasswordTwo123!" })),
        None,
        None,
    )
    .await;
    let (login_status, login_headers, login_body) = common::read_response_json(login_resp).await;
    assert_eq!(login_status, StatusCode::OK);
    assert_eq!(login_body["user"]["display_name"], "Ops Updated");
    let cookie = common::extract_cookie_value(&login_headers, "kinet_refresh").unwrap();

    // Multi-cookie Cookie header works on refresh
    let refresh_ok = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("other=foo; kinet_refresh={cookie}; theme=dark")),
    )
    .await;
    let (r_status, r_headers, _) = common::read_response_json(refresh_ok).await;
    assert_eq!(r_status, StatusCode::OK);
    let cookie2 = common::extract_cookie_value(&r_headers, "kinet_refresh").unwrap();

    // Force-expire the active refresh token in DB -> refresh returns 401
    sqlx::query("UPDATE refresh_tokens SET expires_at = NOW() - INTERVAL '1 minute' WHERE user_id = $1 AND revoked_at IS NULL")
        .bind(uid)
        .execute(&pool)
        .await
        .unwrap();

    let expired_refresh = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={cookie2}")),
    )
    .await;
    assert_eq!(expired_refresh.status(), StatusCode::UNAUTHORIZED);

    // Log in again, then deactivate user -> refresh returns 401 and revokes active tokens
    let login2 = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({ "tenant": "default", "email": "ops@example.com", "password": "PasswordTwo123!" })),
        None,
        None,
    )
    .await;
    let (_, h2, _) = common::read_response_json(login2).await;
    let cookie3 = common::extract_cookie_value(&h2, "kinet_refresh").unwrap();

    sqlx::query("UPDATE users SET is_active = FALSE WHERE id = $1")
        .bind(uid)
        .execute(&pool)
        .await
        .unwrap();

    let deactivated_refresh = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={cookie3}")),
    )
    .await;
    assert_eq!(deactivated_refresh.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "./migrations")]
async fn retrying_expired_refresh_token_does_not_revoke_other_active_sessions(pool: sqlx::PgPool) {
    let (app, _state) = common::test_app(pool.clone());
    let uid = common::create_local_user(
        &pool,
        "multi-tab@example.com",
        "Multi Tab User",
        "MultiTabPass123!",
        Role::Operator,
        true,
    )
    .await;

    // Login session 1
    let login_1 = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({ "tenant": "default", "email": "multi-tab@example.com", "password": "MultiTabPass123!" })),
        None,
        None,
    )
    .await;
    let (status_1, headers_1, _) = common::read_response_json(login_1).await;
    assert_eq!(status_1, StatusCode::OK);
    let session_1_cookie = common::extract_cookie_value(&headers_1, "kinet_refresh").unwrap();

    // Login session 2 (independent active session for same user)
    let login_2 = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({ "tenant": "default", "email": "multi-tab@example.com", "password": "MultiTabPass123!" })),
        None,
        None,
    )
    .await;
    let (status_2, headers_2, _) = common::read_response_json(login_2).await;
    assert_eq!(status_2, StatusCode::OK);
    let session_2_cookie = common::extract_cookie_value(&headers_2, "kinet_refresh").unwrap();

    // Naturally expire only session 1 (without revoking it)
    let session_1_hash = hex::encode(Sha256::digest(session_1_cookie.as_bytes()));
    let updated = sqlx::query(
        "UPDATE refresh_tokens
         SET expires_at = NOW() - INTERVAL '5 minutes'
         WHERE token_hash = $1",
    )
    .bind(&session_1_hash)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(updated.rows_affected(), 1);

    // Presenting the expired cookie twice returns 401 both times
    for attempt in 1..=2 {
        let expired_resp = common::send_request(
            &app,
            Method::POST,
            "/api/v1/auth/refresh",
            None,
            None,
            Some(&format!("kinet_refresh={session_1_cookie}")),
        )
        .await;
        assert_eq!(
            expired_resp.status(),
            StatusCode::UNAUTHORIZED,
            "expired refresh attempt {attempt} must return 401"
        );
    }

    // Session 2 MUST still be valid and able to refresh
    let session_2_refresh = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={session_2_cookie}")),
    )
    .await;
    let (s2_status, s2_headers, _) = common::read_response_json(session_2_refresh).await;
    assert_eq!(
        s2_status,
        StatusCode::OK,
        "retrying an expired token must not revoke unrelated active sessions"
    );
    let session_2_rotated = common::extract_cookie_value(&s2_headers, "kinet_refresh").unwrap();

    // Replaying actually rotated (revoked) session_2_cookie MUST trigger reuse detection & revoke session_2_rotated
    let replay_rotated = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={session_2_cookie}")),
    )
    .await;
    assert_eq!(replay_rotated.status(), StatusCode::UNAUTHORIZED);

    let after_reuse = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={session_2_rotated}")),
    )
    .await;
    assert_eq!(after_reuse.status(), StatusCode::UNAUTHORIZED);

    let remaining_active: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM refresh_tokens WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > NOW()",
    )
    .bind(uid)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(remaining_active, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn api_doc_accepts_active_operator_refresh_cookie_and_rejects_requester_or_revoked(
    pool: sqlx::PgPool,
) {
    let (app, _state) = common::test_app(pool.clone());

    common::create_local_user(
        &pool,
        "ops-doc@example.com",
        "Ops Doc",
        "OpsDocPass123!",
        Role::Operator,
        true,
    )
    .await;
    common::create_local_user(
        &pool,
        "req-doc@example.com",
        "Req Doc",
        "ReqDocPass123!",
        Role::Requester,
        true,
    )
    .await;

    let ops_login = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({ "tenant": "default", "email": "ops-doc@example.com", "password": "OpsDocPass123!" })),
        None,
        None,
    )
    .await;
    let (_, ops_headers, _) = common::read_response_json(ops_login).await;
    let ops_cookie = common::extract_cookie_value(&ops_headers, "kinet_refresh").unwrap();

    let req_login = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({ "tenant": "default", "email": "req-doc@example.com", "password": "ReqDocPass123!" })),
        None,
        None,
    )
    .await;
    let (_, req_headers, _) = common::read_response_json(req_login).await;
    let req_cookie = common::extract_cookie_value(&req_headers, "kinet_refresh").unwrap();

    for path in ["/openapi.json", "/api-doc", "/api-doc/scalar.js"] {
        let ops_resp = common::send_request(
            &app,
            Method::GET,
            path,
            None,
            None,
            Some(&format!("kinet_refresh={ops_cookie}")),
        )
        .await;
        assert_eq!(
            ops_resp.status(),
            StatusCode::OK,
            "operator cookie on {path}"
        );

        let req_resp = common::send_request(
            &app,
            Method::GET,
            path,
            None,
            None,
            Some(&format!("kinet_refresh={req_cookie}")),
        )
        .await;
        assert_eq!(
            req_resp.status(),
            StatusCode::FORBIDDEN,
            "requester cookie on {path}"
        );
    }

    // Logging out revokes the operator cookie so /api-doc and /openapi.json return 401
    let logout = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/logout",
        None,
        None,
        Some(&format!("kinet_refresh={ops_cookie}")),
    )
    .await;
    assert_eq!(logout.status(), StatusCode::NO_CONTENT);

    for path in ["/openapi.json", "/api-doc", "/api-doc/scalar.js"] {
        let revoked_resp = common::send_request(
            &app,
            Method::GET,
            path,
            None,
            None,
            Some(&format!("kinet_refresh={ops_cookie}")),
        )
        .await;
        assert_eq!(
            revoked_resp.status(),
            StatusCode::UNAUTHORIZED,
            "revoked operator cookie on {path}"
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn seed_admin_is_idempotent_and_allows_admin_login(pool: sqlx::PgPool) {
    let (app, _state) = common::test_app(pool.clone());

    let uid_1 = seed_admin(
        &pool,
        "  Admin@Example.COM ",
        "Admin Initial",
        "AdminPassword1!",
    )
    .await
    .expect("initial seed_admin should succeed");
    let uid_2 = seed_admin(
        &pool,
        "admin@example.com",
        "Admin Updated",
        "AdminPassword2!",
    )
    .await
    .expect("re-running seed_admin should be idempotent");
    assert_eq!(uid_1, uid_2);

    let login_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default", "email": "admin@example.com",
            "password": "AdminPassword2!"
        })),
        None,
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(login_resp).await;
    assert_eq!(status, StatusCode::OK, "login body: {body}");
    assert_eq!(body["user"]["id"], uid_1.to_string());
    assert_eq!(body["user"]["display_name"], "Admin Updated");
    assert_eq!(body["user"]["role"], "admin");
}

#[sqlx::test(migrations = "./migrations")]
async fn patch_auth_me_updates_avatar_style_without_revoking_refresh_and_blocks_inactive(
    pool: sqlx::PgPool,
) {
    let (app, _state) = common::test_app(pool.clone());
    let req_id = common::create_local_user(
        &pool,
        "avatar-req@example.com",
        "Avatar Requester",
        "ReqPassword123!",
        Role::Requester,
        true,
    )
    .await;

    let login_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default", "email": "avatar-req@example.com",
            "password": "ReqPassword123!"
        })),
        None,
        None,
    )
    .await;
    let (status, headers, login_body) = common::read_response_json(login_resp).await;
    assert_eq!(status, StatusCode::OK, "login: {login_body}");
    assert_eq!(login_body["user"]["avatar_style"], "emblem");

    let access_token = login_body["access_token"].as_str().unwrap().to_string();
    let bearer = format!("Bearer {access_token}");
    let refresh_cookie = common::extract_cookie_value(&headers, "kinet_refresh").unwrap();

    let (me_st, _, me_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/auth/me",
            None,
            Some(&bearer),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(me_st, StatusCode::OK, "me: {me_body}");
    assert_eq!(me_body["avatar_style"], "emblem");

    // Self-service PATCH /api/v1/auth/me updates avatar_style to critter
    let (patch_st, _, patch_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            "/api/v1/auth/me",
            Some(json!({ "avatar_style": "critter" })),
            Some(&bearer),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(patch_st, StatusCode::OK, "patch me: {patch_body}");
    assert_eq!(patch_body["id"], req_id.to_string());
    assert_eq!(patch_body["avatar_style"], "critter");

    // Review Focus #1: Refresh cookie remains valid (not revoked) and reflects new avatar_style
    let (ref_st, _, ref_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/auth/refresh",
            None,
            None,
            Some(&format!("kinet_refresh={refresh_cookie}")),
        )
        .await,
    )
    .await;
    assert_eq!(ref_st, StatusCode::OK, "refresh: {ref_body}");
    assert_eq!(ref_body["user"]["avatar_style"], "critter");

    // Unknown avatar_style -> 400 Bad Request
    let bad_resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/auth/me",
        Some(json!({ "avatar_style": "unknown" })),
        Some(&bearer),
        None,
    )
    .await;
    assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);

    // Deactivated user holding unexpired JWT is immediately rejected with 401 Unauthorized.
    sqlx::query("UPDATE users SET is_active = FALSE WHERE id = $1")
        .bind(req_id)
        .execute(&pool)
        .await
        .unwrap();

    let inactive_resp = common::send_request(
        &app,
        Method::PATCH,
        "/api/v1/auth/me",
        Some(json!({ "avatar_style": "emblem" })),
        Some(&bearer),
        None,
    )
    .await;
    assert_eq!(inactive_resp.status(), StatusCode::UNAUTHORIZED);
}

fn multipart_avatar_request(
    method: Method,
    uri: &str,
    bearer: &str,
    filename: &str,
    content_type: &str,
    bytes: &[u8],
) -> axum::http::Request<axum::body::Body> {
    let boundary = "----kinetAvatarBoundary";
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header(
            axum::http::header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .header(axum::http::header::AUTHORIZATION, bearer)
        .body(axum::body::Body::from(body))
        .expect("build multipart request")
}

#[sqlx::test(migrations = "./migrations")]
async fn custom_avatar_upload_fetch_visibility_and_delete(pool: sqlx::PgPool) {
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    let (app, _state) = common::test_app(pool.clone());

    let op_id = common::create_local_user(
        &pool,
        "op-avatar@example.com",
        "Operator Avatar",
        "OpPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let req_a_id = common::create_local_user(
        &pool,
        "req-a-avatar@example.com",
        "Requester A",
        "ReqAPassword123!",
        Role::Requester,
        true,
    )
    .await;
    let _req_b_id = common::create_local_user(
        &pool,
        "req-b-avatar@example.com",
        "Requester B",
        "ReqBPassword123!",
        Role::Requester,
        true,
    )
    .await;

    let login = |email: &'static str, password: &'static str| {
        let app = app.clone();
        async move {
            let session = Session::login(&app, "default", email, password)
                .await
                .expect("login should succeed");
            (session.bearer, session.cookie, session.body)
        }
    };

    let (op_bearer, _op_cookie, op_login) = login("op-avatar@example.com", "OpPassword123!").await;
    assert!(op_login["user"]["avatar_updated_at"].is_null());

    let (req_a_bearer, req_a_cookie, _) =
        login("req-a-avatar@example.com", "ReqAPassword123!").await;
    let (req_b_bearer, _, _) = login("req-b-avatar@example.com", "ReqBPassword123!").await;

    let truncated_png: &[u8] =
        b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01";
    let png_bytes = test_png_bytes(4, 4);

    // Reject SVG, corrupt/truncated PNG, and mismatched content types
    let bad_resp = app
        .clone()
        .oneshot(multipart_avatar_request(
            Method::PUT,
            "/api/v1/auth/me/avatar",
            &req_a_bearer,
            "evil.svg",
            "image/svg+xml",
            b"<svg></svg>",
        ))
        .await
        .unwrap();
    assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);

    let corrupt_resp = app
        .clone()
        .oneshot(multipart_avatar_request(
            Method::PUT,
            "/api/v1/auth/me/avatar",
            &req_a_bearer,
            "corrupt.png",
            "image/png",
            truncated_png,
        ))
        .await
        .unwrap();
    assert_eq!(corrupt_resp.status(), StatusCode::BAD_REQUEST);

    let mismatch_resp = app
        .clone()
        .oneshot(multipart_avatar_request(
            Method::PUT,
            "/api/v1/auth/me/avatar",
            &req_a_bearer,
            "fake.jpg",
            "image/jpeg",
            &png_bytes,
        ))
        .await
        .unwrap();
    assert_eq!(mismatch_resp.status(), StatusCode::BAD_REQUEST);

    // Upload valid PNG for Requester A and Operator
    let up_req = app
        .clone()
        .oneshot(multipart_avatar_request(
            Method::PUT,
            "/api/v1/auth/me/avatar",
            &req_a_bearer,
            "req-a.png",
            "image/png",
            &png_bytes,
        ))
        .await
        .unwrap();
    let (up_st, _, up_body) = common::read_response_json(up_req).await;
    assert_eq!(up_st, StatusCode::OK, "upload req a: {up_body}");
    assert!(up_body["avatar_updated_at"].is_string());

    let up_op = app
        .clone()
        .oneshot(multipart_avatar_request(
            Method::PUT,
            "/api/v1/auth/me/avatar",
            &op_bearer,
            "op.png",
            "image/png",
            &png_bytes,
        ))
        .await
        .unwrap();
    let (up_op_st, _, up_op_body) = common::read_response_json(up_op).await;
    assert_eq!(up_op_st, StatusCode::OK, "upload op: {up_op_body}");
    assert!(up_op_body["avatar_updated_at"].is_string());

    // Refresh reflects updated avatar_updated_at
    let (ref_st, _, ref_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/auth/refresh",
            None,
            None,
            Some(&format!("kinet_refresh={req_a_cookie}")),
        )
        .await,
    )
    .await;
    assert_eq!(ref_st, StatusCode::OK);
    assert!(ref_body["user"]["avatar_updated_at"].is_string());

    // Requester A can fetch their own avatar bytes
    let own_resp = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/users/{req_a_id}/avatar"),
        None,
        Some(&req_a_bearer),
        None,
    )
    .await;
    assert_eq!(own_resp.status(), StatusCode::OK);
    assert_eq!(
        own_resp
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("image/png")
    );
    assert_eq!(
        own_resp
            .headers()
            .get(axum::http::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("private, no-store")
    );
    assert_eq!(
        own_resp
            .headers()
            .get(axum::http::header::VARY)
            .and_then(|v| v.to_str().ok()),
        Some("Authorization")
    );
    assert_eq!(
        own_resp
            .headers()
            .get(axum::http::header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    let own_bytes = own_resp.into_body().collect().await.unwrap().to_bytes();
    let decoded =
        image::ImageReader::with_format(std::io::Cursor::new(&own_bytes), image::ImageFormat::Png)
            .decode()
            .expect("fetched avatar must decode as valid PNG");
    assert_eq!((decoded.width(), decoded.height()), (4, 4));

    // Operator can fetch Requester A's avatar
    let op_fetch_req_a = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/users/{req_a_id}/avatar"),
        None,
        Some(&op_bearer),
        None,
    )
    .await;
    assert_eq!(op_fetch_req_a.status(), StatusCode::OK);

    // Requester B cannot fetch Requester A's or Operator's avatar (404 to avoid enumeration)
    let req_b_fetch_req_a = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/users/{req_a_id}/avatar"),
        None,
        Some(&req_b_bearer),
        None,
    )
    .await;
    assert_eq!(req_b_fetch_req_a.status(), StatusCode::NOT_FOUND);

    let req_a_fetch_op_before = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/users/{op_id}/avatar"),
        None,
        Some(&req_a_bearer),
        None,
    )
    .await;
    assert_eq!(req_a_fetch_op_before.status(), StatusCode::NOT_FOUND);

    // Once Operator posts a public comment on Requester A's portal ticket, Requester A can fetch Operator's avatar
    let (create_st, _, ticket_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/portal/tickets",
            Some(json!({
                "ticket_type": "inquiry",
                "title": "Avatar visibility check"
            })),
            Some(&req_a_bearer),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(
        create_st,
        StatusCode::CREATED,
        "create ticket: {ticket_body}"
    );
    let ticket_id = Uuid::parse_str(ticket_body["id"].as_str().unwrap()).unwrap();

    sqlx::query(
        "INSERT INTO ticket_comments (id, ticket_id, author_id, visibility, body, is_archived, tenant_id)
         VALUES ($1, $2, $3, 'public', 'Support reply', FALSE, '01950000-0000-7000-8000-000000000001')",
    )
    .bind(Uuid::now_v7())
    .bind(ticket_id)
    .bind(op_id)
    .execute(&pool)
    .await
    .unwrap();

    let req_a_fetch_op_after = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/users/{op_id}/avatar"),
        None,
        Some(&req_a_bearer),
        None,
    )
    .await;
    assert_eq!(req_a_fetch_op_after.status(), StatusCode::OK);

    // Delete avatar clears avatar_updated_at and makes GET return 404
    let (del_st, _, del_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::DELETE,
            "/api/v1/auth/me/avatar",
            None,
            Some(&req_a_bearer),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(del_st, StatusCode::OK, "delete avatar: {del_body}");
    assert!(del_body["avatar_updated_at"].is_null());

    let after_del = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/users/{req_a_id}/avatar"),
        None,
        Some(&req_a_bearer),
        None,
    )
    .await;
    assert_eq!(after_del.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn requester_login_and_refresh_tokens_omit_powersync_audience(pool: sqlx::PgPool) {
    let (app, _) = common::test_app(pool.clone());
    kinet_api::auth::seed_user_with_role(
        &pool,
        "req-aud@example.com",
        "Portal Requester",
        "RequesterPass123!",
        Role::Requester,
    )
    .await
    .expect("seed requester should succeed");

    let login_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default",
            "email": "req-aud@example.com",
            "password": "RequesterPass123!"
        })),
        None,
        None,
    )
    .await;
    let (status, headers, login_body) = common::read_response_json(login_resp).await;
    assert_eq!(status, StatusCode::OK, "login body: {login_body}");
    let login_token = login_body["access_token"].as_str().unwrap().to_string();
    let refresh_cookie = common::extract_cookie_value(&headers, "kinet_refresh").unwrap();

    let refresh_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={refresh_cookie}")),
    )
    .await;
    let (refresh_status, _, refresh_body) = common::read_response_json(refresh_resp).await;
    assert_eq!(
        refresh_status,
        StatusCode::OK,
        "refresh body: {refresh_body}"
    );
    let refreshed_token = refresh_body["access_token"].as_str().unwrap().to_string();

    let jwks_resp = common::send_request(
        &app,
        Method::GET,
        "/.well-known/jwks.json",
        None,
        None,
        None,
    )
    .await;
    let (jwks_status, _, jwks_body) = common::read_raw_json(jwks_resp).await;
    assert_eq!(jwks_status, StatusCode::OK);
    let key = &jwks_body["keys"].as_array().unwrap()[0];
    let decoding_key =
        DecodingKey::from_rsa_components(key["n"].as_str().unwrap(), key["e"].as_str().unwrap())
            .unwrap();

    let mut api_validation = Validation::new(Algorithm::RS256);
    api_validation.set_issuer(&["kinet-api"]);
    api_validation.set_audience(&["kinet-api"]);

    let mut ps_validation = Validation::new(Algorithm::RS256);
    ps_validation.set_issuer(&["kinet-api"]);
    ps_validation.set_audience(&["kinet-powersync"]);

    for token in [&login_token, &refreshed_token] {
        let verified = decode::<VerifiedClaims>(token, &decoding_key, &api_validation)
            .expect("requester token must verify for kinet-api");
        assert_eq!(verified.claims.kinet_role, "requester");
        assert_eq!(verified.claims.aud, vec!["kinet-api".to_string()]);
        assert!(
            decode::<VerifiedClaims>(token, &decoding_key, &ps_validation).is_err(),
            "requester token must NOT verify for kinet-powersync"
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn login_returns_503_with_retry_after_when_argon2_semaphore_exhausted(pool: sqlx::PgPool) {
    let mut cfg = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    cfg.password_hash_max_concurrent = 1;
    cfg.password_hash_acquire_timeout_ms = 100;
    let (app, state) = common::test_app_with_config(pool.clone(), cfg);

    common::create_local_user(
        &pool,
        "semaphore@example.com",
        "Semaphore User",
        "ValidPass123!",
        Role::Operator,
        true,
    )
    .await;

    // Hold the sole Argon2id concurrency permit to simulate full saturation.
    let permit = state
        .password_limiter
        .acquire()
        .await
        .expect("initial permit should be acquired");
    assert_eq!(state.password_limiter.available_permits(), 0);

    let busy_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default",
            "email": "semaphore@example.com",
            "password": "ValidPass123!"
        })),
        None,
        None,
    )
    .await;
    let (status, headers, body) = common::read_response_json(busy_resp).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "body: {body}");
    assert_eq!(body["code"], "service_unavailable");
    let retry_after: u64 = headers
        .get(axum::http::header::RETRY_AFTER)
        .expect("503 response must include Retry-After header")
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(retry_after >= 1);

    // Releasing the permit allows login to succeed immediately.
    drop(permit);
    let ok_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default",
            "email": "semaphore@example.com",
            "password": "ValidPass123!"
        })),
        None,
        None,
    )
    .await;
    let (ok_status, _, ok_body) = common::read_response_json(ok_resp).await;
    assert_eq!(ok_status, StatusCode::OK, "ok body: {ok_body}");
}

#[sqlx::test(migrations = "./migrations")]
async fn login_lockout_progressive_backoff_and_reset_on_success(pool: sqlx::PgPool) {
    let mut cfg = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    cfg.login_rate_limit.account_max_attempts = 3;
    cfg.login_rate_limit.lockout_base_secs = 60;
    cfg.login_rate_limit.lockout_max_secs = 240;
    cfg.login_rate_limit.window_secs = 900;
    let (app, _state) = common::test_app_with_config(pool.clone(), cfg);

    common::create_local_user(
        &pool,
        "locked@example.com",
        "Locked User",
        "CorrectPass123!",
        Role::Operator,
        true,
    )
    .await;

    // 2 failed attempts stay below the threshold of 3, then a successful login clears the counter.
    for _ in 0..2 {
        let resp = common::send_request(
            &app,
            Method::POST,
            "/api/v1/auth/login",
            Some(json!({
                "tenant": "default",
                "email": "locked@example.com",
                "password": "WrongPassword!"
            })),
            None,
            None,
        )
        .await;
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    let ok_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default",
            "email": "  LOCKED@Example.com ",
            "password": "CorrectPass123!"
        })),
        None,
        None,
    )
    .await;
    assert_eq!(ok_resp.status(), StatusCode::OK);

    // Account counter was cleared, so another 3 failures are allowed before lockout engages.
    for attempt in 1..=3 {
        let resp = common::send_request(
            &app,
            Method::POST,
            "/api/v1/auth/login",
            Some(json!({
                "tenant": "default",
                "email": "locked@example.com",
                "password": "WrongPassword!"
            })),
            None,
            None,
        )
        .await;
        assert_eq!(
            resp.status(),
            StatusCode::UNAUTHORIZED,
            "attempt {attempt} should fail with 401"
        );
    }

    // Attempt 4 (even with the correct password) is blocked with 429 + Retry-After (~60s).
    let blocked_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default",
            "email": "locked@example.com",
            "password": "CorrectPass123!"
        })),
        None,
        None,
    )
    .await;
    let (status, headers, body) = common::read_response_json(blocked_resp).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "body: {body}");
    assert_eq!(body["code"], "too_many_requests");
    let first_retry_after: u64 = headers
        .get(axum::http::header::RETRY_AFTER)
        .expect("429 response must include Retry-After header")
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        (50..=60).contains(&first_retry_after),
        "expected ~60s Retry-After, got {first_retry_after}"
    );

    // Simulate lockout expiration while still inside the escalation window, then fail once more.
    let account_key =
        kinet_api::auth::rate_limit::account_scope_key("default", "locked@example.com");
    sqlx::query(
        "UPDATE login_attempts
         SET locked_until = NOW() - INTERVAL '1 second'
         WHERE scope = 'account' AND scope_key = $1",
    )
    .bind(&account_key)
    .execute(&pool)
    .await
    .unwrap();

    let next_fail = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default",
            "email": "locked@example.com",
            "password": "WrongPassword!"
        })),
        None,
        None,
    )
    .await;
    assert_eq!(next_fail.status(), StatusCode::UNAUTHORIZED);

    // Next attempt sees doubled progressive backoff (~120s).
    let second_block = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default",
            "email": "locked@example.com",
            "password": "WrongPassword!"
        })),
        None,
        None,
    )
    .await;
    let (status2, headers2, _) = common::read_response_json(second_block).await;
    assert_eq!(status2, StatusCode::TOO_MANY_REQUESTS);
    let second_retry_after: u64 = headers2
        .get(axum::http::header::RETRY_AFTER)
        .unwrap()
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        (110..=120).contains(&second_retry_after),
        "expected doubled ~120s Retry-After, got {second_retry_after}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn login_lockout_behaves_consistently_for_nonexistent_accounts_and_isolates_tenants(
    pool: sqlx::PgPool,
) {
    let mut cfg = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    cfg.login_rate_limit.account_max_attempts = 3;
    cfg.login_rate_limit.lockout_base_secs = 60;
    let (app, _state) = common::test_app_with_config(pool.clone(), cfg);

    // Nonexistent account in nonexistent tenant hits the exact same 401 -> 429 lockout curve.
    for _ in 0..3 {
        let resp = common::send_request(
            &app,
            Method::POST,
            "/api/v1/auth/login",
            Some(json!({
                "tenant": "ghost-tenant",
                "email": "nobody@example.com",
                "password": "WrongPassword!"
            })),
            None,
            None,
        )
        .await;
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    let blocked = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "ghost-tenant",
            "email": "nobody@example.com",
            "password": "WrongPassword!"
        })),
        None,
        None,
    )
    .await;
    let (status, headers, body) = common::read_response_json(blocked).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "body: {body}");
    assert!(headers.get(axum::http::header::RETRY_AFTER).is_some());

    // A user with the exact same email in another tenant is NOT locked out.
    common::create_local_user(
        &pool,
        "nobody@example.com",
        "Real Default User",
        "RealPass123!",
        Role::Operator,
        true,
    )
    .await;

    let other_tenant_ok = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default",
            "email": "nobody@example.com",
            "password": "RealPass123!"
        })),
        None,
        None,
    )
    .await;
    assert_eq!(other_tenant_ok.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn login_per_ip_lockout_tracks_connect_info_and_trusted_proxy_headers(pool: sqlx::PgPool) {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    // Case 1: TRUSTED_PROXY_HOPS = 0 ignores spoofed X-Forwarded-For and enforces per-IP limit via ConnectInfo.
    let mut cfg = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    cfg.login_rate_limit.account_max_attempts = 10;
    cfg.login_rate_limit.ip_max_attempts = 3;
    cfg.login_rate_limit.lockout_base_secs = 60;
    cfg.login_rate_limit.trusted_proxy_hops = 0;
    let (app, _state) = common::test_app_with_config(pool.clone(), cfg);

    let attacker_peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7)), 41234);
    let other_peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 8)), 41235);

    for i in 0..3 {
        let spoofed = format!("203.0.113.{}", i + 1);
        let resp = common::send_request_with_connect_info(
            &app,
            Method::POST,
            "/api/v1/auth/login",
            Some(json!({
                "tenant": "default",
                "email": format!("spray-{i}@example.com"),
                "password": "WrongPassword!"
            })),
            [(
                axum::http::header::HeaderName::from_static("x-forwarded-for"),
                spoofed.as_str(),
            )],
            attacker_peer,
        )
        .await;
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    // 4th attempt from the same peer IP (even for a brand-new email and different spoofed XFF) gets 429.
    let blocked_ip = common::send_request_with_connect_info(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default",
            "email": "brand-new@example.com",
            "password": "WrongPassword!"
        })),
        [(
            axum::http::header::HeaderName::from_static("x-forwarded-for"),
            "203.0.113.99",
        )],
        attacker_peer,
    )
    .await;
    assert_eq!(blocked_ip.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(blocked_ip
        .headers()
        .get(axum::http::header::RETRY_AFTER)
        .is_some());

    // A different peer IP is unaffected.
    let other_resp = common::send_request_with_connect_info(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default",
            "email": "brand-new@example.com",
            "password": "WrongPassword!"
        })),
        [],
        other_peer,
    )
    .await;
    assert_eq!(other_resp.status(), StatusCode::UNAUTHORIZED);

    // Case 2: TRUSTED_PROXY_HOPS = 1 uses rightmost X-Forwarded-For entry, resisting client-prepended spoofed IPs.
    let mut proxy_cfg = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    proxy_cfg.login_rate_limit.account_max_attempts = 10;
    proxy_cfg.login_rate_limit.ip_max_attempts = 2;
    proxy_cfg.login_rate_limit.lockout_base_secs = 60;
    proxy_cfg.login_rate_limit.trusted_proxy_hops = 1;
    let (proxy_app, _state) = common::test_app_with_config(pool.clone(), proxy_cfg);

    for i in 0..2 {
        let xff = format!("1.2.3.{i}, 203.0.113.55");
        let resp = common::send_request_with_headers(
            &proxy_app,
            Method::POST,
            "/api/v1/auth/login",
            Some(json!({
                "tenant": "default",
                "email": format!("proxy-spray-{i}@example.com"),
                "password": "WrongPassword!"
            })),
            [(
                axum::http::header::HeaderName::from_static("x-forwarded-for"),
                xff.as_str(),
            )],
        )
        .await;
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    let proxy_blocked = common::send_request_with_headers(
        &proxy_app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default",
            "email": "proxy-spray-next@example.com",
            "password": "WrongPassword!"
        })),
        [(
            axum::http::header::HeaderName::from_static("x-forwarded-for"),
            "9.9.9.9, 203.0.113.55",
        )],
    )
    .await;
    assert_eq!(proxy_blocked.status(), StatusCode::TOO_MANY_REQUESTS);

    // Cleanup removes expired rows while preserving active ones.
    sqlx::query("UPDATE login_attempts SET expires_at = NOW() - INTERVAL '1 minute' WHERE scope_key = '203.0.113.55'")
        .execute(&pool)
        .await
        .unwrap();
    let removed = kinet_api::auth::rate_limit::cleanup_expired_attempts(&pool)
        .await
        .unwrap();
    assert_eq!(removed, 1);
}

// F3: Deactivated, demoted, or password-reset accounts must have unexpired access tokens rejected immediately.
#[sqlx::test(migrations = "./migrations")]
async fn deactivated_demoted_or_password_reset_access_tokens_are_rejected_immediately(
    pool: sqlx::PgPool,
) {
    let (app, _state) = common::test_app(pool.clone());

    let admin_a = common::create_local_user(
        &pool,
        "admin-a@example.com",
        "Admin A",
        "AdminAPass123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_b = common::create_local_user(
        &pool,
        "admin-b@example.com",
        "Admin B",
        "AdminBPass123!",
        Role::Admin,
        true,
    )
    .await;
    let req_user = common::create_local_user(
        &pool,
        "req-f3@example.com",
        "Req F3",
        "ReqF3Pass123!",
        Role::Requester,
        true,
    )
    .await;

    let login = |email: &'static str, password: &'static str| {
        let app = app.clone();
        async move {
            Session::login(&app, "default", email, password)
                .await
                .expect("login should succeed")
                .bearer
        }
    };

    let admin_a_bearer = login("admin-a@example.com", "AdminAPass123!").await;
    let admin_b_bearer = login("admin-b@example.com", "AdminBPass123!").await;
    let req_bearer = login("req-f3@example.com", "ReqF3Pass123!").await;

    // 1. Admin A deactivates Admin B -> Admin B's old access token cannot restore itself, create an admin, or reset Admin A's password.
    let (deact_status, _) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{admin_b}"),
        Some(json!({ "is_active": false })),
        &admin_a_bearer,
    )
    .await;
    assert_eq!(deact_status, StatusCode::OK);

    for (method, uri, body) in [
        (
            Method::PATCH,
            format!("/api/v1/users/{admin_b}"),
            Some(json!({ "is_active": true })),
        ),
        (
            Method::POST,
            "/api/v1/users".to_string(),
            Some(json!({
                "display_name": "Backdoor",
                "email": "backdoor@example.com",
                "role": "admin",
                "password": "BackdoorPass123!"
            })),
        ),
        (
            Method::POST,
            format!("/api/v1/users/{admin_a}/reset-password"),
            Some(json!({ "password": "HijackedPass123!" })),
        ),
        (Method::GET, "/api/v1/auth/me".to_string(), None),
    ] {
        let (st, _) = common::call(&app, method, &uri, body, &admin_b_bearer).await;
        assert_eq!(
            st,
            StatusCode::UNAUTHORIZED,
            "deactivated admin token must fail with 401 on {uri}"
        );
    }

    // 2. Re-activating Admin B must STILL reject the pre-deactivation token because token_version incremented.
    let (react_status, _) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{admin_b}"),
        Some(json!({ "is_active": true })),
        &admin_a_bearer,
    )
    .await;
    assert_eq!(react_status, StatusCode::OK);
    let (stale_after_react, _) =
        common::call(&app, Method::GET, "/api/v1/auth/me", None, &admin_b_bearer).await;
    assert_eq!(stale_after_react, StatusCode::UNAUTHORIZED);

    // 3. Admin B signs in fresh, then Admin A demotes Admin B to requester -> old admin token is immediately rejected with 401.
    let admin_b_fresh = login("admin-b@example.com", "AdminBPass123!").await;
    let (demote_status, _) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{admin_b}"),
        Some(json!({ "role": "requester" })),
        &admin_a_bearer,
    )
    .await;
    assert_eq!(demote_status, StatusCode::OK);

    let (demoted_try, _) = common::call(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{admin_b}"),
        Some(json!({ "role": "admin" })),
        &admin_b_fresh,
    )
    .await;
    assert_eq!(demoted_try, StatusCode::UNAUTHORIZED);

    // 4. Password reset immediately invalidates an active requester's access token.
    let (reset_status, _) = common::call(
        &app,
        Method::POST,
        &format!("/api/v1/users/{req_user}/reset-password"),
        Some(json!({ "password": "ResetReqPass123!" })),
        &admin_a_bearer,
    )
    .await;
    assert_eq!(reset_status, StatusCode::NO_CONTENT);

    let (post_reset_portal, _) = common::call(
        &app,
        Method::GET,
        "/api/v1/portal/tickets",
        None,
        &req_bearer,
    )
    .await;
    assert_eq!(post_reset_portal, StatusCode::UNAUTHORIZED);

    // Signing in with the new password works and carries the incremented token_version.
    let req_fresh = login("req-f3@example.com", "ResetReqPass123!").await;
    let (fresh_portal, _) = common::call(
        &app,
        Method::GET,
        "/api/v1/portal/tickets",
        None,
        &req_fresh,
    )
    .await;
    assert_eq!(fresh_portal, StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn changing_own_password_keeps_only_the_returned_session(pool: sqlx::PgPool) {
    const OLD: &str = "OldPassword123!";
    const NEW: &str = "NewPassword123!";
    const URI: &str = "/api/v1/auth/me/password";
    let (app, _state) = common::test_app(pool.clone());
    common::create_local_user(
        &pool,
        "self@example.com",
        "Self",
        OLD,
        Role::Requester,
        true,
    )
    .await;

    let login =
        |password: &'static str| Session::login(&app, "default", "self@example.com", password);
    let this_client = login(OLD).await.unwrap();
    let mut other_client = login(OLD).await.unwrap();

    for (current, new) in [("WrongPassword1!", NEW), (OLD, "short")] {
        let body = json!({ "current_password": current, "new_password": new });
        let (status, _) = this_client.call(&app, Method::POST, URI, Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let (status, _) = this_client
        .call(&app, Method::GET, "/api/v1/auth/me", None)
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a rejected change keeps the session"
    );

    let body = json!({ "current_password": OLD, "new_password": NEW });
    let auth = Some(this_client.bearer.as_str());
    let resp = common::send_request(&app, Method::POST, URI, Some(body), auth, None).await;
    let mut changed = Session::read(resp).await.unwrap();

    for (session, expected) in [
        (&this_client, StatusCode::UNAUTHORIZED),
        (&other_client, StatusCode::UNAUTHORIZED),
        (&changed, StatusCode::OK),
    ] {
        let (status, _) = session
            .call(&app, Method::GET, "/api/v1/auth/me", None)
            .await;
        assert_eq!(status, expected);
    }
    // The signed-out browser still holds its cookie; using it must not end the new session.
    assert_eq!(
        other_client.change(&app, "refresh", None).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(changed.change(&app, "refresh", None).await, StatusCode::OK);
    assert_eq!(login(OLD).await.err(), Some(StatusCode::UNAUTHORIZED));
    assert!(login(NEW).await.is_ok());
}

#[sqlx::test(migrations = "./migrations")]
async fn wrong_current_passwords_count_as_failed_sign_ins(pool: sqlx::PgPool) {
    const PASSWORD: &str = "RightPassword1!";
    let (app, state) = common::test_app(pool.clone());
    common::create_local_user(
        &pool,
        "guess@example.com",
        "Guess",
        PASSWORD,
        Role::Operator,
        true,
    )
    .await;
    let login = || Session::login(&app, "default", "guess@example.com", PASSWORD);
    let session = login().await.unwrap();

    let change = |current: &'static str| {
        let body = json!({ "current_password": current, "new_password": "AnotherPass123!" });
        session.call(&app, Method::POST, "/api/v1/auth/me/password", Some(body))
    };
    for _ in 0..state.config.login_rate_limit.account_max_attempts {
        assert_eq!(change("WrongPassword1!").await.0, StatusCode::BAD_REQUEST);
    }
    assert_eq!(change(PASSWORD).await.0, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(login().await.err(), Some(StatusCode::TOO_MANY_REQUESTS));
}

// F13: Login in flight during a password reset must re-check password_hash under the users row lock.
#[sqlx::test(migrations = "./migrations")]
async fn login_in_flight_during_password_reset_is_rejected(pool: sqlx::PgPool) {
    let (app, _state) = common::test_app(pool.clone());
    let uid = common::create_local_user(
        &pool,
        "race-login@example.com",
        "Race Login",
        "OldPassword123!",
        Role::Operator,
        true,
    )
    .await;

    // Hold FOR UPDATE on the user row so `open_session` blocks right after Argon2id verification.
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(uid)
        .execute(&mut *blocker)
        .await
        .unwrap();

    let login_task = {
        let app = app.clone();
        tokio::spawn(async move {
            common::send_request(
                &app,
                Method::POST,
                "/api/v1/auth/login",
                Some(json!({
                    "tenant": "default",
                    "email": "race-login@example.com",
                    "password": "OldPassword123!"
                })),
                None,
                None,
            )
            .await
        })
    };

    // Wait until login finishes Argon2id and blocks on the `users` row lock inside `open_session`.
    let blocked = "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
                   WHERE datname = current_database() AND wait_event_type = 'Lock')";
    for attempt in 0.. {
        assert!(attempt < 200, "login never reached the users row lock");
        if sqlx::query_scalar(blocked).fetch_one(&pool).await.unwrap() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    // Simulate a password reset committing before `open_session` acquires the lock.
    let new_hash = kinet_api::auth::password::hash_password("BrandNewPass123!").unwrap();
    sqlx::query("UPDATE user_credentials SET password_hash = $1 WHERE user_id = $2")
        .bind(&new_hash)
        .bind(uid)
        .execute(&mut *blocker)
        .await
        .unwrap();
    blocker.commit().await.unwrap();

    let resp = login_task.await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    let active_tokens: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM refresh_tokens WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(uid)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        active_tokens, 0,
        "stale login must not insert any refresh token"
    );
}

// F25: Signing out with an already-rotated refresh cookie revokes all active sessions and bumps token_version.
#[sqlx::test(migrations = "./migrations")]
async fn logout_with_already_rotated_cookie_revokes_all_user_sessions(pool: sqlx::PgPool) {
    let (app, _state) = common::test_app(pool.clone());
    let uid = common::create_local_user(
        &pool,
        "rotated-logout@example.com",
        "Rotated Logout",
        "LogoutPass123!",
        Role::Operator,
        true,
    )
    .await;

    let login = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default",
            "email": "rotated-logout@example.com",
            "password": "LogoutPass123!"
        })),
        None,
        None,
    )
    .await;
    let (status, headers, _) = common::read_response_json(login).await;
    assert_eq!(status, StatusCode::OK);
    let original_cookie = common::extract_cookie_value(&headers, "kinet_refresh").unwrap();

    // Attacker rotates the copied cookie first, obtaining a fresh successor cookie and access token.
    let attacker_refresh = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={original_cookie}")),
    )
    .await;
    let (r_status, r_headers, r_body) = common::read_response_json(attacker_refresh).await;
    assert_eq!(r_status, StatusCode::OK);
    let attacker_cookie = common::extract_cookie_value(&r_headers, "kinet_refresh").unwrap();
    let attacker_bearer = format!("Bearer {}", r_body["access_token"].as_str().unwrap());

    // Victim signs out using the now-revoked original cookie.
    let logout_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/logout",
        None,
        None,
        Some(&format!("kinet_refresh={original_cookie}")),
    )
    .await;
    assert_eq!(logout_resp.status(), StatusCode::NO_CONTENT);

    // Both the attacker's rotated refresh cookie and access token must be dead immediately.
    let attacker_retry_refresh = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={attacker_cookie}")),
    )
    .await;
    assert_eq!(attacker_retry_refresh.status(), StatusCode::UNAUTHORIZED);

    let (attacker_me, _) =
        common::call(&app, Method::GET, "/api/v1/auth/me", None, &attacker_bearer).await;
    assert_eq!(attacker_me, StatusCode::UNAUTHORIZED);

    let remaining: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM refresh_tokens WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(uid)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(remaining, 0);
}

// F34 (server): Even if DB revocation fails during logout, the error response still clears the cookie.
#[tokio::test]
async fn logout_still_sends_clearing_cookie_when_db_revocation_fails() {
    let config = Config::for_test("postgres://kinet:kinet@127.0.0.1:1/kinet");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .acquire_timeout(std::time::Duration::from_millis(200))
        .connect_lazy(&config.database_url)
        .expect("lazy pool");
    let (app, _state) = common::test_app_with_config(pool, config);

    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/logout",
        None,
        None,
        Some("kinet_refresh=some-opaque-token"),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let set_cookies = common::extract_set_cookies(resp.headers());
    let cleared = set_cookies
        .iter()
        .find(|c| c.starts_with("kinet_refresh="))
        .expect("failed logout must still include clearing Set-Cookie header");
    assert!(cleared.contains("Max-Age=0"), "got: {cleared}");
}

// F44: rotate_session locks `users` before `refresh_tokens`, serializing rotations and revocations cleanly.
#[sqlx::test(migrations = "./migrations")]
async fn rotate_session_locks_users_before_refresh_tokens(pool: sqlx::PgPool) {
    let (app, _state) = common::test_app(pool.clone());
    let uid = common::create_local_user(
        &pool,
        "lock-order@example.com",
        "Lock Order",
        "LockOrderPass123!",
        Role::Operator,
        true,
    )
    .await;

    let login = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default",
            "email": "lock-order@example.com",
            "password": "LockOrderPass123!"
        })),
        None,
        None,
    )
    .await;
    let (status, headers, _) = common::read_response_json(login).await;
    assert_eq!(status, StatusCode::OK);
    let cookie = common::extract_cookie_value(&headers, "kinet_refresh").unwrap();

    // Hold FOR UPDATE on the user row, then fire a refresh request.
    let mut holder = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(uid)
        .execute(&mut *holder)
        .await
        .unwrap();

    let refresh_task = {
        let app = app.clone();
        let cookie_hdr = format!("kinet_refresh={cookie}");
        tokio::spawn(async move {
            common::send_request(
                &app,
                Method::POST,
                "/api/v1/auth/refresh",
                None,
                None,
                Some(&cookie_hdr),
            )
            .await
        })
    };

    let blocked = "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
                   WHERE datname = current_database() AND wait_event_type = 'Lock')";
    for attempt in 0.. {
        assert!(attempt < 200, "refresh never blocked on users lock");
        if sqlx::query_scalar(blocked).fetch_one(&pool).await.unwrap() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    // While refresh is waiting on `users`, it must NOT hold a lock on `refresh_tokens`.
    let token_hash = hex::encode(Sha256::digest(cookie.as_bytes()));
    sqlx::query("SELECT id FROM refresh_tokens WHERE token_hash = $1 FOR UPDATE NOWAIT")
        .bind(&token_hash)
        .execute(&mut *holder)
        .await
        .expect("waiting rotate_session must not lock refresh_tokens before users");

    holder.commit().await.unwrap();
    let resp = refresh_task.await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

fn test_png_bytes(width: u32, height: u32) -> Vec<u8> {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageBuffer, ImageEncoder, Rgba};

    let img = ImageBuffer::from_fn(width, height, |x, y| {
        Rgba([(x % 256) as u8, (y % 256) as u8, 180, 255])
    });
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(img.as_raw(), width, height, ExtendedColorType::Rgba8)
        .expect("encode test PNG");
    out
}

fn test_jpeg_with_exif_gps(width: u32, height: u32, gps_marker: &[u8]) -> Vec<u8> {
    use image::codecs::jpeg::JpegEncoder;
    use image::{ExtendedColorType, ImageBuffer, ImageEncoder, Rgb};

    let img = ImageBuffer::from_fn(width, height, |x, y| {
        Rgb([(x % 256) as u8, (y % 256) as u8, 96])
    });
    let mut clean = Vec::new();
    JpegEncoder::new_with_quality(&mut clean, 90)
        .write_image(img.as_raw(), width, height, ExtendedColorType::Rgb8)
        .expect("encode test JPEG");

    // Minimal little-endian TIFF header + IFD0 carrying ImageDescription (GPS secret)
    // and Orientation = 6 (Rotate 90 degrees clockwise).
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II");
    tiff.extend_from_slice(&42u16.to_le_bytes());
    tiff.extend_from_slice(&8u32.to_le_bytes());

    let mut desc = gps_marker.to_vec();
    desc.push(0);
    let desc_offset: u32 = 8 + 2 + (2 * 12) + 4;

    tiff.extend_from_slice(&2u16.to_le_bytes());
    tiff.extend_from_slice(&0x010Eu16.to_le_bytes());
    tiff.extend_from_slice(&2u16.to_le_bytes());
    tiff.extend_from_slice(&(desc.len() as u32).to_le_bytes());
    tiff.extend_from_slice(&desc_offset.to_le_bytes());

    tiff.extend_from_slice(&0x0112u16.to_le_bytes());
    tiff.extend_from_slice(&3u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&6u16.to_le_bytes());
    tiff.extend_from_slice(&0u16.to_le_bytes());

    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff.extend_from_slice(&desc);

    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(&tiff);
    let seg_len = (app1.len() + 2) as u16;

    let mut out = Vec::with_capacity(clean.len() + app1.len() + 4);
    out.extend_from_slice(&clean[..2]);
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&seg_len.to_be_bytes());
    out.extend_from_slice(&app1);
    out.extend_from_slice(&clean[2..]);
    out
}

#[sqlx::test(migrations = "./migrations")]
async fn custom_avatar_strips_exif_gps_on_upload_and_legacy_read(pool: sqlx::PgPool) {
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    let (app, state) = common::test_app(pool.clone());
    let op_id = common::create_local_user(
        &pool,
        "exif-op@example.com",
        "Exif Operator",
        "OpPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let legacy_user_id = common::create_local_user(
        &pool,
        "legacy-exif@example.com",
        "Legacy Exif User",
        "OpPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let op_bearer = common::bearer_for(&state, op_id, Role::Operator);

    let gps_secret = b"GPS:35.6895N,139.6917E-PRIVATE";
    let jpeg_with_exif = test_jpeg_with_exif_gps(400, 200, gps_secret);
    assert!(jpeg_with_exif
        .windows(gps_secret.len())
        .any(|w| w == gps_secret));

    // Upload JPEG with EXIF orientation=6 and GPS bytes
    let up_resp = app
        .clone()
        .oneshot(multipart_avatar_request(
            Method::PUT,
            "/api/v1/auth/me/avatar",
            &op_bearer,
            "photo.jpg",
            "image/jpeg",
            &jpeg_with_exif,
        ))
        .await
        .unwrap();
    let (up_status, _, up_body) = common::read_response_json(up_resp).await;
    assert_eq!(up_status, StatusCode::OK, "upload exif jpeg: {up_body}");

    // Download via GET /api/v1/users/{id}/avatar and verify EXIF/GPS are gone,
    // EXIF orientation was applied + resized to <= 256x256, and cache headers forbid reuse.
    let get_resp = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/users/{op_id}/avatar"),
        None,
        Some(&op_bearer),
        None,
    )
    .await;
    assert_eq!(get_resp.status(), StatusCode::OK);
    assert_eq!(
        get_resp
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("image/jpeg")
    );
    assert_eq!(
        get_resp
            .headers()
            .get(axum::http::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("private, no-store")
    );
    assert_eq!(
        get_resp
            .headers()
            .get(axum::http::header::VARY)
            .and_then(|v| v.to_str().ok()),
        Some("Authorization")
    );
    let served = get_resp.into_body().collect().await.unwrap().to_bytes();
    assert!(
        !served.windows(gps_secret.len()).any(|w| w == gps_secret),
        "downloaded avatar must not contain GPS metadata"
    );
    assert!(
        !served.windows(4).any(|w| w == b"Exif"),
        "downloaded avatar must not contain EXIF marker"
    );
    let decoded =
        image::ImageReader::with_format(std::io::Cursor::new(&served), image::ImageFormat::Jpeg)
            .decode()
            .expect("downloaded avatar must decode as valid JPEG");
    // 400x200 rotated 90 CW -> 200x400, then resized to fit within 256x256 -> 128x256.
    assert_eq!((decoded.width(), decoded.height()), (128, 256));

    // Legacy row already in DB with EXIF/GPS is sanitized before serving and lazily cleaned.
    sqlx::query(
        "INSERT INTO user_avatars (user_id, content_type, data, created_at, updated_at)
         VALUES ($1, 'image/jpeg', $2, NOW(), NOW())",
    )
    .bind(legacy_user_id)
    .bind(&jpeg_with_exif)
    .execute(&pool)
    .await
    .unwrap();

    let legacy_resp = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/users/{legacy_user_id}/avatar"),
        None,
        Some(&op_bearer),
        None,
    )
    .await;
    assert_eq!(legacy_resp.status(), StatusCode::OK);
    let legacy_served = legacy_resp.into_body().collect().await.unwrap().to_bytes();
    assert!(
        !legacy_served
            .windows(gps_secret.len())
            .any(|w| w == gps_secret),
        "legacy avatar response must strip GPS metadata"
    );
    assert!(!legacy_served.windows(4).any(|w| w == b"Exif"));
}

#[sqlx::test(migrations = "./migrations")]
async fn custom_avatar_upload_enforces_concurrency_limits(pool: sqlx::PgPool) {
    use std::sync::Arc;
    use std::time::Duration;
    use tower::ServiceExt;

    let (_app, mut state) = common::test_app(pool.clone());
    let limiter = Arc::new(
        kinet_api::users::avatar::AvatarUploadLimiter::with_timeouts(
            1,
            Duration::from_millis(50),
            Duration::from_secs(5),
        ),
    );
    state.avatar_uploads = Arc::clone(&limiter);
    let app = kinet_api::build_router(state.clone());

    let user_a = common::create_local_user(
        &pool,
        "limit-a@example.com",
        "Limit A",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;
    let user_b = common::create_local_user(
        &pool,
        "limit-b@example.com",
        "Limit B",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;
    let bearer_a = common::bearer_for(&state, user_a, Role::Requester);
    let bearer_b = common::bearer_for(&state, user_b, Role::Requester);
    let png = test_png_bytes(8, 8);

    // Hold the single global permit under user_a.
    let permit = limiter.acquire(user_a).await.expect("acquire permit");

    // A second concurrent upload by user_a fails immediately with 429 + Retry-After.
    let dup_resp = app
        .clone()
        .oneshot(multipart_avatar_request(
            Method::PUT,
            "/api/v1/auth/me/avatar",
            &bearer_a,
            "a.png",
            "image/png",
            &png,
        ))
        .await
        .unwrap();
    assert_eq!(dup_resp.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(dup_resp
        .headers()
        .get(axum::http::header::RETRY_AFTER)
        .is_some());

    // Another user hits global concurrency exhaustion -> 503 + Retry-After.
    let busy_resp = app
        .clone()
        .oneshot(multipart_avatar_request(
            Method::PUT,
            "/api/v1/auth/me/avatar",
            &bearer_b,
            "b.png",
            "image/png",
            &png,
        ))
        .await
        .unwrap();
    assert_eq!(busy_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(busy_resp
        .headers()
        .get(axum::http::header::RETRY_AFTER)
        .is_some());

    // Releasing the permit allows user_b to upload cleanly.
    drop(permit);
    let ok_resp = app
        .clone()
        .oneshot(multipart_avatar_request(
            Method::PUT,
            "/api/v1/auth/me/avatar",
            &bearer_b,
            "b.png",
            "image/png",
            &png,
        ))
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);
}
