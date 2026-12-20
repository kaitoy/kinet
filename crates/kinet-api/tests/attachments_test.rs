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

    // Detail response lists the attachment.
    let resp = get_raw(
        &f.app,
        &format!("/api/v1/tickets/{}", f.ticket_id),
        &f.ops_auth,
    )
    .await;
    let (_, _, detail) = common::read_response_json(resp).await;
    assert_eq!(detail["attachments"].as_array().unwrap().len(), 1);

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

    // Portal detail only lists public attachments.
    let resp = get_raw(
        &f.app,
        &format!("/api/v1/portal/tickets/{}", f.ticket_id),
        &f.alice_auth,
    )
    .await;
    let (_, _, detail) = common::read_response_json(resp).await;
    let listed: Vec<&str> = detail["attachments"]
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
            Some(json!({ "email": email, "password": password })),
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
        "INSERT INTO ticket_comments (id, ticket_id, author_id, visibility, body)
         VALUES ($1, $2, $3, 'internal', 'note')",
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
        "INSERT INTO ticket_comments (id, ticket_id, author_id, visibility, body)
         VALUES ($1, $2, $3, 'internal', 'late note')",
    )
    .bind(Uuid::parse_str(&pending).unwrap())
    .bind(f.ticket_id)
    .bind(f.ops_id)
    .execute(&pool)
    .await
    .unwrap();
    let resp = get_raw(
        &f.app,
        &format!("/api/v1/portal/tickets/{}", f.ticket_id),
        &f.alice_auth,
    )
    .await;
    let (_, _, detail) = common::read_response_json(resp).await;
    assert_eq!(detail["attachments"], json!([]));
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
