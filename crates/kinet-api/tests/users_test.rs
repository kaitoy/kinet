mod common;

use axum::http::{Method, StatusCode};
use kinet_api::auth::Role;
use serde_json::json;
use uuid::Uuid;

async fn login_and_get_refresh_cookie(
    app: &axum::Router,
    email: &str,
    password: &str,
) -> (StatusCode, Option<String>, serde_json::Value) {
    let resp = common::send_request(
        app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({
            "tenant": "default", "email": email,
            "password": password,
        })),
        None,
        None,
    )
    .await;
    let (status, headers, body) = common::read_response_json(resp).await;
    let cookie = common::extract_cookie_value(&headers, "kinet_refresh");
    (status, cookie, body)
}

async fn count_active_refresh_tokens(pool: &sqlx::PgPool, user_id: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM refresh_tokens WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await
    .expect("count active refresh tokens")
}

#[sqlx::test(migrations = "./migrations")]
async fn users_endpoints_enforce_admin_only_authorization(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let admin_id = common::create_local_user(
        &pool,
        "admin@example.com",
        "Admin One",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let ops_id = common::create_local_user(
        &pool,
        "ops@example.com",
        "Ops One",
        "OpsPass123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req@example.com",
        "Requester One",
        "ReqPass123!",
        Role::Requester,
        true,
    )
    .await;
    let target_id = common::create_local_user(
        &pool,
        "target@example.com",
        "Target User",
        "TargetPass123!",
        Role::Requester,
        true,
    )
    .await;

    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);
    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);
    let req_auth = common::bearer_for(&state, req_id, Role::Requester);

    let create_payload = json!({
        "display_name": "Created By Admin",
        "email": "created-authz@example.com",
        "role": "operator",
        "password": "StrongPassword123!"
    });
    let update_payload = json!({ "display_name": "Target Updated" });
    let reset_payload = json!({ "password": "NewStrongPassword123!" });

    let update_path = format!("/api/v1/users/{target_id}");
    let reset_path = format!("/api/v1/users/{target_id}/reset-password");

    let cases: [(Method, &str, Option<serde_json::Value>); 4] = [
        (Method::GET, "/api/v1/users", None),
        (Method::POST, "/api/v1/users", Some(create_payload.clone())),
        (Method::PATCH, &update_path, Some(update_payload.clone())),
        (Method::POST, &reset_path, Some(reset_payload.clone())),
    ];

    for (method, path, body) in &cases {
        let unauth =
            common::send_request(&app, method.clone(), path, body.clone(), None, None).await;
        assert_eq!(
            unauth.status(),
            StatusCode::UNAUTHORIZED,
            "unauthenticated {method} {path} must return 401"
        );

        let req_resp = common::send_request(
            &app,
            method.clone(),
            path,
            body.clone(),
            Some(&req_auth),
            None,
        )
        .await;
        assert_eq!(
            req_resp.status(),
            StatusCode::FORBIDDEN,
            "requester {method} {path} must return 403"
        );

        let ops_resp = common::send_request(
            &app,
            method.clone(),
            path,
            body.clone(),
            Some(&ops_auth),
            None,
        )
        .await;
        assert_eq!(
            ops_resp.status(),
            StatusCode::FORBIDDEN,
            "operator {method} {path} must return 403"
        );
    }

    // Admin succeeds across all 4 /api/v1/users* endpoints
    let list_resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/users",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (list_status, _, list_body) = common::read_response_json(list_resp).await;
    assert_eq!(list_status, StatusCode::OK, "list body: {list_body}");
    assert_eq!(list_body["total"], 4);

    let create_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(create_payload),
        Some(&admin_auth),
        None,
    )
    .await;
    let (create_status, _, create_body) = common::read_response_json(create_resp).await;
    assert_eq!(
        create_status,
        StatusCode::CREATED,
        "create body: {create_body}"
    );
    assert!(create_body.get("password_hash").is_none());

    let patch_resp = common::send_request(
        &app,
        Method::PATCH,
        &update_path,
        Some(update_payload),
        Some(&admin_auth),
        None,
    )
    .await;
    let (patch_status, _, patch_body) = common::read_response_json(patch_resp).await;
    assert_eq!(patch_status, StatusCode::OK, "patch body: {patch_body}");
    assert_eq!(patch_body["display_name"], "Target Updated");

    let reset_resp = common::send_request(
        &app,
        Method::POST,
        &reset_path,
        Some(reset_payload),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(reset_resp.status(), StatusCode::NO_CONTENT);

    // Admin also retains full operator access on workbench endpoints
    let search_resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/tickets/search",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(search_resp.status(), StatusCode::OK);

    let sync_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({ "ops": [] })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(sync_resp.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn list_users_supports_search_filters_pagination_and_wildcard_escaping(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let admin_id = common::create_local_user(
        &pool,
        "admin-list@example.com",
        "List Admin",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    let u1 = common::create_local_user(
        &pool,
        "ops100@example.com",
        "Ops 100%",
        "UserPass123!",
        Role::Operator,
        true,
    )
    .await;
    let u2 = common::create_local_user(
        &pool,
        "ops1000@example.com",
        "Ops 1000",
        "UserPass123!",
        Role::Operator,
        false,
    )
    .await;
    let u3 = common::create_local_user(
        &pool,
        "ops_1@example.com",
        "Underscore Operator",
        "UserPass123!",
        Role::Operator,
        true,
    )
    .await;
    let u4 = common::create_local_user(
        &pool,
        "opsX1@example.com",
        "Letter Operator",
        "UserPass123!",
        Role::Requester,
        true,
    )
    .await;

    // Assign deterministic created_at timestamps so ORDER BY created_at DESC, id DESC is unambiguous
    for (idx, uid) in [admin_id, u1, u2, u3, u4].into_iter().enumerate() {
        sqlx::query(
            "UPDATE users SET created_at = NOW() + make_interval(secs => $2) WHERE id = $1",
        )
        .bind(uid)
        .bind((idx as i32) * 10)
        .execute(&pool)
        .await
        .unwrap();
    }

    // Search by display_name with literal '%' escaped (`q=100%`)
    let pct_resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/users?q=name_or_email:like:100%25",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (pct_status, _, pct_body) = common::read_response_json(pct_resp).await;
    assert_eq!(pct_status, StatusCode::OK, "pct body: {pct_body}");
    assert_eq!(pct_body["total"], 1);
    let pct_items = pct_body["items"].as_array().unwrap();
    assert_eq!(pct_items.len(), 1);
    assert_eq!(pct_items[0]["display_name"], "Ops 100%");

    // Search by email with literal '_' escaped (`q=ops_1`)
    let underscore_resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/users?q=name_or_email:like:ops_1",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (us_status, _, us_body) = common::read_response_json(underscore_resp).await;
    assert_eq!(us_status, StatusCode::OK, "underscore body: {us_body}");
    assert_eq!(us_body["total"], 1);
    let us_items = us_body["items"].as_array().unwrap();
    assert_eq!(us_items.len(), 1);
    assert_eq!(us_items[0]["email"], "ops_1@example.com");

    // Default limit=20 and offset=0 when omitted
    let default_resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/users",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (def_status, _, def_body) = common::read_response_json(default_resp).await;
    assert_eq!(def_status, StatusCode::OK);
    assert_eq!(def_body["limit"], 20);
    assert_eq!(def_body["offset"], 0);
    assert_eq!(def_body["total"], 5);

    // Search by display_name substring case-insensitively
    let name_resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/users?q=name_or_email:like:UNDERSCORE",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (name_status, _, name_body) = common::read_response_json(name_resp).await;
    assert_eq!(name_status, StatusCode::OK);
    assert_eq!(name_body["total"], 1);
    assert_eq!(name_body["items"][0]["id"], u3.to_string());

    // Filter by role and is_active
    let ops_active_resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/users?q=role:eq:operator&q=is_active:eq:true",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (oa_status, _, oa_body) = common::read_response_json(ops_active_resp).await;
    assert_eq!(oa_status, StatusCode::OK);
    assert_eq!(oa_body["total"], 2);
    assert_eq!(oa_body["items"][0]["id"], u3.to_string());
    assert_eq!(oa_body["items"][1]["id"], u1.to_string());

    let inactive_resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/users?q=is_active:eq:false",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (in_status, _, in_body) = common::read_response_json(inactive_resp).await;
    assert_eq!(in_status, StatusCode::OK);
    assert_eq!(in_body["total"], 1);
    assert_eq!(in_body["items"][0]["id"], u2.to_string());

    let req_resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/users?q=role:eq:requester",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (rq_status, _, rq_body) = common::read_response_json(req_resp).await;
    assert_eq!(rq_status, StatusCode::OK);
    assert_eq!(rq_body["total"], 1);
    assert_eq!(rq_body["items"][0]["id"], u4.to_string());

    // Pagination defaults and explicit limit/offset
    let page1_resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/users?limit=2&offset=0",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (p1_status, _, p1_body) = common::read_response_json(page1_resp).await;
    assert_eq!(p1_status, StatusCode::OK);
    assert_eq!(p1_body["total"], 5);
    assert_eq!(p1_body["limit"], 2);
    assert_eq!(p1_body["offset"], 0);
    assert_eq!(p1_body["items"][0]["id"], u4.to_string());
    assert_eq!(p1_body["items"][1]["id"], u3.to_string());

    let page2_resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/users?limit=2&offset=2",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (p2_status, _, p2_body) = common::read_response_json(page2_resp).await;
    assert_eq!(p2_status, StatusCode::OK);
    assert_eq!(p2_body["total"], 5);
    assert_eq!(p2_body["limit"], 2);
    assert_eq!(p2_body["offset"], 2);
    assert_eq!(p2_body["items"][0]["id"], u2.to_string());
    assert_eq!(p2_body["items"][1]["id"], u1.to_string());

    // Search by display_name with literal '\' escaped (`q=\`)
    let _u5 = common::create_local_user(
        &pool,
        "backslash@example.com",
        r"Backslash\Operator",
        "UserPass123!",
        Role::Operator,
        true,
    )
    .await;
    let backslash_resp = common::send_request(
        &app,
        Method::GET,
        "/api/v1/users?q=name_or_email:like:%5C",
        None,
        Some(&admin_auth),
        None,
    )
    .await;
    let (bs_status, _, bs_body) = common::read_response_json(backslash_resp).await;
    assert_eq!(bs_status, StatusCode::OK, "backslash body: {bs_body}");
    assert_eq!(bs_body["total"], 1);
    let bs_items = bs_body["items"].as_array().unwrap();
    assert_eq!(bs_items.len(), 1);
    assert_eq!(bs_items[0]["display_name"], r"Backslash\Operator");

    // Validation errors -> 400
    for invalid_query in [
        "/api/v1/users?q=role:eq:superadmin",
        "/api/v1/users?role=admin",
        "/api/v1/users?limit=0",
        "/api/v1/users?limit=1001",
        "/api/v1/users?offset=-1",
    ] {
        let resp = common::send_request(
            &app,
            Method::GET,
            invalid_query,
            None,
            Some(&admin_auth),
            None,
        )
        .await;
        assert_eq!(
            resp.status(),
            StatusCode::BAD_REQUEST,
            "expected 400 for {invalid_query}"
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn create_user_hashes_password_links_shadow_tickets_and_enforces_validation(
    pool: sqlx::PgPool,
) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin-create@example.com",
        "Admin Creator",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    // Seed shadow ticket for requester created below
    let shadow_ticket_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, status, requester_email, tenant_id)
         VALUES ($1, 'INQ-501', 'inquiry', 'Email provisioning', 'new', '  New.Requester@Example.COM ', '01950000-0000-7000-8000-000000000001')",
    )
    .bind(shadow_ticket_id)
    .execute(&pool)
    .await
    .unwrap();

    // Create admin, operator, and requester
    let accounts = [
        (
            "New Admin",
            "  new.admin@Example.COM ",
            "admin",
            "AdminSecret123!",
        ),
        (
            "New Operator",
            "new.operator@example.com",
            "operator",
            "OperatorSecret123!",
        ),
        (
            "  New Requester  ",
            "  new.requester@example.com ",
            "requester",
            "RequesterSecret123!",
        ),
    ];

    let mut created_req_id = None;
    for (display_name, email, role, password) in accounts {
        let resp = common::send_request(
            &app,
            Method::POST,
            "/api/v1/users",
            Some(json!({
                "display_name": display_name,
                "email": email,
                "role": role,
                "password": password,
            })),
            Some(&admin_auth),
            None,
        )
        .await;
        let (status, _, body) = common::read_response_json(resp).await;
        assert_eq!(status, StatusCode::CREATED, "create {role} body: {body}");
        assert_eq!(body["display_name"], display_name.trim());
        assert_eq!(body["email"], email.trim().to_lowercase());
        assert_eq!(body["role"], role);
        assert_eq!(body["is_active"], true);
        assert!(body.get("password_hash").is_none());
        assert!(body["created_at"].is_string());
        assert!(body["updated_at"].is_string());

        if role == "requester" {
            created_req_id = Some(Uuid::parse_str(body["id"].as_str().unwrap()).unwrap());
        }

        // Verify login succeeds with created credentials
        let (login_status, _, login_body) =
            login_and_get_refresh_cookie(&app, email.trim(), password).await;
        assert_eq!(
            login_status,
            StatusCode::OK,
            "login for created {role}: {login_body}"
        );
        assert_eq!(login_body["user"]["role"], role);
    }

    // Shadow ticket must be linked to the newly created requester
    let linked_requester_id: Option<Uuid> =
        sqlx::query_scalar("SELECT requester_id FROM tickets WHERE id = $1")
            .bind(shadow_ticket_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(linked_requester_id, created_req_id);

    // Validation rejections -> 400
    let too_long_name = "x".repeat(201);
    let oversized_password = "p".repeat(1025);
    let invalid_payloads = [
        json!({
            "display_name": "Short Pass",
            "email": "short@example.com",
            "role": "requester",
            "password": "1234567"
        }),
        json!({
            "display_name": "Oversized Pass",
            "email": "oversized@example.com",
            "role": "requester",
            "password": oversized_password
        }),
        json!({
            "display_name": "Bad Email 1",
            "email": "not-an-email",
            "role": "requester",
            "password": "ValidPassword123!"
        }),
        json!({
            "display_name": "Bad Email 2",
            "email": "@example.com",
            "role": "requester",
            "password": "ValidPassword123!"
        }),
        json!({
            "display_name": "Bad Email 3",
            "email": "user@",
            "role": "requester",
            "password": "ValidPassword123!"
        }),
        json!({
            "display_name": "Bad Email 4",
            "email": "a b@example.com",
            "role": "requester",
            "password": "ValidPassword123!"
        }),
        json!({
            "display_name": "Bad Email 5",
            "email": "a@b@example.com",
            "role": "requester",
            "password": "ValidPassword123!"
        }),
        json!({
            "display_name": "Bad Email 6",
            "email": "a<victim@example.com>",
            "role": "requester",
            "password": "ValidPassword123!"
        }),
        json!({
            "display_name": "   ",
            "email": "emptyname@example.com",
            "role": "requester",
            "password": "ValidPassword123!"
        }),
        json!({
            "display_name": too_long_name,
            "email": "longname@example.com",
            "role": "requester",
            "password": "ValidPassword123!"
        }),
        json!({
            "display_name": "Bad Role",
            "email": "badrole@example.com",
            "role": "superadmin",
            "password": "ValidPassword123!"
        }),
    ];

    for payload in invalid_payloads {
        let resp = common::send_request(
            &app,
            Method::POST,
            "/api/v1/users",
            Some(payload.clone()),
            Some(&admin_auth),
            None,
        )
        .await;
        assert_eq!(
            resp.status(),
            StatusCode::BAD_REQUEST,
            "expected 400 for payload {payload}"
        );
    }

    // Case-insensitive duplicate email -> 409 Conflict
    let dup_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(json!({
            "display_name": "Dup User",
            "email": "  NEW.OPERATOR@Example.COM ",
            "role": "operator",
            "password": "ValidPassword123!"
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(dup_resp.status(), StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn update_user_handles_metadata_case_insensitive_email_and_not_found(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin-upd@example.com",
        "Admin Updater",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let user_a = common::create_local_user(
        &pool,
        "alice@example.com",
        "Alice Original",
        "AlicePass123!",
        Role::Requester,
        true,
    )
    .await;
    let _user_b = common::create_local_user(
        &pool,
        "bob@example.com",
        "Bob Existing",
        "BobPass123!",
        Role::Operator,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    // Updating display_name while passing user's own email with different casing/whitespace -> 200 (no self-collision)
    let self_email_resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{user_a}"),
        Some(json!({
            "display_name": "  Alice Renamed ",
            "email": "  ALICE@Example.COM  "
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (se_status, _, se_body) = common::read_response_json(self_email_resp).await;
    assert_eq!(se_status, StatusCode::OK, "self email body: {se_body}");
    assert_eq!(se_body["display_name"], "Alice Renamed");
    assert_eq!(se_body["email"], "alice@example.com");

    // Updating email to another user's email with different casing/whitespace -> 409 Conflict
    let collision_resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{user_a}"),
        Some(json!({
            "email": "  BOB@Example.Com "
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(collision_resp.status(), StatusCode::CONFLICT);

    // Seed shadow ticket for Alice's upcoming new email, then update email + role + is_active
    let shadow_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, status, requester_email, tenant_id)
         VALUES ($1, 'REQ-777', 'request', 'Hardware refresh', 'new', ' Alice.New@Example.COM ', '01950000-0000-7000-8000-000000000001')",
    )
    .bind(shadow_id)
    .execute(&pool)
    .await
    .unwrap();

    let full_patch_resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{user_a}"),
        Some(json!({
            "display_name": "Alice Promoted",
            "email": "  alice.new@EXAMPLE.com ",
            "role": "operator",
            "is_active": false
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (fp_status, _, fp_body) = common::read_response_json(full_patch_resp).await;
    assert_eq!(fp_status, StatusCode::OK, "full patch body: {fp_body}");
    assert_eq!(fp_body["display_name"], "Alice Promoted");
    assert_eq!(fp_body["email"], "alice.new@example.com");
    assert_eq!(fp_body["role"], "operator");
    assert_eq!(fp_body["is_active"], false);

    let linked_requester: Option<Uuid> =
        sqlx::query_scalar("SELECT requester_id FROM tickets WHERE id = $1")
            .bind(shadow_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(linked_requester, Some(user_a));

    // Empty `{}` patch and invalid field patches -> 400 Bad Request
    let empty_resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{user_a}"),
        Some(json!({})),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(empty_resp.status(), StatusCode::BAD_REQUEST);

    for invalid_patch in [
        json!({ "display_name": "   " }),
        json!({ "display_name": "x".repeat(201) }),
        json!({ "email": "not-an-email" }),
        json!({ "role": "superadmin" }),
    ] {
        let resp = common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/users/{user_a}"),
            Some(invalid_patch.clone()),
            Some(&admin_auth),
            None,
        )
        .await;
        assert_eq!(
            resp.status(),
            StatusCode::BAD_REQUEST,
            "expected 400 for patch {invalid_patch}"
        );
    }

    // Unknown UUID -> 404 Not Found
    let unknown_resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{}", Uuid::now_v7()),
        Some(json!({ "display_name": "Nobody" })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(unknown_resp.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn self_lockout_prevents_deactivating_or_demoting_last_active_admin(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let active_admin = common::create_local_user(
        &pool,
        "sole-admin@example.com",
        "Sole Active Admin",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let inactive_admin = common::create_local_user(
        &pool,
        "inactive-admin@example.com",
        "Inactive Admin",
        "AdminPass123!",
        Role::Admin,
        false,
    )
    .await;
    let admin_auth = common::bearer_for(&state, active_admin, Role::Admin);

    // Deactivating the sole active admin returns 409 Conflict
    let deactivate_resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{active_admin}"),
        Some(json!({ "is_active": false })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (deact_status, _, deact_body) = common::read_response_json(deactivate_resp).await;
    assert_eq!(deact_status, StatusCode::CONFLICT, "body: {deact_body}");
    assert_eq!(deact_body["code"], "conflict");
    assert_eq!(
        deact_body["message"],
        "Cannot deactivate or demote the last active admin user"
    );

    // Demoting the sole active admin to operator or requester returns 409 Conflict
    for target_role in ["operator", "requester"] {
        let demote_resp = common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/users/{active_admin}"),
            Some(json!({ "role": target_role })),
            Some(&admin_auth),
            None,
        )
        .await;
        let (dem_status, _, dem_body) = common::read_response_json(demote_resp).await;
        assert_eq!(
            dem_status,
            StatusCode::CONFLICT,
            "demoting to {target_role} body: {dem_body}"
        );
        assert_eq!(dem_body["code"], "conflict");
    }

    // Metadata updates on the sole active admin still succeed
    let meta_resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{active_admin}"),
        Some(json!({ "display_name": "Sole Admin Renamed" })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(meta_resp.status(), StatusCode::OK);

    // Activate the second admin -> now two active admins exist
    let activate_second = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{inactive_admin}"),
        Some(json!({ "is_active": true })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(activate_second.status(), StatusCode::OK);

    // Now demoting the first admin succeeds (200 OK)
    let demote_ok = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{active_admin}"),
        Some(json!({ "role": "operator" })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(demote_ok.status(), StatusCode::OK);

    // Re-promote first admin and deactivate second admin to verify deactivation also succeeds with 2 active admins
    let second_admin_auth = common::bearer_for(&state, inactive_admin, Role::Admin);
    let repromote = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{active_admin}"),
        Some(json!({ "role": "admin" })),
        Some(&second_admin_auth),
        None,
    )
    .await;
    assert_eq!(repromote.status(), StatusCode::OK);

    let deactivate_ok = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{active_admin}"),
        Some(json!({ "is_active": false })),
        Some(&second_admin_auth),
        None,
    )
    .await;
    assert_eq!(deactivate_ok.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn deactivation_role_downgrade_and_password_reset_revoke_refresh_tokens(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let primary_admin = common::create_local_user(
        &pool,
        "primary-admin@example.com",
        "Primary Admin",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let secondary_admin = common::create_local_user(
        &pool,
        "secondary-admin@example.com",
        "Secondary Admin",
        "SecondaryPass123!",
        Role::Admin,
        true,
    )
    .await;
    let ops_user = common::create_local_user(
        &pool,
        "ops-revoke@example.com",
        "Ops Revoke",
        "OpsPass123!",
        Role::Operator,
        true,
    )
    .await;
    let req_user = common::create_local_user(
        &pool,
        "req-upgrade@example.com",
        "Req Upgrade",
        "ReqPass123!",
        Role::Requester,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, primary_admin, Role::Admin);

    // 1. Deactivating user revokes active refresh tokens and blocks login; re-activating allows login
    let (s1, cookie_ops_1, _) =
        login_and_get_refresh_cookie(&app, "ops-revoke@example.com", "OpsPass123!").await;
    assert_eq!(s1, StatusCode::OK);
    let cookie_ops_1 = cookie_ops_1.unwrap();
    assert_eq!(count_active_refresh_tokens(&pool, ops_user).await, 1);

    let deact_resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{ops_user}"),
        Some(json!({ "is_active": false })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(deact_resp.status(), StatusCode::OK);
    assert_eq!(count_active_refresh_tokens(&pool, ops_user).await, 0);

    let refresh_after_deact = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={cookie_ops_1}")),
    )
    .await;
    assert_eq!(refresh_after_deact.status(), StatusCode::UNAUTHORIZED);

    let (login_while_inactive, _, _) =
        login_and_get_refresh_cookie(&app, "ops-revoke@example.com", "OpsPass123!").await;
    assert_eq!(login_while_inactive, StatusCode::FORBIDDEN);

    let react_resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{ops_user}"),
        Some(json!({ "is_active": true })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(react_resp.status(), StatusCode::OK);

    let (login_after_react, cookie_ops_2, _) =
        login_and_get_refresh_cookie(&app, "ops-revoke@example.com", "OpsPass123!").await;
    assert_eq!(login_after_react, StatusCode::OK);
    let cookie_ops_2 = cookie_ops_2.unwrap();

    // 2. Downgrading admin -> operator and operator -> requester revokes active refresh tokens
    let (s2, cookie_sec_admin, _) =
        login_and_get_refresh_cookie(&app, "secondary-admin@example.com", "SecondaryPass123!")
            .await;
    assert_eq!(s2, StatusCode::OK);
    let cookie_sec_admin = cookie_sec_admin.unwrap();

    let downgrade_admin = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{secondary_admin}"),
        Some(json!({ "role": "operator" })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(downgrade_admin.status(), StatusCode::OK);
    assert_eq!(count_active_refresh_tokens(&pool, secondary_admin).await, 0);

    let sec_refresh = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={cookie_sec_admin}")),
    )
    .await;
    assert_eq!(sec_refresh.status(), StatusCode::UNAUTHORIZED);

    let downgrade_ops = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{ops_user}"),
        Some(json!({ "role": "requester" })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(downgrade_ops.status(), StatusCode::OK);
    assert_eq!(count_active_refresh_tokens(&pool, ops_user).await, 0);

    let ops_refresh = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={cookie_ops_2}")),
    )
    .await;
    assert_eq!(ops_refresh.status(), StatusCode::UNAUTHORIZED);

    // Upgrading requester -> operator preserves existing refresh token
    let (s3, cookie_req, _) =
        login_and_get_refresh_cookie(&app, "req-upgrade@example.com", "ReqPass123!").await;
    assert_eq!(s3, StatusCode::OK);
    let cookie_req = cookie_req.unwrap();

    let upgrade_req = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{req_user}"),
        Some(json!({ "role": "operator" })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(upgrade_req.status(), StatusCode::OK);
    assert_eq!(count_active_refresh_tokens(&pool, req_user).await, 1);

    let req_refresh = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={cookie_req}")),
    )
    .await;
    let (req_ref_status, req_ref_headers, req_ref_body) =
        common::read_response_json(req_refresh).await;
    assert_eq!(req_ref_status, StatusCode::OK, "body: {req_ref_body}");
    assert_eq!(req_ref_body["user"]["role"], "operator");
    let cookie_req_rotated =
        common::extract_cookie_value(&req_ref_headers, "kinet_refresh").unwrap();

    // 3. Resetting password returns 204, revokes active refresh tokens, invalidates old password, enables new password
    let reset_ok = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/users/{req_user}/reset-password"),
        Some(json!({ "password": "BrandNewPassword123!" })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(reset_ok.status(), StatusCode::NO_CONTENT);
    assert_eq!(count_active_refresh_tokens(&pool, req_user).await, 0);

    let refresh_after_reset = common::send_request(
        &app,
        Method::POST,
        "/api/v1/auth/refresh",
        None,
        None,
        Some(&format!("kinet_refresh={cookie_req_rotated}")),
    )
    .await;
    assert_eq!(refresh_after_reset.status(), StatusCode::UNAUTHORIZED);

    let (old_pw_status, _, _) =
        login_and_get_refresh_cookie(&app, "req-upgrade@example.com", "ReqPass123!").await;
    assert_eq!(old_pw_status, StatusCode::UNAUTHORIZED);

    let (new_pw_status, _, new_pw_body) =
        login_and_get_refresh_cookie(&app, "req-upgrade@example.com", "BrandNewPassword123!").await;
    assert_eq!(new_pw_status, StatusCode::OK);
    assert_eq!(new_pw_body["user"]["id"], req_user.to_string());

    // Rejects < 8-char password (400), > 1024-byte password (400), and unknown UUID (404)
    let short_reset = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/users/{req_user}/reset-password"),
        Some(json!({ "password": "short7" })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(short_reset.status(), StatusCode::BAD_REQUEST);

    let long_reset = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/users/{req_user}/reset-password"),
        Some(json!({ "password": "p".repeat(1025) })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(long_reset.status(), StatusCode::BAD_REQUEST);

    let unknown_reset = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/users/{}/reset-password", Uuid::now_v7()),
        Some(json!({ "password": "ValidPassword123!" })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(unknown_reset.status(), StatusCode::NOT_FOUND);

    // Succeeds for a user with no existing user_credentials row
    let no_cred_user = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, display_name, email, role, is_active, tenant_id)
         VALUES ($1, 'OIDC Only User', 'oidc-only@example.com', 'requester', TRUE, '01950000-0000-7000-8000-000000000001')",
    )
    .bind(no_cred_user)
    .execute(&pool)
    .await
    .unwrap();

    let no_cred_reset = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/users/{no_cred_user}/reset-password"),
        Some(json!({ "password": "ProvisionedPass123!" })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(no_cred_reset.status(), StatusCode::NO_CONTENT);

    let (no_cred_login, _, no_cred_body) =
        login_and_get_refresh_cookie(&app, "oidc-only@example.com", "ProvisionedPass123!").await;
    assert_eq!(no_cred_login, StatusCode::OK);
    assert_eq!(no_cred_body["user"]["id"], no_cred_user.to_string());
}

#[sqlx::test(migrations = "./migrations")]
async fn concurrent_admin_lockout_race_allows_only_one_deactivation_or_demotion(
    pool: sqlx::PgPool,
) {
    let (app, state) = common::test_app(pool.clone());
    let admin_one = common::create_local_user(
        &pool,
        "race-admin-1@example.com",
        "Race Admin One",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_two = common::create_local_user(
        &pool,
        "race-admin-2@example.com",
        "Race Admin Two",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;

    let auth_one = common::bearer_for(&state, admin_one, Role::Admin);
    let auth_two = common::bearer_for(&state, admin_two, Role::Admin);
    let path_one = format!("/api/v1/users/{admin_one}");
    let path_two = format!("/api/v1/users/{admin_two}");

    let (resp_one, resp_two) = tokio::join!(
        common::send_request(
            &app,
            Method::PATCH,
            &path_one,
            Some(json!({ "is_active": false })),
            Some(&auth_one),
            None,
        ),
        common::send_request(
            &app,
            Method::PATCH,
            &path_two,
            Some(json!({ "role": "operator" })),
            Some(&auth_two),
            None,
        ),
    );

    let mut statuses = [resp_one.status(), resp_two.status()];
    statuses.sort_by_key(|status| status.as_u16());
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::CONFLICT],
        "expected one 200 OK and one 409 Conflict, got {statuses:?}"
    );

    let remaining_active_admins: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE role = 'admin' AND is_active = TRUE")
            .fetch_one(&pool)
            .await
            .expect("count remaining active admins");
    assert_eq!(remaining_active_admins, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn list_users_supports_column_filters_and_sorting_and_rejects_invalid_params(
    pool: sqlx::PgPool,
) {
    let (app, state) = common::test_app(pool.clone());
    let admin = common::create_local_user(
        &pool,
        "zara-admin@example.com",
        "Zara Admin",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let _alice = common::create_local_user(
        &pool,
        "alice@corp.local",
        "Alice Operator",
        "UserPass123!",
        Role::Operator,
        true,
    )
    .await;
    let _bob = common::create_local_user(
        &pool,
        "bob@vendor.io",
        "Bob Requester",
        "UserPass123!",
        Role::Requester,
        false,
    )
    .await;

    let admin_auth = common::bearer_for(&state, admin, Role::Admin);

    // Filter by display_name column
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/users?q=display_name:like:Alice",
            None,
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["email"], "alice@corp.local");

    // Filter by email column
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/users?q=email:like:vendor.io",
            None,
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["display_name"], "Bob Requester");

    // Sort by display_name ascending
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/users?s=display_name",
            None,
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let names: Vec<&str> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["display_name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["Alice Operator", "Bob Requester", "Zara Admin"]);

    // Reject unknown sort fields and the former sort parameters -> 400
    for bad_url in [
        "/api/v1/users?s=password_hash",
        "/api/v1/users?sort_by=email",
    ] {
        let resp =
            common::send_request(&app, Method::GET, bad_url, None, Some(&admin_auth), None).await;
        assert_eq!(
            resp.status(),
            StatusCode::BAD_REQUEST,
            "expected 400 for {bad_url}"
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn admin_create_update_and_resolve_users_with_avatar_style(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin-av@example.com",
        "Admin Avatar",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    // Create user with avatar_style = "critter"
    let (cr_st, _, created) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/users",
            Some(json!({
                "display_name": "Critter Ops",
                "email": "critter-ops@example.com",
                "role": "operator",
                "password": "StrongPassword123!",
                "avatar_style": "critter"
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(cr_st, StatusCode::CREATED, "create: {created}");
    assert_eq!(created["avatar_style"], "critter");
    let target_id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();

    // Sign in as target user so an active refresh token exists
    let (login_st, _, _) =
        login_and_get_refresh_cookie(&app, "critter-ops@example.com", "StrongPassword123!").await;
    assert_eq!(login_st, StatusCode::OK);
    assert_eq!(count_active_refresh_tokens(&pool, target_id).await, 1);

    // Review Focus #2: PATCH with only avatar_style succeeds without revoking refresh tokens
    let (up_st, _, updated) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/users/{target_id}"),
            Some(json!({ "avatar_style": "emblem" })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(up_st, StatusCode::OK, "update: {updated}");
    assert_eq!(updated["avatar_style"], "emblem");
    assert_eq!(count_active_refresh_tokens(&pool, target_id).await, 1);

    // Review Focus #2: Empty PATCH payload {} still fails with 400 Bad Request
    let empty_resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{target_id}"),
        Some(json!({})),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(empty_resp.status(), StatusCode::BAD_REQUEST);

    // POST /api/v1/users/resolve-names includes avatar_style
    let (res_st, _, resolved) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/users/resolve-names",
            Some(json!({ "ids": [target_id] })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(res_st, StatusCode::OK, "resolve: {resolved}");
    assert_eq!(resolved[0]["id"], target_id.to_string());
    assert_eq!(resolved[0]["avatar_style"], "emblem");
}

#[sqlx::test(migrations = "./migrations")]
async fn update_user_returns_service_unavailable_on_lock_timeout(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin-lock-timeout@example.com",
        "Lock Timeout Admin",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let target_id = common::create_local_user(
        &pool,
        "target-lock-timeout@example.com",
        "Lock Timeout Target",
        "UserPass123!",
        Role::Operator,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);
    let path = format!("/api/v1/users/{target_id}");

    // Hold a conflicting row lock longer than update_user's 5s transaction-local lock_timeout.
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(target_id)
        .execute(&mut *blocker)
        .await
        .unwrap();

    let (status, _, body) = tokio::time::timeout(std::time::Duration::from_secs(12), async {
        let resp = common::send_request(
            &app,
            Method::PATCH,
            &path,
            Some(json!({ "is_active": false })),
            Some(&admin_auth),
            None,
        )
        .await;
        common::read_response_json(resp).await
    })
    .await
    .expect("update_user must fail fast on lock_timeout instead of hanging indefinitely");

    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "expected 503 Service Unavailable on lock timeout, got {status}: {body}"
    );
    assert_eq!(body["code"], "service_unavailable");

    // Once the lock is released, the same update succeeds normally.
    blocker.rollback().await.unwrap();
    let retry_resp = common::send_request(
        &app,
        Method::PATCH,
        &path,
        Some(json!({ "is_active": false })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (retry_status, _, retry_body) = common::read_response_json(retry_resp).await;
    assert_eq!(retry_status, StatusCode::OK, "retry: {retry_body}");
    assert_eq!(retry_body["is_active"], false);
}
