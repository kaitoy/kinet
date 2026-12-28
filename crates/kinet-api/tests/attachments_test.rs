mod common;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use kinet_api::auth::Role;
use kinet_api::config::Config;
use kinet_api::tickets::run_archive_sweep;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const BOUNDARY: &str = "kinet-test-boundary";

/// Build a `multipart/form-data` body with text fields and one file part.
fn multipart_body(
    fields: &[(&str, &str)],
    filename: &str,
    content_type: &str,
    data: &[u8],
) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend_from_slice(
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

async fn upload(
    app: &axum::Router,
    uri: &str,
    auth: &str,
    fields: &[(&str, &str)],
    filename: &str,
    content_type: &str,
    data: &[u8],
) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::AUTHORIZATION, auth)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(multipart_body(
            fields,
            filename,
            content_type,
            data,
        )))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let (status, _, body) = common::read_response_json(resp).await;
    (status, body)
}

async fn post_json(app: &axum::Router, uri: &str, auth: &str) -> (StatusCode, Value) {
    let resp = common::send_request(app, Method::POST, uri, None, Some(auth), None).await;
    let (status, _, body) = common::read_response_json(resp).await;
    (status, body)
}

async fn get_anonymous(app: &axum::Router, uri: &str) -> Response {
    common::send_request(app, Method::GET, uri, None, None, None).await
}

async fn get_raw(app: &axum::Router, uri: &str, auth: &str) -> Response {
    common::send_request(app, Method::GET, uri, None, Some(auth), None).await
}

async fn body_bytes(resp: Response) -> Vec<u8> {
    resp.into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec()
}

struct Fixture {
    app: axum::Router,
    ops_auth: String,
    alice_auth: String,
    bob_auth: String,
    ops_id: Uuid,
    ticket_id: Uuid,
}

async fn fixture(pool: &PgPool, config: Option<Config>) -> Fixture {
    let (app, state) = match config {
        Some(cfg) => common::test_app_with_config(pool.clone(), cfg),
        None => common::test_app(pool.clone()),
    };
    let ops_id = common::create_local_user(
        pool,
        "ops@example.com",
        "Ops",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let alice_id = common::create_local_user(
        pool,
        "alice@example.com",
        "Alice",
        "AlicePassword123!",
        Role::Requester,
        true,
    )
    .await;
    let bob_id = common::create_local_user(
        pool,
        "bob@example.com",
        "Bob",
        "BobPassword123!",
        Role::Requester,
        true,
    )
    .await;
    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);
    let alice_auth = common::bearer_for(&state, alice_id, Role::Requester);
    let bob_auth = common::bearer_for(&state, bob_id, Role::Requester);

    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({ "ticket_type": "inquiry", "title": "Printer is on fire" })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let ticket_id = Uuid::parse_str(body["id"].as_str().unwrap()).unwrap();

    Fixture {
        app,
        ops_auth,
        alice_auth,
        bob_auth,
        ops_id,
        ticket_id,
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn operator_upload_download_delete_with_audit(pool: PgPool) {
    let f = fixture(&pool, None).await;
    let uri = format!("/api/v1/tickets/{}/attachments", f.ticket_id);

    // Requesters cannot use the operator endpoint.
    let (status, _) = upload(
        &f.app,
        &uri,
        &f.alice_auth,
        &[("visibility", "public")],
        "a.txt",
        "text/plain",
        b"hi",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, body) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &[("visibility", "internal")],
        "C:\\logs\\error log.txt",
        "text/plain; charset=utf-8",
        b"stack trace",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["filename"], "error log.txt");
    assert_eq!(body["content_type"], "text/plain");
    assert_eq!(body["size_bytes"], 11);
    assert_eq!(body["visibility"], "internal");
    assert_eq!(body["is_archived"], false);
    assert_eq!(body["uploaded_by"], f.ops_id.to_string());
    assert_eq!(body["sha256"], hex::encode(Sha256::digest(b"stack trace")));
    assert!(
        body.get("storage_key").is_none(),
        "storage_key must stay server-side"
    );
    let attachment_id = body["id"].as_str().unwrap().to_string();

    let resp = get_raw(
        &f.app,
        &format!("/api/v1/attachments/{attachment_id}/download"),
        &f.ops_auth,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let headers = resp.headers().clone();
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(headers[header::CONTENT_TYPE], "text/plain");
    assert_eq!(
        headers[header::CONTENT_DISPOSITION],
        "attachment; filename=\"error log.txt\"; filename*=UTF-8''error%20log.txt"
    );
    assert_eq!(body_bytes(resp).await, b"stack trace");

    // The ticket's attachment list has it, as a ticket-level file.
    for (query, total) in [
        ("", 1),
        ("?q=on_comment:eq:false", 1),
        ("?q=on_comment:eq:true", 0),
    ] {
        let resp = get_raw(
            &f.app,
            &format!("/api/v1/tickets/{}/attachments{query}", f.ticket_id),
            &f.ops_auth,
        )
        .await;
        let (_, _, list) = common::read_response_json(resp).await;
        assert_eq!(list["total"], total, "{query}: {list}");
    }

    let resp = common::send_request(
        &f.app,
        Method::DELETE,
        &format!("/api/v1/attachments/{attachment_id}"),
        None,
        Some(&f.ops_auth),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    let resp = get_raw(
        &f.app,
        &format!("/api/v1/attachments/{attachment_id}/download"),
        &f.ops_auth,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    let actions: Vec<(String, Value)> = sqlx::query_as(
        "SELECT action, diffs FROM ticket_audit_logs
         WHERE ticket_id = $1 AND action LIKE 'attachment_%'
         ORDER BY created_at, id",
    )
    .bind(f.ticket_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(actions.len(), 2);
    assert_eq!(actions[0].0, "attachment_added");
    assert_eq!(actions[0].1["filename"]["after"], "error log.txt");
    assert_eq!(actions[1].0, "attachment_removed");
    assert_eq!(actions[1].1["attachment_id"]["before"], attachment_id);
    assert_eq!(actions[1].1["attachment_id"]["after"], Value::Null);
    assert_eq!(actions[1].1["filename"]["before"], "error log.txt");
    assert_eq!(actions[1].1["filename"]["after"], Value::Null);
    assert_eq!(actions[1].1["visibility"]["before"], "internal");
    assert_eq!(actions[1].1["visibility"]["after"], Value::Null);
    assert_eq!(actions[1].1["content_type"]["before"], "text/plain");
    assert_eq!(actions[1].1["content_type"]["after"], Value::Null);
    assert_eq!(actions[1].1["size_bytes"]["before"], 11);
    assert_eq!(actions[1].1["size_bytes"]["after"], Value::Null);
    assert_eq!(
        actions[1].1["sha256"]["before"],
        hex::encode(Sha256::digest(b"stack trace"))
    );
    assert_eq!(actions[1].1["sha256"]["after"], Value::Null);
    assert!(actions[1].1.get("comment_id").is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn requesters_never_see_internal_or_foreign_attachments(pool: PgPool) {
    let f = fixture(&pool, None).await;
    let uri = format!("/api/v1/tickets/{}/attachments", f.ticket_id);
    let (_, internal) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &[("visibility", "internal")],
        "secret.txt",
        "text/plain",
        b"internal",
    )
    .await;
    let (_, public) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &[("visibility", "public")],
        "shot.png",
        "image/png",
        b"\x89PNG",
    )
    .await;
    let internal_id = internal["id"].as_str().unwrap();
    let public_id = public["id"].as_str().unwrap();

    // The portal only lists public attachments, whatever the filter.
    let portal_list = format!("/api/v1/portal/tickets/{}/attachments", f.ticket_id);
    let resp = get_raw(
        &f.app,
        &format!("{portal_list}?q=visibility:eq:internal"),
        &f.alice_auth,
    )
    .await;
    let (_, _, hidden) = common::read_response_json(resp).await;
    assert_eq!(hidden["total"], 0, "{hidden}");
    let resp = get_raw(&f.app, &portal_list, &f.alice_auth).await;
    let (_, _, list) = common::read_response_json(resp).await;
    let listed: Vec<&str> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    assert_eq!(listed, vec![public_id]);

    let portal_dl = |id: &str| {
        format!(
            "/api/v1/portal/tickets/{}/attachments/{id}/download",
            f.ticket_id
        )
    };
    let resp = get_raw(&f.app, &portal_dl(public_id), &f.alice_auth).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()[header::CONTENT_DISPOSITION],
        "inline; filename=\"shot.png\"; filename*=UTF-8''shot.png"
    );
    assert_eq!(
        get_raw(&f.app, &portal_dl(internal_id), &f.alice_auth)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    // Another requester cannot read Alice's public file.
    assert_eq!(
        get_raw(&f.app, &portal_dl(public_id), &f.bob_auth)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    // Requesters cannot use the operator download endpoint.
    assert_eq!(
        get_raw(
            &f.app,
            &format!("/api/v1/attachments/{public_id}/download"),
            &f.alice_auth
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    // Portal upload is forced public, and other requesters' tickets are 404.
    let portal_uri = format!("/api/v1/portal/tickets/{}/attachments", f.ticket_id);
    let (status, body) = upload(
        &f.app,
        &portal_uri,
        &f.alice_auth,
        &[("visibility", "internal")],
        "photo.jpg",
        "image/jpeg",
        b"jpg",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["visibility"], "public");
    let (status, _) = upload(
        &f.app,
        &portal_uri,
        &f.bob_auth,
        &[],
        "photo.jpg",
        "image/jpeg",
        b"jpg",
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn download_links_stream_without_bearer_and_respect_authorization(pool: PgPool) {
    let f = fixture(&pool, None).await;
    let uri = format!("/api/v1/tickets/{}/attachments", f.ticket_id);
    let (_, internal) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &[("visibility", "internal")],
        "secret.txt",
        "text/plain",
        b"internal",
    )
    .await;
    let (_, public) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &[("visibility", "public")],
        "shot.png",
        "image/png",
        b"\x89PNG",
    )
    .await;
    let internal_id = internal["id"].as_str().unwrap();
    let public_id = public["id"].as_str().unwrap();
    let ops_link = |id: &str| format!("/api/v1/attachments/{id}/download-link");
    let portal_link = |id: &str| {
        format!(
            "/api/v1/portal/tickets/{}/attachments/{id}/download-link",
            f.ticket_id
        )
    };

    // Operator link: no Authorization header needed.
    let (status, link) = post_json(&f.app, &ops_link(internal_id), &f.ops_auth).await;
    assert_eq!(status, StatusCode::OK, "{link}");
    let resp = get_anonymous(&f.app, link["url"].as_str().unwrap()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["x-accel-buffering"], "no");
    assert_eq!(body_bytes(resp).await, b"internal");

    // Portal link: images are forced to `attachment` instead of `inline`.
    let (status, link) = post_json(&f.app, &portal_link(public_id), &f.alice_auth).await;
    assert_eq!(status, StatusCode::OK, "{link}");
    let resp = get_anonymous(&f.app, link["url"].as_str().unwrap()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()[header::CONTENT_DISPOSITION],
        "attachment; filename=\"shot.png\"; filename*=UTF-8''shot.png"
    );

    // Links are only issued for what the caller could download with a bearer token.
    let (status, _) = post_json(&f.app, &portal_link(internal_id), &f.alice_auth).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = post_json(&f.app, &portal_link(public_id), &f.bob_auth).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = post_json(&f.app, &ops_link(public_id), &f.alice_auth).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Access tokens and garbage are rejected as download tokens.
    let access = f.ops_auth.trim_start_matches("Bearer ");
    for token in [access, "garbage"] {
        let uri = format!("/api/v1/attachments/download?token={token}");
        let resp = get_anonymous(&f.app, &uri).await;
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    // A missing object fails at link issuance, where the app can show the error, not in
    // the browser's download manager.
    sqlx::query("UPDATE ticket_attachments SET storage_key = 'missing/object' WHERE id = $1")
        .bind(Uuid::parse_str(internal_id).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    let (status, _) = post_json(&f.app, &ops_link(internal_id), &f.ops_auth).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn rejects_oversized_blocked_and_invalid_uploads(pool: PgPool) {
    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.attachment_max_bytes = 16;
    let f = fixture(&pool, Some(config)).await;
    let uri = format!("/api/v1/tickets/{}/attachments", f.ticket_id);
    let public = [("visibility", "public")];

    let (status, _) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &public,
        "big.txt",
        "text/plain",
        &[b'x'; 17],
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    let (status, _) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &public,
        "big.txt",
        "text/plain",
        &[b'x'; 200_000],
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    let (status, _) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &public,
        "x.svg",
        "image/svg+xml",
        b"<svg/>",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &public,
        "page.html",
        "text/plain",
        b"<p>",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &public,
        "empty.txt",
        "text/plain",
        b"",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &[("visibility", "secret")],
        "a.txt",
        "text/plain",
        b"a",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = upload(&f.app, &uri, &f.ops_auth, &[], "a.txt", "text/plain", b"a").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let missing = format!("/api/v1/tickets/{}/attachments", Uuid::now_v7());
    let (status, _) = upload(
        &f.app,
        &missing,
        &f.ops_auth,
        &public,
        "a.txt",
        "text/plain",
        b"a",
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticket_attachments")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn storage_disabled_returns_503(pool: PgPool) {
    let f = fixture(&pool, None).await;
    let (_, mut state) = common::test_app(pool.clone());
    state.storage = None;
    let app_disabled = kinet_api::build_router(state.clone());
    let ops_auth = common::bearer_for(&state, f.ops_id, Role::Operator);

    // Login (and refresh) sessions tell clients whether attachments are available.
    let login = |app: axum::Router, email: &'static str, password: &'static str| async move {
        let resp = common::send_request(
            &app,
            Method::POST,
            "/api/v1/auth/login",
            Some(json!({ "tenant": "default", "email": email, "password": password })),
            None,
            None,
        )
        .await;
        common::read_response_json(resp).await.2
    };
    let disabled = login(app_disabled.clone(), "ops@example.com", "OpsPassword123!").await;
    assert_eq!(disabled["attachments"]["enabled"], false);
    let enabled = login(f.app.clone(), "alice@example.com", "AlicePassword123!").await;
    assert_eq!(enabled["attachments"]["enabled"], true);
    assert_eq!(
        enabled["attachments"]["max_bytes"],
        kinet_api::config::DEFAULT_ATTACHMENT_MAX_BYTES
    );
    assert_eq!(
        enabled["attachments"]["part_bytes"],
        kinet_api::config::ATTACHMENT_PART_BYTES
    );
    assert_eq!(
        enabled["attachments"]["single_upload_max_bytes"],
        kinet_api::config::ATTACHMENT_PART_BYTES
    );

    let uri = format!("/api/v1/tickets/{}/attachments", f.ticket_id);
    let (status, _) = upload(
        &app_disabled,
        &uri,
        &ops_auth,
        &[("visibility", "public")],
        "a.txt",
        "text/plain",
        b"a",
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[sqlx::test(migrations = "./migrations")]
async fn archive_sweep_and_reopen_cascade_attachments(pool: PgPool) {
    let f = fixture(&pool, None).await;
    let uri = format!("/api/v1/tickets/{}/attachments", f.ticket_id);
    let (_, body) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &[("visibility", "public")],
        "a.txt",
        "text/plain",
        b"a",
    )
    .await;
    let attachment_id = Uuid::parse_str(body["id"].as_str().unwrap()).unwrap();
    let is_archived = || async {
        sqlx::query_scalar::<_, bool>("SELECT is_archived FROM ticket_attachments WHERE id = $1")
            .bind(attachment_id)
            .fetch_one(&pool)
            .await
            .unwrap()
    };

    sqlx::query(
        "UPDATE tickets SET status = 'closed', closed_at = NOW() - INTERVAL '95 days' WHERE id = $1",
    )
    .bind(f.ticket_id)
    .execute(&pool)
    .await
    .unwrap();
    let stats = run_archive_sweep(&pool, 90).await.unwrap();
    assert_eq!(stats.archived_attachments, 1);
    assert!(is_archived().await);

    // Archived attachments stay downloadable for operators.
    let resp = get_raw(
        &f.app,
        &format!("/api/v1/attachments/{attachment_id}/download"),
        &f.ops_auth,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = common::send_request(
        &f.app,
        Method::POST,
        &format!("/api/v1/tickets/{}/reopen", f.ticket_id),
        None,
        Some(&f.ops_auth),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(!is_archived().await);
}

#[sqlx::test(migrations = "./migrations")]
async fn comment_attachments_validate_owner_and_visibility(pool: PgPool) {
    let f = fixture(&pool, None).await;
    let uri = format!("/api/v1/tickets/{}/attachments", f.ticket_id);
    let comment_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO ticket_comments (id, ticket_id, author_id, visibility, body, tenant_id)
         VALUES ($1, $2, $3, 'internal', 'note', '01950000-0000-7000-8000-000000000001')",
    )
    .bind(comment_id)
    .bind(f.ticket_id)
    .bind(f.ops_id)
    .execute(&pool)
    .await
    .unwrap();
    let cid = comment_id.to_string();

    let (status, _) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &[("visibility", "public"), ("comment_id", &cid)],
        "a.txt",
        "text/plain",
        b"a",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &[("visibility", "internal"), ("comment_id", &cid)],
        "a.txt",
        "text/plain",
        b"a",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["comment_id"], cid);

    // A comment still queued in the operator's PowerSync upload is accepted as a soft reference.
    let pending = Uuid::now_v7().to_string();
    let (status, body) = upload(
        &f.app,
        &uri,
        &f.ops_auth,
        &[("visibility", "public"), ("comment_id", &pending)],
        "b.txt",
        "text/plain",
        b"b",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let pending_attachment = body["id"].as_str().unwrap().to_string();

    // The queued comment later syncs as internal: the public file must stay hidden from requesters.
    sqlx::query(
        "INSERT INTO ticket_comments (id, ticket_id, author_id, visibility, body, tenant_id)
         VALUES ($1, $2, $3, 'internal', 'late note', '01950000-0000-7000-8000-000000000001')",
    )
    .bind(Uuid::parse_str(&pending).unwrap())
    .bind(f.ticket_id)
    .bind(f.ops_id)
    .execute(&pool)
    .await
    .unwrap();
    let resp = get_raw(
        &f.app,
        &format!("/api/v1/portal/tickets/{}/attachments", f.ticket_id),
        &f.alice_auth,
    )
    .await;
    let (_, _, list) = common::read_response_json(resp).await;
    assert_eq!(list["items"], json!([]));
    // Operators find it among the files on comments.
    let resp = get_raw(
        &f.app,
        &format!(
            "/api/v1/tickets/{}/attachments?q=comment_id:in:{pending}&q=on_comment:eq:true",
            f.ticket_id
        ),
        &f.ops_auth,
    )
    .await;
    let (_, _, list) = common::read_response_json(resp).await;
    assert_eq!(list["items"][0]["id"], json!(pending_attachment), "{list}");
    let resp = get_raw(
        &f.app,
        &format!(
            "/api/v1/portal/tickets/{}/attachments/{pending_attachment}/download",
            f.ticket_id
        ),
        &f.alice_auth,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    // Deleting a comment attachment preserves comment_id in the attachment_removed audit diff.
    let comment_attachment_id = body["id"].as_str().unwrap().to_string();
    let resp = common::send_request(
        &f.app,
        Method::DELETE,
        &format!("/api/v1/attachments/{comment_attachment_id}"),
        None,
        Some(&f.ops_auth),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    let removed_diffs: Value = sqlx::query_scalar(
        "SELECT diffs FROM ticket_audit_logs
         WHERE ticket_id = $1 AND action = 'attachment_removed'
         ORDER BY created_at DESC, id DESC
         LIMIT 1",
    )
    .bind(f.ticket_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(removed_diffs["comment_id"]["before"], pending);
    assert_eq!(removed_diffs["comment_id"]["after"], Value::Null);
}

#[sqlx::test(migrations = "./migrations")]
async fn streamed_multichunk_upload_computes_sha256_and_portal_rejects_closed_ticket(pool: PgPool) {
    let f = fixture(&pool, None).await;
    let uri = format!("/api/v1/tickets/{}/attachments", f.ticket_id);
    let payload_data: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
    let raw_multipart = multipart_body(
        &[("visibility", "public")],
        "chunked.bin",
        "application/octet-stream",
        &payload_data,
    );

    // Split the multipart request into small chunks to exercise incremental chunked SHA-256 hashing.
    let chunks: Vec<bytes::Bytes> = raw_multipart
        .chunks(257)
        .map(bytes::Bytes::copy_from_slice)
        .collect();
    let mem = object_store::memory::InMemory::new();
    let mem_path = object_store::path::Path::from("chunked-multipart");
    object_store::ObjectStoreExt::put(&mem, &mem_path, object_store::PutPayload::from_iter(chunks))
        .await
        .unwrap();
    let stream = object_store::ObjectStoreExt::get(&mem, &mem_path)
        .await
        .unwrap()
        .into_stream();
    let req = Request::builder()
        .method(Method::POST)
        .uri(&uri)
        .header(header::AUTHORIZATION, &f.ops_auth)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from_stream(stream))
        .unwrap();
    let resp = f.app.clone().oneshot(req).await.unwrap();
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["size_bytes"], payload_data.len() as i64);
    assert_eq!(body["sha256"], hex::encode(Sha256::digest(&payload_data)));

    let attachment_id = body["id"].as_str().unwrap();
    let dl = get_raw(
        &f.app,
        &format!("/api/v1/attachments/{attachment_id}/download"),
        &f.ops_auth,
    )
    .await;
    assert_eq!(dl.status(), StatusCode::OK);
    assert_eq!(body_bytes(dl).await, payload_data);

    // Portal upload rejects closed tickets via the consolidated status lookup query.
    sqlx::query("UPDATE tickets SET status = 'closed', closed_at = NOW() WHERE id = $1")
        .bind(f.ticket_id)
        .execute(&pool)
        .await
        .unwrap();
    let portal_uri = format!("/api/v1/portal/tickets/{}/attachments", f.ticket_id);
    let (status, body) = upload(
        &f.app,
        &portal_uri,
        &f.alice_auth,
        &[],
        "late.txt",
        "text/plain",
        b"late",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // Verify the archive index is a partial index scoped to active (non-archived) rows.
    let indexdef: String = sqlx::query_scalar(
        "SELECT indexdef FROM pg_indexes
         WHERE schemaname = 'public'
           AND tablename = 'ticket_attachments'
           AND indexname = 'idx_ticket_attachments_archived'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        indexdef.contains("WHERE (is_archived = false)"),
        "expected partial index on active rows, got: {indexdef}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn single_upload_caps_at_part_bytes_even_when_max_bytes_is_larger(pool: PgPool) {
    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.attachment_part_bytes = 128;
    config.attachment_max_bytes = 1024;
    let f = fixture(&pool, Some(config)).await;

    let resp = common::send_request(
        &f.app,
        Method::POST,
        "/api/v1/auth/login",
        Some(json!({ "tenant": "default", "email": "alice@example.com", "password": "AlicePassword123!" })),
        None,
        None,
    )
    .await;
    let (_, _, login) = common::read_response_json(resp).await;
    assert_eq!(login["attachments"]["enabled"], true);
    assert_eq!(login["attachments"]["max_bytes"], 1024);
    assert_eq!(login["attachments"]["part_bytes"], 128);
    assert_eq!(login["attachments"]["single_upload_max_bytes"], 128);

    let ops_uri = format!("/api/v1/tickets/{}/attachments", f.ticket_id);
    let portal_uri = format!("/api/v1/portal/tickets/{}/attachments", f.ticket_id);

    let (status, _) = upload(
        &f.app,
        &ops_uri,
        &f.ops_auth,
        &[("visibility", "public")],
        "over.bin",
        "application/octet-stream",
        &[b'a'; 129],
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    let (status, _) = upload(
        &f.app,
        &portal_uri,
        &f.alice_auth,
        &[],
        "over.bin",
        "application/octet-stream",
        &[b'a'; 129],
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    let (status, body) = upload(
        &f.app,
        &ops_uri,
        &f.ops_auth,
        &[("visibility", "public")],
        "exact.bin",
        "application/octet-stream",
        &[b'a'; 128],
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["size_bytes"], 128);
}

async fn put_part(app: &axum::Router, uri: &str, auth: &str, data: &[u8]) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(Method::PUT)
        .uri(uri)
        .header(header::AUTHORIZATION, auth)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(data.to_vec()))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let (status, _, body) = common::read_response_json(resp).await;
    (status, body)
}

#[sqlx::test(migrations = "./migrations")]
async fn operator_multipart_upload_full_lifecycle_and_idempotent_retries(pool: PgPool) {
    let default_cfg = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    assert_eq!(default_cfg.attachment_part_bytes, 5 * 1024 * 1024);

    let mut config = default_cfg;
    config.attachment_part_bytes = 128;
    config.attachment_max_bytes = 1024;
    let f = fixture(&pool, Some(config)).await;

    let payload: Vec<u8> = (0..300u32).map(|i| ((i * 29 + 7) % 256) as u8).collect();
    let expected_sha256 = hex::encode(Sha256::digest(&payload));

    let resp = common::send_request(
        &f.app,
        Method::POST,
        &format!("/api/v1/tickets/{}/attachments/uploads", f.ticket_id),
        Some(json!({
            "filename": "C:\\logs\\trace.bin",
            "content_type": "application/octet-stream; charset=binary",
            "size_bytes": payload.len(),
            "visibility": "internal",
            "comment_id": null
        })),
        Some(&f.ops_auth),
        None,
    )
    .await;
    let (status, _, session) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{session}");
    let upload_id = session["upload_id"].as_str().unwrap().to_string();
    assert_eq!(session["ticket_id"], f.ticket_id.to_string());
    assert_eq!(session["filename"], "trace.bin");
    assert_eq!(session["content_type"], "application/octet-stream");
    assert_eq!(session["size_bytes"], 300);
    assert_eq!(session["part_size_bytes"], 128);
    assert_eq!(session["total_parts"], 3);
    assert_eq!(session["next_part_number"], 1);
    assert_eq!(session["uploaded_bytes"], 0);
    assert!(session["expires_at"].as_str().is_some());

    let session_uri = format!("/api/v1/attachments/uploads/{upload_id}");

    // Out-of-order part 2 is rejected.
    let (status, _) = put_part(
        &f.app,
        &format!("{session_uri}/parts/2"),
        &f.ops_auth,
        &payload[128..256],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Wrong part length on part 1 is rejected.
    let (status, _) = put_part(
        &f.app,
        &format!("{session_uri}/parts/1"),
        &f.ops_auth,
        &payload[..100],
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Upload part 1.
    let (status, body) = put_part(
        &f.app,
        &format!("{session_uri}/parts/1"),
        &f.ops_auth,
        &payload[..128],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["next_part_number"], 2);
    assert_eq!(body["uploaded_bytes"], 128);

    // Re-upload part 1 with identical bytes -> idempotent 200.
    let (status, body) = put_part(
        &f.app,
        &format!("{session_uri}/parts/1"),
        &f.ops_auth,
        &payload[..128],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["next_part_number"], 2);
    assert_eq!(body["uploaded_bytes"], 128);

    // Re-upload part 1 with different bytes -> 409 Conflict.
    let mut different_part_1 = payload[..128].to_vec();
    different_part_1[0] ^= 0xff;
    let (status, _) = put_part(
        &f.app,
        &format!("{session_uri}/parts/1"),
        &f.ops_auth,
        &different_part_1,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // GET reflects persisted progress.
    let resp = get_raw(&f.app, &session_uri, &f.ops_auth).await;
    let (status, _, polled) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "{polled}");
    assert_eq!(polled["next_part_number"], 2);
    assert_eq!(polled["uploaded_bytes"], 128);

    // Early complete is rejected with 400.
    let resp = common::send_request(
        &f.app,
        Method::POST,
        &format!("{session_uri}/complete"),
        None,
        Some(&f.ops_auth),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // Upload part 2 and final part 3 (44 bytes).
    let (status, body) = put_part(
        &f.app,
        &format!("{session_uri}/parts/2"),
        &f.ops_auth,
        &payload[128..256],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["next_part_number"], 3);
    assert_eq!(body["uploaded_bytes"], 256);

    // Retrying stale part 1 (< next_part_number - 1) is rejected with 409 Conflict.
    let (status, _) = put_part(
        &f.app,
        &format!("{session_uri}/parts/1"),
        &f.ops_auth,
        &payload[..128],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, body) = put_part(
        &f.app,
        &format!("{session_uri}/parts/3"),
        &f.ops_auth,
        &payload[256..],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["next_part_number"], 4);
    assert_eq!(body["uploaded_bytes"], 300);

    // Complete finalizes the attachment, writes audit log, and deletes the session row.
    let resp = common::send_request(
        &f.app,
        Method::POST,
        &format!("{session_uri}/complete"),
        None,
        Some(&f.ops_auth),
        None,
    )
    .await;
    let (status, _, attachment) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{attachment}");
    assert_eq!(attachment["id"], upload_id);
    assert_eq!(attachment["size_bytes"], 300);
    assert_eq!(attachment["sha256"], expected_sha256);
    assert_eq!(attachment["visibility"], "internal");
    assert_eq!(attachment["filename"], "trace.bin");

    let session_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM attachment_upload_sessions WHERE id = $1")
            .bind(Uuid::parse_str(&upload_id).unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(session_count, 0);

    let audit_diffs: Value = sqlx::query_scalar(
        "SELECT diffs FROM ticket_audit_logs
         WHERE ticket_id = $1 AND action = 'attachment_added'",
    )
    .bind(f.ticket_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit_diffs["attachment_id"]["after"], upload_id);
    assert_eq!(audit_diffs["sha256"]["after"], expected_sha256);
    assert_eq!(audit_diffs["size_bytes"]["after"], 300);

    // Downloaded bytes match the original 300-byte payload.
    let dl = get_raw(
        &f.app,
        &format!("/api/v1/attachments/{upload_id}/download"),
        &f.ops_auth,
    )
    .await;
    assert_eq!(dl.status(), StatusCode::OK);
    assert_eq!(body_bytes(dl).await, payload);

    // Retrying complete returns the same finalized record idempotently.
    let resp = common::send_request(
        &f.app,
        Method::POST,
        &format!("{session_uri}/complete"),
        None,
        Some(&f.ops_auth),
        None,
    )
    .await;
    let (status, _, retry_attachment) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{retry_attachment}");
    assert_eq!(retry_attachment["id"], attachment["id"]);
    assert_eq!(retry_attachment["sha256"], attachment["sha256"]);
    assert_eq!(retry_attachment["size_bytes"], attachment["size_bytes"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn multipart_upload_validation_and_rbac_boundaries(pool: PgPool) {
    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.attachment_part_bytes = 128;
    config.attachment_max_bytes = 1024;
    let f = fixture(&pool, Some(config)).await;

    let ops_create = format!("/api/v1/tickets/{}/attachments/uploads", f.ticket_id);
    let portal_create = format!("/api/v1/portal/tickets/{}/attachments/uploads", f.ticket_id);

    // Zero-byte file -> 400.
    let resp = common::send_request(
        &f.app,
        Method::POST,
        &ops_create,
        Some(json!({
            "filename": "empty.bin",
            "content_type": "application/octet-stream",
            "size_bytes": 0,
            "visibility": "public"
        })),
        Some(&f.ops_auth),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // Oversized file -> 413.
    let resp = common::send_request(
        &f.app,
        Method::POST,
        &ops_create,
        Some(json!({
            "filename": "huge.bin",
            "content_type": "application/octet-stream",
            "size_bytes": 1025,
            "visibility": "public"
        })),
        Some(&f.ops_auth),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // Blocked extension and MIME -> 400.
    for (filename, content_type) in [("icon.svg", "image/svg+xml"), ("page.bin", "text/html")] {
        let resp = common::send_request(
            &f.app,
            Method::POST,
            &ops_create,
            Some(json!({
                "filename": filename,
                "content_type": content_type,
                "size_bytes": 64,
                "visibility": "public"
            })),
            Some(&f.ops_auth),
            None,
        )
        .await;
        assert_eq!(
            resp.status(),
            StatusCode::BAD_REQUEST,
            "expected 400 for {filename} ({content_type})"
        );
    }

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM attachment_upload_sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);

    // Alice creates a portal session.
    let resp = common::send_request(
        &f.app,
        Method::POST,
        &portal_create,
        Some(json!({
            "filename": "alice.bin",
            "content_type": "application/octet-stream",
            "size_bytes": 200
        })),
        Some(&f.alice_auth),
        None,
    )
    .await;
    let (status, _, alice_session) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{alice_session}");
    let alice_upload_id = alice_session["upload_id"].as_str().unwrap().to_string();
    let alice_portal_uri = format!("/api/v1/portal/attachments/uploads/{alice_upload_id}");
    let alice_ops_uri = format!("/api/v1/attachments/uploads/{alice_upload_id}");

    // Bob cannot GET / PUT / complete / DELETE Alice's portal session (404).
    assert_eq!(
        get_raw(&f.app, &alice_portal_uri, &f.bob_auth)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let (status, _) = put_part(
        &f.app,
        &format!("{alice_portal_uri}/parts/1"),
        &f.bob_auth,
        &[1u8; 128],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        common::send_request(
            &f.app,
            Method::POST,
            &format!("{alice_portal_uri}/complete"),
            None,
            Some(&f.bob_auth),
            None,
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        common::send_request(
            &f.app,
            Method::DELETE,
            &alice_portal_uri,
            None,
            Some(&f.bob_auth),
            None,
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );

    // Alice cannot access Operator upload routes (403).
    assert_eq!(
        common::send_request(
            &f.app,
            Method::POST,
            &ops_create,
            Some(json!({
                "filename": "nope.bin",
                "content_type": "application/octet-stream",
                "size_bytes": 64,
                "visibility": "public"
            })),
            Some(&f.alice_auth),
            None,
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get_raw(&f.app, &alice_ops_uri, &f.alice_auth)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );

    // Operator cannot access a portal upload session via Ops routes (404).
    assert_eq!(
        get_raw(&f.app, &alice_ops_uri, &f.ops_auth).await.status(),
        StatusCode::NOT_FOUND
    );
    let (status, _) = put_part(
        &f.app,
        &format!("{alice_ops_uri}/parts/1"),
        &f.ops_auth,
        &[1u8; 128],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        common::send_request(
            &f.app,
            Method::POST,
            &format!("{alice_ops_uri}/complete"),
            None,
            Some(&f.ops_auth),
            None,
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        common::send_request(
            &f.app,
            Method::DELETE,
            &alice_ops_uri,
            None,
            Some(&f.ops_auth),
            None,
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );

    // Expire Alice's session -> GET, PUT, and complete all return 404.
    sqlx::query(
        "UPDATE attachment_upload_sessions
         SET expires_at = NOW() - INTERVAL '1 second'
         WHERE id = $1",
    )
    .bind(Uuid::parse_str(&alice_upload_id).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        get_raw(&f.app, &alice_portal_uri, &f.alice_auth)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let (status, _) = put_part(
        &f.app,
        &format!("{alice_portal_uri}/parts/1"),
        &f.alice_auth,
        &[1u8; 128],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        common::send_request(
            &f.app,
            Method::POST,
            &format!("{alice_portal_uri}/complete"),
            None,
            Some(&f.alice_auth),
            None,
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );

    // Explicit DELETE aborts an active session (204) and subsequent GET returns 404.
    let resp = common::send_request(
        &f.app,
        Method::POST,
        &ops_create,
        Some(json!({
            "filename": "abort.bin",
            "content_type": "application/octet-stream",
            "size_bytes": 256,
            "visibility": "internal"
        })),
        Some(&f.ops_auth),
        None,
    )
    .await;
    let (status, _, abort_session) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{abort_session}");
    let abort_id = abort_session["upload_id"].as_str().unwrap();
    let abort_uri = format!("/api/v1/attachments/uploads/{abort_id}");
    assert_eq!(
        common::send_request(
            &f.app,
            Method::DELETE,
            &abort_uri,
            None,
            Some(&f.ops_auth),
            None,
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        get_raw(&f.app, &abort_uri, &f.ops_auth).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn portal_multipart_upload_and_ticket_closed_mid_upload(pool: PgPool) {
    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.attachment_part_bytes = 128;
    config.attachment_max_bytes = 1024;
    let (app, state) = common::test_app_with_config(pool.clone(), config);
    let store = state
        .storage
        .as_ref()
        .expect("test app configures storage")
        .clone();

    let alice_id = common::create_local_user(
        &pool,
        "alice-portal@example.com",
        "Alice",
        "AlicePassword123!",
        Role::Requester,
        true,
    )
    .await;
    let alice_auth = common::bearer_for(&state, alice_id, Role::Requester);

    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({ "ticket_type": "inquiry", "title": "Portal multipart upload" })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (status, _, ticket) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{ticket}");
    let ticket_id = Uuid::parse_str(ticket["id"].as_str().unwrap()).unwrap();

    let payload: Vec<u8> = (0..200u32).map(|i| ((i * 17 + 3) % 256) as u8).collect();
    let expected_sha256 = hex::encode(Sha256::digest(&payload));

    let portal_create = format!("/api/v1/portal/tickets/{ticket_id}/attachments/uploads");
    let resp = common::send_request(
        &app,
        Method::POST,
        &portal_create,
        Some(json!({
            "filename": "diag.bin",
            "content_type": "application/octet-stream",
            "size_bytes": payload.len()
        })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (status, _, session1) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{session1}");
    let upload1_id = session1["upload_id"].as_str().unwrap().to_string();
    assert_eq!(session1["total_parts"], 2);
    let session1_uri = format!("/api/v1/portal/attachments/uploads/{upload1_id}");

    let (status, _) = put_part(
        &app,
        &format!("{session1_uri}/parts/1"),
        &alice_auth,
        &payload[..128],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = put_part(
        &app,
        &format!("{session1_uri}/parts/2"),
        &alice_auth,
        &payload[128..],
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let resp = common::send_request(
        &app,
        Method::POST,
        &format!("{session1_uri}/complete"),
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    let (status, _, attachment) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{attachment}");
    assert_eq!(attachment["visibility"], "public");
    assert_eq!(attachment["comment_id"], Value::Null);
    assert_eq!(attachment["size_bytes"], 200);
    assert_eq!(attachment["sha256"], expected_sha256);

    let dl = get_raw(
        &app,
        &format!("/api/v1/portal/tickets/{ticket_id}/attachments/{upload1_id}/download"),
        &alice_auth,
    )
    .await;
    assert_eq!(dl.status(), StatusCode::OK);
    assert_eq!(body_bytes(dl).await, payload);

    // Start a second upload, upload all parts, then close the ticket before calling complete.
    let resp = common::send_request(
        &app,
        Method::POST,
        &portal_create,
        Some(json!({
            "filename": "late.bin",
            "content_type": "application/octet-stream",
            "size_bytes": payload.len()
        })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (status, _, session2) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{session2}");
    let upload2_id = session2["upload_id"].as_str().unwrap().to_string();
    let session2_uri = format!("/api/v1/portal/attachments/uploads/{upload2_id}");

    let (status, _) = put_part(
        &app,
        &format!("{session2_uri}/parts/1"),
        &alice_auth,
        &payload[..128],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = put_part(
        &app,
        &format!("{session2_uri}/parts/2"),
        &alice_auth,
        &payload[128..],
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (storage_key, multipart_upload_id): (String, String) = sqlx::query_as(
        "SELECT storage_key, multipart_upload_id
         FROM attachment_upload_sessions
         WHERE id = $1",
    )
    .bind(Uuid::parse_str(&upload2_id).unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();

    sqlx::query("UPDATE tickets SET status = 'closed', closed_at = NOW() WHERE id = $1")
        .bind(ticket_id)
        .execute(&pool)
        .await
        .unwrap();

    let resp = common::send_request(
        &app,
        Method::POST,
        &format!("{session2_uri}/complete"),
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    let remaining_sessions: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM attachment_upload_sessions WHERE id = $1")
            .bind(Uuid::parse_str(&upload2_id).unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(remaining_sessions, 0);

    let attachment_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM ticket_attachments WHERE ticket_id = $1")
            .bind(ticket_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(attachment_count, 1);

    let complete_err = store
        .complete_multipart(
            &object_store::path::Path::from(storage_key.as_str()),
            &multipart_upload_id,
            Vec::new(),
        )
        .await;
    assert!(
        complete_err.is_err(),
        "expected S3 multipart upload to be aborted when ticket closed mid-upload"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn upload_gc_sweep_aborts_and_deletes_only_expired_unleased_sessions(pool: PgPool) {
    use kinet_api::attachments::gc::run_upload_gc_sweep;
    use object_store::path::Path as StorePath;

    let (_app, state) = common::test_app(pool.clone());
    let store = state.storage.as_ref().expect("test app configures storage");
    let ops_id = common::create_local_user(
        &pool,
        "gc-ops@example.com",
        "GC Ops",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, status, requester_email, tenant_id)
         VALUES ($1, 'INQ-9001', 'inquiry', 'GC test ticket', 'new', 'req@example.com', '01950000-0000-7000-8000-000000000001')",
    )
    .bind(ticket_id)
    .execute(&pool)
    .await
    .unwrap();

    let id_expired = Uuid::now_v7();
    let id_active = Uuid::now_v7();
    let id_leased = Uuid::now_v7();
    let id_missing = Uuid::now_v7();

    let key_expired = format!("tickets/{ticket_id}/{id_expired}");
    let key_active = format!("tickets/{ticket_id}/{id_active}");
    let key_leased = format!("tickets/{ticket_id}/{id_leased}");
    let key_missing = format!("tickets/{ticket_id}/{id_missing}");

    let upload_expired = store
        .create_multipart(&StorePath::from(key_expired.as_str()))
        .await
        .unwrap();
    let upload_active = store
        .create_multipart(&StorePath::from(key_active.as_str()))
        .await
        .unwrap();
    let upload_leased = store
        .create_multipart(&StorePath::from(key_leased.as_str()))
        .await
        .unwrap();

    let sha_state = [0u8; 32];
    let insert_session = |id: Uuid,
                          storage_key: &str,
                          multipart_upload_id: &str,
                          expires_expr: &str,
                          lease_expr: &str| {
        let sql = format!(
            "INSERT INTO attachment_upload_sessions (
                 id, ticket_id, uploaded_by, workspace, visibility, filename, content_type,
                 expected_size_bytes, part_size_bytes, total_parts, storage_key,
                 multipart_upload_id, sha256_state, expires_at, gc_claimed_until, tenant_id
             ) VALUES (
                 $1, $2, $3, 'ops', 'internal', 'blob.bin', 'application/octet-stream',
                 1024, 512, 2, $4, $5, $6, {expires_expr}, {lease_expr}
             , '01950000-0000-7000-8000-000000000001')"
        );
        let pool = pool.clone();
        let storage_key = storage_key.to_string();
        let multipart_upload_id = multipart_upload_id.to_string();
        async move {
            sqlx::query(&sql)
                .bind(id)
                .bind(ticket_id)
                .bind(ops_id)
                .bind(storage_key)
                .bind(multipart_upload_id)
                .bind(&sha_state[..])
                .execute(&pool)
                .await
                .unwrap();
        }
    };

    insert_session(
        id_expired,
        &key_expired,
        &upload_expired,
        "NOW() - INTERVAL '1 minute'",
        "NULL",
    )
    .await;
    insert_session(
        id_active,
        &key_active,
        &upload_active,
        "NOW() + INTERVAL '30 minutes'",
        "NULL",
    )
    .await;
    insert_session(
        id_leased,
        &key_leased,
        &upload_leased,
        "NOW() - INTERVAL '1 minute'",
        "NOW() + INTERVAL '4 minutes'",
    )
    .await;
    insert_session(
        id_missing,
        &key_missing,
        "nonexistent-multipart-upload-id",
        "NOW() - INTERVAL '1 minute'",
        "NULL",
    )
    .await;

    let stats = run_upload_gc_sweep(&pool, store).await.unwrap();
    assert_eq!(stats.claimed, 2);
    assert_eq!(stats.cleaned, 2);
    assert_eq!(stats.failed, 0);

    let remaining: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM attachment_upload_sessions ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    let mut expected_remaining = vec![id_active, id_leased];
    expected_remaining.sort();
    assert_eq!(remaining, expected_remaining);

    // Row 2 and row 3 must keep their original gc_claimed_until state untouched.
    let active_lease: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT gc_claimed_until FROM attachment_upload_sessions WHERE id = $1")
            .bind(id_active)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(active_lease.is_none());

    let leased_until: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT gc_claimed_until FROM attachment_upload_sessions WHERE id = $1")
            .bind(id_leased)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(leased_until.is_some());

    // Row 1's multipart upload was aborted in object storage so completing it must fail.
    let complete_err = store
        .complete_multipart(
            &StorePath::from(key_expired.as_str()),
            &upload_expired,
            Vec::new(),
        )
        .await;
    assert!(
        complete_err.is_err(),
        "expected complete_multipart to fail for aborted upload"
    );
}

/// Send a raw HTTP/1.1 `PUT` request over TCP, writing the entire payload before reading the
/// response (matching `nginx` with `proxy_request_buffering off` streaming a 5 MiB part).
async fn raw_http_put(
    addr: std::net::SocketAddr,
    path: &str,
    auth: &str,
    body: &[u8],
) -> (u16, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let head = format!(
        "PUT {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: {auth}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream
        .write_all(body)
        .await
        .expect("server must drain unread part body instead of resetting the TCP connection");
    stream.flush().await.unwrap();

    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let response_text = String::from_utf8(response).unwrap();
    let status_line = response_text.lines().next().unwrap_or_default();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("0")
        .parse()
        .unwrap_or(0);
    let body_text = response_text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    (status, body_text)
}

#[sqlx::test(migrations = "./migrations")]
async fn part_upload_early_rejections_drain_request_body_over_http(pool: PgPool) {
    let f = fixture(&pool, None).await;
    let part_bytes = 5 * 1024 * 1024usize;

    let resp = common::send_request(
        &f.app,
        Method::POST,
        &format!("/api/v1/tickets/{}/attachments/uploads", f.ticket_id),
        Some(json!({
            "filename": "large-capture.bin",
            "content_type": "application/octet-stream",
            "size_bytes": (part_bytes as u64) + 1024,
            "visibility": "internal",
            "comment_id": null
        })),
        Some(&f.ops_auth),
        None,
    )
    .await;
    let (status, _, session) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{session}");
    let upload_id = session["upload_id"].as_str().unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, f.app).await;
    });

    let full_part = vec![0x5Au8; part_bytes];

    // 1. Early 401 Unauthorized (auth extractor rejects before handler body read).
    let (status, body) = raw_http_put(
        addr,
        &format!("/api/v1/attachments/uploads/{upload_id}/parts/1"),
        "Bearer invalid.jwt.token",
        &full_part,
    )
    .await;
    assert_eq!(status, 401, "expected 401 JSON response, got body: {body}");
    assert!(body.contains("\"unauthorized\""), "{body}");

    // 2. Early 409 Conflict (out-of-order part 2 before part 1).
    let (status, body) = raw_http_put(
        addr,
        &format!("/api/v1/attachments/uploads/{upload_id}/parts/2"),
        &f.ops_auth,
        &full_part,
    )
    .await;
    assert_eq!(status, 409, "expected 409 JSON response, got body: {body}");
    assert!(body.contains("\"conflict\""), "{body}");

    // 3. Early 404 Not Found on portal part upload (missing/expired session).
    let (status, body) = raw_http_put(
        addr,
        &format!(
            "/api/v1/portal/attachments/uploads/{}/parts/1",
            Uuid::now_v7()
        ),
        &f.alice_auth,
        &full_part,
    )
    .await;
    assert_eq!(status, 404, "expected 404 JSON response, got body: {body}");
    assert!(body.contains("\"not_found\""), "{body}");

    // 4. Oversized 413 Payload Too Large leaving 256 KiB unread past the 5 MiB cutoff.
    let oversized_part = vec![0xA5u8; part_bytes + 256 * 1024];
    let (status, body) = raw_http_put(
        addr,
        &format!("/api/v1/attachments/uploads/{upload_id}/parts/1"),
        &f.ops_auth,
        &oversized_part,
    )
    .await;
    assert_eq!(status, 413, "expected 413 JSON response, got body: {body}");
    assert!(body.contains("\"payload_too_large\""), "{body}");

    server.abort();
}

/// Read an HTTP/1.1 response from an already-connected TCP stream and return `(status, body)`.
async fn read_raw_http_response(stream: &mut tokio::net::TcpStream) -> (u16, String) {
    use tokio::io::AsyncReadExt;

    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let response_text = String::from_utf8_lossy(&response).to_string();
    let status_line = response_text.lines().next().unwrap_or_default();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("0")
        .parse()
        .unwrap_or(0);
    let body_text = response_text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    (status, body_text)
}

#[sqlx::test(migrations = "./migrations")]
async fn slow_part_upload_hits_idle_and_total_timeouts_and_releases_permit(pool: PgPool) {
    use tokio::io::AsyncWriteExt;

    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.attachment_part_bytes = 128;
    config.attachment_max_bytes = 512;
    config.attachment_upload_concurrency = 1;
    config.attachment_upload_per_user_concurrency = 1;
    config.attachment_upload_per_tenant_concurrency = 1;
    config.attachment_upload_idle_timeout = std::time::Duration::from_millis(100);
    config.attachment_upload_total_timeout = std::time::Duration::from_millis(300);
    let f = fixture(&pool, Some(config)).await;

    let resp = common::send_request(
        &f.app,
        Method::POST,
        &format!("/api/v1/tickets/{}/attachments/uploads", f.ticket_id),
        Some(json!({
            "filename": "slow.bin",
            "content_type": "application/octet-stream",
            "size_bytes": 128,
            "visibility": "public"
        })),
        Some(&f.ops_auth),
        None,
    )
    .await;
    let (status, _, session) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{session}");
    let upload_id = session["upload_id"].as_str().unwrap();
    let part_uri = format!("/api/v1/attachments/uploads/{upload_id}/parts/1");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_app = f.app.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, server_app).await;
    });

    // 1. Stalled part upload triggers idle timeout -> 408 Request Timeout.
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let head = format!(
        "PUT {part_uri} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: {}\r\nContent-Type: application/octet-stream\r\nContent-Length: 128\r\nConnection: close\r\n\r\n",
        f.ops_auth
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(b"0123456789").await.unwrap();
    stream.flush().await.unwrap();
    let (status, err_body) = read_raw_http_response(&mut stream).await;
    assert_eq!(status, 408, "expected 408 idle timeout, got: {err_body}");
    assert!(err_body.contains("\"request_timeout\""), "{err_body}");

    // 2. Trickled part upload (sending 1 byte every 40ms, faster than 100ms idle timeout)
    //    hits the 300ms total deadline -> 408 Request Timeout.
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    let (mut reader, mut writer) = stream.into_split();
    let trickle = tokio::spawn(async move {
        for _ in 0..30 {
            if writer.write_all(b"x").await.is_err() || writer.flush().await.is_err() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        }
    });
    let mut resp_buf = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut resp_buf)
        .await
        .unwrap();
    trickle.abort();
    let resp_text = String::from_utf8_lossy(&resp_buf).to_string();
    assert!(
        resp_text.starts_with("HTTP/1.1 408 "),
        "expected 408 total timeout, got: {resp_text}"
    );
    assert!(resp_text.contains("\"request_timeout\""), "{resp_text}");

    // 3. Permits were released after both timeouts so a normal part upload immediately succeeds.
    let (status, ok_body) = put_part(&f.app, &part_uri, &f.ops_auth, &[0x42u8; 128]).await;
    assert_eq!(status, StatusCode::OK, "{ok_body}");

    server.abort();
}

#[sqlx::test(migrations = "./migrations")]
async fn per_user_per_tenant_and_session_upload_limits_prevent_cross_tenant_starvation(
    pool: PgPool,
) {
    use tokio::io::AsyncWriteExt;

    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.attachment_part_bytes = 128;
    config.attachment_max_bytes = 512;
    config.attachment_upload_concurrency = 2;
    config.attachment_upload_per_tenant_concurrency = 1;
    config.attachment_upload_per_user_concurrency = 1;
    config.attachment_upload_idle_timeout = std::time::Duration::from_secs(5);
    config.attachment_upload_total_timeout = std::time::Duration::from_secs(10);
    let (app, state) = common::test_app_with_config(pool.clone(), config);

    // Tenant A (default) with operator A1 and operator A2.
    let ops_a1 = common::create_local_user(
        &pool,
        "a1@example.com",
        "Ops A1",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let ops_a2 = common::create_local_user(
        &pool,
        "a2@example.com",
        "Ops A2",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let auth_a1 = common::bearer_for(&state, ops_a1, Role::Operator);
    let auth_a2 = common::bearer_for(&state, ops_a2, Role::Operator);
    let ticket_a = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, status, requester_email, tenant_id)
         VALUES ($1, 'INQ-A1', 'inquiry', 'Tenant A', 'new', 'req@a.example', $2)",
    )
    .bind(ticket_a)
    .bind(kinet_api::auth::DEFAULT_TENANT_ID)
    .execute(&pool)
    .await
    .unwrap();

    // Tenant B with operator B1.
    let tenant_b = Uuid::now_v7();
    sqlx::query("INSERT INTO tenants (id, slug, display_name) VALUES ($1, 'tenant-b', 'Tenant B')")
        .bind(tenant_b)
        .execute(&pool)
        .await
        .unwrap();
    let ops_b1 = common::create_tenant_user(
        &pool,
        tenant_b,
        "b1@example.com",
        "Ops B1",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let auth_b1 = format!(
        "Bearer {}",
        state
            .jwt
            .issue_access_token(ops_b1, Role::Operator, Some(tenant_b))
            .unwrap()
    );
    let ticket_b = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, status, requester_email, tenant_id)
         VALUES ($1, 'INQ-B1', 'inquiry', 'Tenant B', 'new', 'req@b.example', $2)",
    )
    .bind(ticket_b)
    .bind(tenant_b)
    .execute(&pool)
    .await
    .unwrap();

    // Create a multipart upload session for A1.
    let resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/tickets/{ticket_a}/attachments/uploads"),
        Some(json!({
            "filename": "a1.bin",
            "content_type": "application/octet-stream",
            "size_bytes": 128,
            "visibility": "public"
        })),
        Some(&auth_a1),
        None,
    )
    .await;
    let (status, _, session_a1) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{session_a1}");
    let upload_a1 = session_a1["upload_id"].as_str().unwrap().to_string();
    let part_uri_a1 = format!("/api/v1/attachments/uploads/{upload_a1}/parts/1");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_app = app.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, server_app).await;
    });

    // Start a slow part upload for A1 holding Tenant A's 1 permit (of 2 global permits).
    let mut hold_stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let head = format!(
        "PUT {part_uri_a1} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: {auth_a1}\r\nContent-Type: application/octet-stream\r\nContent-Length: 128\r\nConnection: close\r\n\r\n"
    );
    hold_stream.write_all(head.as_bytes()).await.unwrap();
    hold_stream.write_all(&[0x77u8; 1]).await.unwrap();
    hold_stream.flush().await.unwrap();

    // Wait briefly so the in-flight request has acquired its upload permit.
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;

    // 1. Duplicate parallel part upload for the same session -> 409 Conflict.
    let (status, dup_body) = put_part(&app, &part_uri_a1, &auth_a1, &[1u8; 128]).await;
    assert_eq!(status, StatusCode::CONFLICT, "{dup_body}");

    // 2. Same user (A1) trying a single-POST upload -> 429 Too Many Requests.
    let (status, user_cap_body) = upload(
        &app,
        &format!("/api/v1/tickets/{ticket_a}/attachments"),
        &auth_a1,
        &[("visibility", "public")],
        "extra.txt",
        "text/plain",
        b"hi",
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{user_cap_body}");

    // 3. Another user in the same tenant (A2) -> 429 Too Many Requests (per-tenant cap = 1).
    let (status, tenant_cap_body) = upload(
        &app,
        &format!("/api/v1/tickets/{ticket_a}/attachments"),
        &auth_a2,
        &[("visibility", "public")],
        "extra2.txt",
        "text/plain",
        b"hi",
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{tenant_cap_body}");

    // 4. Tenant B is NOT starved and succeeds immediately using the 2nd global permit!
    let (status, tenant_b_body) = upload(
        &app,
        &format!("/api/v1/tickets/{ticket_b}/attachments"),
        &auth_b1,
        &[("visibility", "public")],
        "b.txt",
        "text/plain",
        b"hello from tenant B",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{tenant_b_body}");

    // Complete A1's held part upload cleanly.
    hold_stream.write_all(&[0x77u8; 127]).await.unwrap();
    hold_stream.flush().await.unwrap();
    let (held_status, held_body) = read_raw_http_response(&mut hold_stream).await;
    assert_eq!(held_status, 200, "{held_body}");

    server.abort();
}

#[sqlx::test(migrations = "./migrations")]
async fn single_post_checks_ticket_before_reading_body_and_enforces_timeouts(pool: PgPool) {
    use tokio::io::AsyncWriteExt;

    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.attachment_upload_idle_timeout = std::time::Duration::from_millis(100);
    config.attachment_upload_total_timeout = std::time::Duration::from_millis(300);
    let f = fixture(&pool, Some(config)).await;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_app = f.app.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, server_app).await;
    });

    // 1. Operator upload to nonexistent ticket rejects with 404 IMMEDIATELY without reading a stalled body.
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let missing_uri = format!("/api/v1/tickets/{}/attachments", Uuid::now_v7());
    let req_head = format!(
        "POST {missing_uri} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: {}\r\nContent-Type: multipart/form-data; boundary={BOUNDARY}\r\nContent-Length: 1024\r\nConnection: close\r\n\r\n",
        f.ops_auth
    );
    stream.write_all(req_head.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    let (status, body) = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        read_raw_http_response(&mut stream),
    )
    .await
    .expect("missing ticket check must not wait on stalled request body");
    assert_eq!(status, 404, "{body}");

    // 2. Portal upload to another user's ticket rejects with 404 IMMEDIATELY without reading a stalled body.
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let portal_uri = format!("/api/v1/portal/tickets/{}/attachments", f.ticket_id);
    let req_head = format!(
        "POST {portal_uri} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: {}\r\nContent-Type: multipart/form-data; boundary={BOUNDARY}\r\nContent-Length: 1024\r\nConnection: close\r\n\r\n",
        f.bob_auth
    );
    stream.write_all(req_head.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    let (status, body) = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        read_raw_http_response(&mut stream),
    )
    .await
    .expect("unauthorized portal ticket check must not wait on stalled request body");
    assert_eq!(status, 404, "{body}");

    // 3. Stalled single-POST upload to a valid ticket hits idle timeout -> 408 Request Timeout.
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let prefix = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"slow.txt\"\r\nContent-Type: text/plain\r\n\r\nhello"
    );
    let req_head = format!(
        "POST {portal_uri} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: {}\r\nContent-Type: multipart/form-data; boundary={BOUNDARY}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        f.alice_auth,
        prefix.len() + 256
    );
    stream.write_all(req_head.as_bytes()).await.unwrap();
    stream.write_all(prefix.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    let (status, body) = read_raw_http_response(&mut stream).await;
    assert_eq!(status, 408, "expected 408 idle timeout, got: {body}");
    assert!(body.contains("\"request_timeout\""), "{body}");

    server.abort();
}

#[sqlx::test(migrations = "./migrations")]
async fn enforces_per_tenant_attachment_quota_and_per_user_open_session_cap(pool: PgPool) {
    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.attachment_part_bytes = 128;
    config.attachment_max_bytes = 256;
    config.tenant_max_attachment_bytes = 200;
    config.max_open_upload_sessions_per_user = 2;
    let f = fixture(&pool, Some(config)).await;

    let single_uri = format!("/api/v1/tickets/{}/attachments", f.ticket_id);
    let multipart_uri = format!("/api/v1/tickets/{}/attachments/uploads", f.ticket_id);

    // Upload 100 bytes via single-POST -> 100 / 200 used.
    let (status, first) = upload(
        &f.app,
        &single_uri,
        &f.ops_auth,
        &[("visibility", "public")],
        "one.bin",
        "application/octet-stream",
        &[b'a'; 100],
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    let first_id = first["id"].as_str().unwrap().to_string();

    // Open a 60-byte multipart session -> 160 / 200 reserved (1 of 2 open sessions).
    let resp = common::send_request(
        &f.app,
        Method::POST,
        &multipart_uri,
        Some(json!({
            "filename": "part1.bin",
            "content_type": "application/octet-stream",
            "size_bytes": 60,
            "visibility": "public"
        })),
        Some(&f.ops_auth),
        None,
    )
    .await;
    let (status, _, sess1) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{sess1}");
    let sess1_id = sess1["upload_id"].as_str().unwrap().to_string();

    // Single-POST of 41 bytes would bring total to 201 > 200 -> 413 Payload Too Large.
    let (status, err_single) = upload(
        &f.app,
        &single_uri,
        &f.ops_auth,
        &[("visibility", "public")],
        "over.bin",
        "application/octet-stream",
        &[b'b'; 41],
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{err_single}");

    // Multipart session of 41 bytes would also bring total to 201 > 200 -> 413 Payload Too Large.
    let resp = common::send_request(
        &f.app,
        Method::POST,
        &multipart_uri,
        Some(json!({
            "filename": "over-mp.bin",
            "content_type": "application/octet-stream",
            "size_bytes": 41,
            "visibility": "public"
        })),
        Some(&f.ops_auth),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // Open a second 30-byte multipart session -> 190 / 200 reserved (2 of 2 open sessions).
    let resp = common::send_request(
        &f.app,
        Method::POST,
        &multipart_uri,
        Some(json!({
            "filename": "part2.bin",
            "content_type": "application/octet-stream",
            "size_bytes": 30,
            "visibility": "public"
        })),
        Some(&f.ops_auth),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::CREATED);

    // A 3rd open session for the same user (even 5 bytes, within 200-byte quota) -> 429 Too Many Requests.
    let resp = common::send_request(
        &f.app,
        Method::POST,
        &multipart_uri,
        Some(json!({
            "filename": "part3.bin",
            "content_type": "application/octet-stream",
            "size_bytes": 5,
            "visibility": "public"
        })),
        Some(&f.ops_auth),
        None,
    )
    .await;
    let (status, _, sess_cap_err) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{sess_cap_err}");

    // Another user in the same tenant (Alice via portal) still has her own open-session allowance
    // and can open a 10-byte session (190 + 10 = 200).
    let resp = common::send_request(
        &f.app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{}/attachments/uploads", f.ticket_id),
        Some(json!({
            "filename": "alice-fit.bin",
            "content_type": "application/octet-stream",
            "size_bytes": 10
        })),
        Some(&f.alice_auth),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::CREATED);

    // Aborting sess1 frees 60 bytes and 1 open session slot for Ops.
    let resp = common::send_request(
        &f.app,
        Method::DELETE,
        &format!("/api/v1/attachments/uploads/{sess1_id}"),
        None,
        Some(&f.ops_auth),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);

    // Deleting the first attachment frees 100 bytes; Ops can now upload a 100-byte file again.
    let resp = common::send_request(
        &f.app,
        Method::DELETE,
        &format!("/api/v1/attachments/{first_id}"),
        None,
        Some(&f.ops_auth),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);

    let (status, ok_after_free) = upload(
        &f.app,
        &single_uri,
        &f.ops_auth,
        &[("visibility", "public")],
        "after-free.bin",
        "application/octet-stream",
        &[b'c'; 100],
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{ok_after_free}");
}

#[sqlx::test(migrations = "./migrations")]
async fn strips_bidi_overrides_and_rejects_hardened_executable_denylist(pool: PgPool) {
    let f = fixture(&pool, None).await;
    let ops_single = format!("/api/v1/tickets/{}/attachments", f.ticket_id);
    let portal_multipart = format!("/api/v1/portal/tickets/{}/attachments/uploads", f.ticket_id);

    // F46: Bidi override in filename is stripped on both single-POST and multipart endpoints.
    let (status, single_rec) = upload(
        &f.app,
        &ops_single,
        &f.ops_auth,
        &[("visibility", "public")],
        "invoice\u{202E}fdp.docm",
        "application/octet-stream",
        b"docm-bytes",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{single_rec}");
    assert_eq!(single_rec["filename"], "invoicefdp.docm");

    let resp = common::send_request(
        &f.app,
        Method::POST,
        &portal_multipart,
        Some(json!({
            "filename": "report\u{2066}\u{202E}gpj.pdf.",
            "content_type": "application/pdf",
            "size_bytes": 64
        })),
        Some(&f.alice_auth),
        None,
    )
    .await;
    let (status, _, mp_rec) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{mp_rec}");
    assert_eq!(mp_rec["filename"], "reportgpj.pdf");

    // F48: Trailing dot bypasses and expanded script/executable extensions are rejected.
    for blocked in [
        "tool.exe.",
        "tool.exe. . ",
        "error-report.wsf",
        "shortcut.lnk",
        "script.jse",
        "macro.vbe",
        "panel.cpl",
        "patch.msp",
        "disk.iso",
        "run.appref-ms",
    ] {
        let (status, _) = upload(
            &f.app,
            &ops_single,
            &f.ops_auth,
            &[("visibility", "public")],
            blocked,
            "application/octet-stream",
            b"payload",
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "expected single-POST to reject '{blocked}'"
        );

        let resp = common::send_request(
            &f.app,
            Method::POST,
            &portal_multipart,
            Some(json!({
                "filename": blocked,
                "content_type": "application/octet-stream",
                "size_bytes": 64
            })),
            Some(&f.alice_auth),
            None,
        )
        .await;
        assert_eq!(
            resp.status(),
            StatusCode::BAD_REQUEST,
            "expected multipart init to reject '{blocked}'"
        );
    }
}
