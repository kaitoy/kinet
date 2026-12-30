//! Super admins: tenant management, read-only browsing of one tenant, and impersonation.

mod common;

use axum::http::{Method, StatusCode};
use axum::Router;
use common::Session;
use kinet_api::auth::{Role, DEFAULT_TENANT_ID};
use kinet_api::AppState;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

const PASSWORD: &str = "PlatformPass123!";

async fn login(app: &Router, tenant: &str, email: &str) -> Session {
    Session::login(app, tenant, email, PASSWORD)
        .await
        .expect("login should succeed")
}

async fn setup(pool: &PgPool) -> (Router, AppState, Session) {
    let (app, state) = common::test_app(pool.clone());
    for (email, role) in [
        ("root@example.com", Role::SuperAdmin),
        ("admin@example.com", Role::Admin),
        ("requester@example.com", Role::Requester),
    ] {
        common::create_local_user(pool, email, email, PASSWORD, role, true).await;
    }
    let root = login(&app, "", "root@example.com").await;
    (app, state, root)
}

async fn user_id(pool: &PgPool, tenant: Uuid, email: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE tenant_id = $1 AND email = $2")
        .bind(tenant)
        .bind(email)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn create_acme(app: &Router, root: &Session) -> Uuid {
    let (status, tenant) = root
        .call(
            app,
            Method::POST,
            "/api/v1/platform/tenants",
            Some(json!({
                "slug": "acme", "display_name": "Acme Inc.",
                "admin_email": "admin@example.com", "admin_display_name": "Acme Admin",
                "admin_password": PASSWORD
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{tenant}");
    assert_eq!(tenant["user_count"], 1);
    Uuid::parse_str(tenant["id"].as_str().unwrap()).unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn super_admins_manage_tenants_and_nobody_else_does(pool: PgPool) {
    let (app, _, root) = setup(&pool).await;
    assert_eq!(root.body["user"]["role"], "super_admin");
    assert_eq!(root.body["tenant"], Value::Null);
    let acme = create_acme(&app, &root).await;

    // The new tenant is usable right away: its admin signs in and has the built-in fields.
    let admin = login(&app, "acme", "admin@example.com").await;
    assert_eq!(admin.body["tenant"]["display_name"], "Acme Inc.");
    let (_, schema) = admin.call(&app, Method::GET, "/api/v1/schema", None).await;
    assert_eq!(schema["fields"].as_array().unwrap().len(), 31);

    for (slug, expected) in [
        ("acme", StatusCode::CONFLICT),
        ("Not A Slug", StatusCode::BAD_REQUEST),
        ("www", StatusCode::BAD_REQUEST),
        (&"a".repeat(64), StatusCode::BAD_REQUEST),
    ] {
        let body = json!({
            "slug": slug, "display_name": "X", "admin_email": "x@example.com",
            "admin_display_name": "X", "admin_password": PASSWORD
        });
        let uri = "/api/v1/platform/tenants";
        let (status, json) = root.call(&app, Method::POST, uri, Some(body)).await;
        assert_eq!(status, expected, "{slug}: {json}");
    }
    let tenants: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tenants")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(tenants, 2, "a rejected creation leaves nothing behind");

    let uri = format!("/api/v1/platform/tenants/{acme}");
    let (status, tenant) = root.call(&app, Method::GET, &uri, None).await;
    assert_eq!(
        (status, &tenant["slug"]),
        (StatusCode::OK, &json!("acme")),
        "{tenant}"
    );
    let (status, _) = admin.call(&app, Method::GET, &uri, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let uri = format!("/api/v1/platform/tenants/{}", Uuid::now_v7());
    let (status, _) = root.call(&app, Method::GET, &uri, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Tenant admins have no platform access, cannot change sessions, and cannot mint super admins.
    let mut admin = admin;
    for uri in [
        "/api/v1/platform/tenants",
        "/api/v1/platform/impersonations",
        "/api/v1/admin/notifications/smtp",
    ] {
        let (status, _) = admin.call(&app, Method::GET, uri, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
        let (status, _) = root.call(&app, Method::GET, uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
    }
    let target = user_id(&pool, DEFAULT_TENANT_ID, "admin@example.com").await;
    let own = user_id(&pool, acme, "admin@example.com").await;
    for (path, body) in [
        ("impersonate", json!({ "user_id": target })),
        ("tenant", json!({ "tenant_id": DEFAULT_TENANT_ID })),
    ] {
        let status = admin.change(&app, path, Some(body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    let promote = Some(json!({ "role": "super_admin" }));
    let uri = format!("/api/v1/users/{own}");
    let (status, _) = admin.call(&app, Method::PATCH, &uri, promote).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let create = Some(json!({
        "display_name": "S", "email": "s@example.com", "role": "super_admin", "password": PASSWORD
    }));
    let (status, _) = admin
        .call(&app, Method::POST, "/api/v1/users", create)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_selected_tenant_is_readable_but_not_writable(pool: PgPool) {
    let (app, state, mut root) = setup(&pool).await;
    let acme = create_acme(&app, &root).await;

    // Without a selection there is no tenant data at all.
    let outbox = "/api/v1/admin/notifications/outbox";
    for uri in [
        "/api/v1/tickets/search",
        "/api/v1/users",
        "/api/v1/schema",
        outbox,
    ] {
        let (status, _) = root.call(&app, Method::GET, uri, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }

    let missing = Some(json!({ "tenant_id": Uuid::now_v7() }));
    assert_eq!(
        root.change(&app, "tenant", missing).await,
        StatusCode::NOT_FOUND
    );
    let select = Some(json!({ "tenant_id": acme }));
    assert_eq!(root.change(&app, "tenant", select).await, StatusCode::OK);
    // The selection survives a refresh, and PowerSync sees it in the token.
    assert_eq!(root.change(&app, "refresh", None).await, StatusCode::OK);
    assert_eq!(root.body["tenant"]["slug"], "acme");
    let token = root.bearer.trim_start_matches("Bearer ");
    let claims = state.jwt.verify_access_token(token).unwrap();
    assert_eq!(
        (claims.role, claims.tenant_id),
        (Role::SuperAdmin, Some(acme))
    );

    let (status, users) = root.call(&app, Method::GET, "/api/v1/users", None).await;
    assert_eq!(
        (status, &users["total"]),
        (StatusCode::OK, &json!(1)),
        "{users}"
    );
    let (status, _) = root.call(&app, Method::GET, outbox, None).await;
    assert_eq!(status, StatusCode::OK);
    let acme_admin = user_id(&pool, acme, "admin@example.com").await;
    let ids = Some(json!({ "ids": [acme_admin] }));
    let uri = "/api/v1/users/resolve-names";
    let (status, names) = root.call(&app, Method::POST, uri, ids).await;
    assert_eq!(
        (status, names.as_array().unwrap().len()),
        (StatusCode::OK, 1)
    );

    let id = Uuid::now_v7();
    let ticket = json!({ "ops": [{ "op": "PUT", "table": "tickets", "id": id, "data": {
        "ticket_type": "incident", "title": "x", "requester_email": "x@example.com" } }] });
    for (method, uri, body) in [
        (
            Method::POST,
            "/api/v1/sync/upload".to_string(),
            Some(ticket),
        ),
        (Method::POST, format!("/api/v1/tickets/{id}/reopen"), None),
        (Method::DELETE, format!("/api/v1/attachments/{id}"), None),
        (
            Method::PATCH,
            format!("/api/v1/users/{acme_admin}"),
            Some(json!({ "is_active": false })),
        ),
        (
            Method::POST,
            format!("/api/v1/users/{acme_admin}/reset-password"),
            Some(json!({ "password": PASSWORD })),
        ),
        (
            Method::POST,
            "/api/v1/user-groups".into(),
            Some(json!({ "name": "G", "slug": "g" })),
        ),
        (Method::DELETE, format!("/api/v1/ticket-queues/{id}"), None),
        (Method::POST, format!("{outbox}/{id}/retry"), None),
        (Method::DELETE, format!("{outbox}/{id}"), None),
        (Method::DELETE, format!("/api/v1/schema/fields/{id}"), None),
        (Method::GET, "/api/v1/portal/tickets".into(), None),
    ] {
        let (status, _) = root.call(&app, method.clone(), &uri, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }

    let clear = Some(json!({ "tenant_id": null }));
    assert_eq!(root.change(&app, "tenant", clear).await, StatusCode::OK);
    assert_eq!(root.body["tenant"], Value::Null);
}

#[sqlx::test(migrations = "./migrations")]
async fn impersonation_acts_as_the_user_and_is_recorded(pool: PgPool) {
    let (app, _, mut root) = setup(&pool).await;
    let acme = create_acme(&app, &root).await;
    let acme_admin = user_id(&pool, acme, "admin@example.com").await;
    let requester = user_id(&pool, DEFAULT_TENANT_ID, "requester@example.com").await;
    let root_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE role = 'super_admin'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let start = |id: Uuid| Some(json!({ "user_id": id }));

    for id in [root_id, Uuid::now_v7()] {
        assert_eq!(
            root.change(&app, "impersonate", start(id)).await,
            StatusCode::NOT_FOUND
        );
    }

    // As a requester: that user's portal, writable, and no platform access.
    assert_eq!(
        root.change(&app, "impersonate", start(requester)).await,
        StatusCode::OK
    );
    assert_eq!(root.body["user"]["id"], json!(requester));
    assert_eq!(root.body["impersonated_by"]["id"], json!(root_id));
    let request = Some(json!({ "ticket_type": "request", "title": "Laptop", "description": "" }));
    let uri = "/api/v1/portal/tickets";
    let (status, ticket) = root.call(&app, Method::POST, uri, request).await;
    assert_eq!(status, StatusCode::CREATED, "{ticket}");
    assert_eq!(ticket["requester_id"], json!(requester));
    let uri = "/api/v1/platform/tenants";
    let (status, _) = root.call(&app, Method::GET, uri, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Switching directly to another user closes the first event.
    assert_eq!(
        root.change(&app, "impersonate", start(acme_admin)).await,
        StatusCode::OK
    );
    assert_eq!(root.change(&app, "refresh", None).await, StatusCode::OK);
    assert_eq!(root.body["user"]["id"], json!(acme_admin));
    let group = Some(json!({ "name": "Net", "slug": "net" }));
    let (status, _) = root
        .call(&app, Method::POST, "/api/v1/user-groups", group)
        .await;
    assert_eq!(status, StatusCode::CREATED);

    // Another tab still holding the target's token cannot use it once the impersonation ends.
    let stale = root.bearer.clone();
    assert_eq!(
        root.change(&app, "impersonate/stop", None).await,
        StatusCode::OK
    );
    let group = Some(json!({ "name": "Late", "slug": "late" }));
    for (method, uri, body) in [
        (Method::POST, "/api/v1/user-groups", group),
        (Method::GET, "/api/v1/auth/me", None),
        (Method::GET, "/openapi.json", None),
    ] {
        let (status, _) = common::call(&app, method, uri, body, &stale).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }
    assert_eq!(root.body["user"]["role"], "super_admin");
    assert_eq!(root.body["impersonated_by"], Value::Null);
    let uri = "/api/v1/platform/impersonations";
    let (_, events) = root.call(&app, Method::GET, uri, None).await;
    let events = events["items"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["tenant_name"], "Acme Inc.");
    assert_eq!(events[1]["target_user_id"], json!(requester));
    for event in events {
        assert!(event["ended_at"].is_string(), "{event}");
        assert_eq!(event["in_progress"], false);
    }

    // Disabling the tenant ends the impersonation at the next refresh and keeps the super admin.
    assert_eq!(
        root.change(&app, "impersonate", start(acme_admin)).await,
        StatusCode::OK
    );
    sqlx::query("UPDATE tenants SET is_active = FALSE WHERE id = $1")
        .bind(acme)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(root.change(&app, "refresh", None).await, StatusCode::OK);
    assert_eq!(root.body["user"]["id"], json!(root_id));
    assert_eq!(
        root.change(&app, "impersonate", start(acme_admin)).await,
        StatusCode::NOT_FOUND
    );
    let open: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM impersonation_events WHERE ended_at IS NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(open, 0);

    // Signing out ends it too.
    assert_eq!(
        root.change(&app, "impersonate", start(requester)).await,
        StatusCode::OK
    );
    let cookie = format!("kinet_refresh={}", root.cookie);
    let uri = "/api/v1/auth/logout";
    common::send_request(&app, Method::POST, uri, None, None, Some(&cookie)).await;
    let ended: bool = sqlx::query_scalar(
        "SELECT ended_at IS NOT NULL FROM impersonation_events ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(ended);
}

#[sqlx::test(migrations = "./migrations")]
async fn reseeding_a_super_admin_signs_out_existing_sessions(pool: PgPool) {
    let (app, _, mut root) = setup(&pool).await;
    let email = "root@example.com";
    kinet_api::auth::seed_user_with_role(&pool, email, "Root", "NewPassword123!", Role::SuperAdmin)
        .await
        .unwrap();
    assert_eq!(
        root.change(&app, "refresh", None).await,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn own_password_can_be_changed_except_while_impersonating(pool: PgPool) {
    let (app, _, mut root) = setup(&pool).await;
    let requester = user_id(&pool, DEFAULT_TENANT_ID, "requester@example.com").await;
    let uri = "/api/v1/auth/me/password";
    let body = json!({ "current_password": PASSWORD, "new_password": "ChangedPass123!" });

    let start = Some(json!({ "user_id": requester }));
    assert_eq!(
        root.change(&app, "impersonate", start).await,
        StatusCode::OK
    );
    let (status, _) = root.call(&app, Method::POST, uri, Some(body.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    login(&app, "default", "requester@example.com").await;

    assert_eq!(
        root.change(&app, "impersonate/stop", None).await,
        StatusCode::OK
    );
    let (status, session) = root.call(&app, Method::POST, uri, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert_eq!(session["user"]["role"], "super_admin");
}

#[sqlx::test(migrations = "./migrations")]
async fn changing_the_password_keeps_the_selected_tenant(pool: PgPool) {
    let (app, _, mut root) = setup(&pool).await;
    let acme = create_acme(&app, &root).await;
    let select = Some(json!({ "tenant_id": acme }));
    assert_eq!(root.change(&app, "tenant", select).await, StatusCode::OK);

    let body = json!({ "current_password": PASSWORD, "new_password": "ChangedPass123!" });
    let (status, session) = root
        .call(&app, Method::POST, "/api/v1/auth/me/password", Some(body))
        .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert_eq!(session["tenant"]["id"], json!(acme));

    // The next refresh keeps it too.
    let selected: Vec<Option<Uuid>> = sqlx::query_scalar(
        "SELECT t.selected_tenant_id FROM refresh_tokens t JOIN users u ON u.id = t.user_id
         WHERE u.email = 'root@example.com' AND t.revoked_at IS NULL",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(selected, [Some(acme)]);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_forced_sign_out_ends_the_impersonation(pool: PgPool) {
    let (app, _, mut root) = setup(&pool).await;
    let requester = user_id(&pool, DEFAULT_TENANT_ID, "requester@example.com").await;
    let start = Some(json!({ "user_id": requester }));
    assert_eq!(
        root.change(&app, "impersonate", start).await,
        StatusCode::OK
    );
    let replaced = root.cookie.clone();
    assert_eq!(root.change(&app, "refresh", None).await, StatusCode::OK);

    // Reusing a rotated cookie counts as theft and revokes every session of the super admin.
    root.cookie = replaced;
    assert_eq!(
        root.change(&app, "refresh", None).await,
        StatusCode::UNAUTHORIZED
    );
    let ended: bool = sqlx::query_scalar("SELECT ended_at IS NOT NULL FROM impersonation_events")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(ended);
}

#[sqlx::test(migrations = "./migrations")]
async fn platform_lists_are_paged_filtered_and_sorted(pool: PgPool) {
    let (app, _, mut root) = setup(&pool).await;
    let acme = create_acme(&app, &root).await;
    let acme_admin = user_id(&pool, acme, "admin@example.com").await;
    let requester = user_id(&pool, DEFAULT_TENANT_ID, "requester@example.com").await;
    let root_id = root.body["user"]["id"].clone();

    // Three impersonations: one ended, one whose session expired, and one in progress.
    let start = |id: Uuid| Some(json!({ "user_id": id }));
    assert_eq!(
        root.change(&app, "impersonate", start(requester)).await,
        StatusCode::OK
    );
    assert_eq!(
        root.change(&app, "impersonate/stop", None).await,
        StatusCode::OK
    );
    assert_eq!(root.body["user"]["id"], root_id);
    sqlx::query(
        "INSERT INTO impersonation_events (id, impersonator_id, target_user_id, started_at)
         VALUES ($1, $2, $3, NOW() - INTERVAL '1 day')",
    )
    .bind(Uuid::now_v7())
    .bind(Uuid::parse_str(root_id.as_str().unwrap()).unwrap())
    .bind(requester)
    .execute(&pool)
    .await
    .unwrap();
    let mut other = login(&app, "", "root@example.com").await;
    assert_eq!(
        other.change(&app, "impersonate", start(acme_admin)).await,
        StatusCode::OK
    );

    let users = format!("tenants/{acme}/users");
    for (path, total, first) in [
        ("tenants?q=slug:eq:acme".to_string(), 1, json!("acme")),
        ("tenants?s=-user_count&limit=1".into(), 2, json!("default")),
        ("tenants?q=user_count:eq:1".into(), 1, json!("acme")),
        (
            format!("{users}?q=name_or_email:like:ADMIN@"),
            1,
            json!("admin@example.com"),
        ),
        (format!("{users}?q=role:eq:requester"), 0, Value::Null),
        (
            "impersonations?q=state:eq:in_progress".into(),
            1,
            json!("Acme Inc."),
        ),
        (
            "impersonations?q=state:in:ended,expired".into(),
            2,
            Value::Null,
        ),
        ("impersonations?q=state:eq:expired".into(), 1, Value::Null),
        (
            "impersonations?q=target:like:acme+admin".into(),
            1,
            json!("Acme Inc."),
        ),
        ("impersonations?s=ended_at&limit=1".into(), 3, Value::Null),
    ] {
        let uri = format!("/api/v1/platform/{path}");
        let (status, page) = root.call(&app, Method::GET, &uri, None).await;
        assert_eq!(
            (status, &page["total"]),
            (StatusCode::OK, &json!(total)),
            "{path}: {page}"
        );
        if first != Value::Null {
            let item = &page["items"][0];
            assert!(
                [&item["slug"], &item["email"], &item["tenant_name"]].contains(&&first),
                "{path}: {page}"
            );
        }
        if path.contains("s=ended_at") {
            assert!(page["items"][0]["ended_at"].is_string(), "{page}");
        }
    }
    for (path, expected) in [
        (
            "tenants?q=password:eq:x".to_string(),
            StatusCode::BAD_REQUEST,
        ),
        (
            "impersonations?q=state:eq:done".into(),
            StatusCode::BAD_REQUEST,
        ),
        (format!("{users}?q=admin"), StatusCode::BAD_REQUEST),
        (
            format!("tenants/{}/users", Uuid::now_v7()),
            StatusCode::NOT_FOUND,
        ),
    ] {
        let uri = format!("/api/v1/platform/{path}");
        let (status, _) = root.call(&app, Method::GET, &uri, None).await;
        assert_eq!(status, expected, "{path}");
    }
}

// F35: Disabling a tenant revokes its users' refresh tokens, bumps token_version, and ends
// impersonations targeting that tenant, so old tokens stay rejected even after re-enabling.
#[sqlx::test(migrations = "./migrations")]
async fn disabling_and_reenabling_tenant_keeps_prior_sessions_and_impersonations_revoked(
    pool: PgPool,
) {
    let (app, _, root) = setup(&pool).await;
    let acme = create_acme(&app, &root).await;
    let acme_admin_id = user_id(&pool, acme, "admin@example.com").await;

    let mut acme_admin = login(&app, "acme", "admin@example.com").await;
    let old_access = acme_admin.bearer.clone();

    // Another super-admin browser starts impersonating the Acme admin.
    let mut imp_root = login(&app, "", "root@example.com").await;
    assert_eq!(
        imp_root
            .change(
                &app,
                "impersonate",
                Some(json!({ "user_id": acme_admin_id }))
            )
            .await,
        StatusCode::OK
    );
    let imp_access = imp_root.bearer.clone();

    // Super admin disables Acme via the API.
    let tenant_uri = format!("/api/v1/platform/tenants/{acme}");
    let (disable_status, _) = root
        .call(
            &app,
            Method::PATCH,
            &tenant_uri,
            Some(json!({ "is_active": false })),
        )
        .await;
    assert_eq!(disable_status, StatusCode::OK);

    // Both the tenant user's access token and the impersonated access token fail immediately.
    for bearer in [&old_access, &imp_access] {
        let (st, _) = common::call(&app, Method::GET, "/api/v1/auth/me", None, bearer).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }

    // Re-enable the tenant before any old cookie is ever presented.
    let (enable_status, _) = root
        .call(
            &app,
            Method::PATCH,
            &tenant_uri,
            Some(json!({ "is_active": true })),
        )
        .await;
    assert_eq!(enable_status, StatusCode::OK);

    // Pre-disablement refresh cookie and access token must STILL fail after re-enabling, without
    // ending a session started since.
    let mut fresh_admin = login(&app, "acme", "admin@example.com").await;
    assert_eq!(
        acme_admin.change(&app, "refresh", None).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        fresh_admin.change(&app, "refresh", None).await,
        StatusCode::OK
    );
    let (stale_me, _) = common::call(&app, Method::GET, "/api/v1/auth/me", None, &old_access).await;
    assert_eq!(stale_me, StatusCode::UNAUTHORIZED);

    // The ended impersonation must not resume after re-enabling either.
    let (stale_imp_me, _) =
        common::call(&app, Method::GET, "/api/v1/auth/me", None, &imp_access).await;
    assert_eq!(stale_imp_me, StatusCode::UNAUTHORIZED);
    assert_eq!(imp_root.change(&app, "refresh", None).await, StatusCode::OK);
    assert_eq!(imp_root.body["user"]["role"], "super_admin");
    assert_eq!(imp_root.body["impersonated_by"], Value::Null);
}
