mod common;

use axum::http::{Method, StatusCode};
use kinet_api::auth::Role;
use kinet_api::tickets::{run_archive_sweep, spawn_archive_scheduler, ArchiveStats};
use serde_json::{json, Value};
use uuid::Uuid;

struct SeedTicket<'a> {
    ticket_key: &'a str,
    ticket_type: &'a str,
    title: &'a str,
    description: &'a str,
    status: &'a str,
    priority: &'a str,
    requester_id: Uuid,
    assignee_id: Option<Uuid>,
    closed_days_ago: Option<i32>,
    is_archived: bool,
}

async fn insert_ticket(pool: &sqlx::PgPool, seed: SeedTicket<'_>) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tickets (
             id, ticket_key, ticket_type, title, description, status, priority,
             requester_id, assignee_id, details, version, is_archived,
             created_at, updated_at, closed_at, tenant_id
         )
         VALUES (
             $1, $2, $3, $4, $5, $6, $7,
             $8, $9, '{}'::jsonb, 1, $10,
             NOW() - make_interval(days => COALESCE($11, 1) + 5),
             NOW() - make_interval(days => COALESCE($11, 1)),
             CASE WHEN $11 IS NULL THEN NULL ELSE NOW() - make_interval(days => $11) END
         , '01950000-0000-7000-8000-000000000001')",
    )
    .bind(id)
    .bind(seed.ticket_key)
    .bind(seed.ticket_type)
    .bind(seed.title)
    .bind(seed.description)
    .bind(seed.status)
    .bind(seed.priority)
    .bind(seed.requester_id)
    .bind(seed.assignee_id)
    .bind(seed.is_archived)
    .bind(seed.closed_days_ago)
    .execute(pool)
    .await
    .expect("insert test ticket");

    id
}

async fn insert_comment(
    pool: &sqlx::PgPool,
    ticket_id: Uuid,
    author_id: Uuid,
    visibility: &str,
    body: &str,
    is_archived: bool,
    seconds_offset: i32,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO ticket_comments (
             id, ticket_id, author_id, visibility, body, is_archived, created_at, updated_at, tenant_id
         )
         VALUES (
             $1, $2, $3, $4, $5, $6,
             NOW() + make_interval(secs => $7),
             NOW() + make_interval(secs => $7)
         , '01950000-0000-7000-8000-000000000001')",
    )
    .bind(id)
    .bind(ticket_id)
    .bind(author_id)
    .bind(visibility)
    .bind(body)
    .bind(is_archived)
    .bind(seconds_offset)
    .execute(pool)
    .await
    .expect("insert test comment");

    id
}

async fn insert_link(
    pool: &sqlx::PgPool,
    source_ticket_id: Uuid,
    target_ticket_id: Uuid,
    link_type: &str,
    created_by: Uuid,
    is_archived: bool,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO ticket_links (
             id, source_ticket_id, target_ticket_id, link_type, created_by, is_archived, tenant_id
         )
         VALUES ($1, $2, $3, $4, $5, $6, '01950000-0000-7000-8000-000000000001')",
    )
    .bind(id)
    .bind(source_ticket_id)
    .bind(target_ticket_id)
    .bind(link_type)
    .bind(created_by)
    .bind(is_archived)
    .execute(pool)
    .await
    .expect("insert test link");

    id
}

// Review Focus #5: Partial-archive link retention & full-context reopen
#[sqlx::test(migrations = "./migrations")]
async fn archive_sweep_keeps_link_active_while_one_endpoint_open_and_reopen_restores_all(
    pool: sqlx::PgPool,
) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = common::create_local_user(
        &pool,
        "ops@example.com",
        "Ops One",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);

    // Ticket A (incident, closed 95 days ago, with 1 comment)
    let ticket_a = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "INC-1",
            ticket_type: "incident",
            title: "Checkout latency spike",
            description: "Timeouts on checkout service",
            status: "closed",
            priority: "high",
            requester_id: ops_id,
            assignee_id: Some(ops_id),
            closed_days_ago: Some(95),
            is_archived: false,
        },
    )
    .await;
    let comment_a = insert_comment(
        &pool,
        ticket_a,
        ops_id,
        "internal",
        "Root cause tracked in PRB-1",
        false,
        0,
    )
    .await;

    // Ticket B (problem, open) + Link A -> B (caused_by)
    let ticket_b = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "PRB-1",
            ticket_type: "problem",
            title: "Connection pool exhaustion",
            description: "Investigating pool sizing",
            status: "investigating",
            priority: "high",
            requester_id: ops_id,
            assignee_id: Some(ops_id),
            closed_days_ago: None,
            is_archived: false,
        },
    )
    .await;
    let link_ab = insert_link(&pool, ticket_a, ticket_b, "caused_by", ops_id, false).await;

    // First sweep: A is >90d closed, B is open -> A + comment archived, Link A->B MUST stay active!
    let stats_1 = run_archive_sweep(&pool, 90)
        .await
        .expect("first archive sweep");
    assert_eq!(
        stats_1,
        ArchiveStats {
            acquired_lock: true,
            archived_tickets: 1,
            archived_comments: 1,
            archived_links: 0,
            archived_attachments: 0,
            archived_watchers: 0,
            archived_approvals: 0,
        }
    );

    let a_archived: bool = sqlx::query_scalar("SELECT is_archived FROM tickets WHERE id = $1")
        .bind(ticket_a)
        .fetch_one(&pool)
        .await
        .unwrap();
    let comment_archived: bool =
        sqlx::query_scalar("SELECT is_archived FROM ticket_comments WHERE id = $1")
            .bind(comment_a)
            .fetch_one(&pool)
            .await
            .unwrap();
    let link_archived_1: bool =
        sqlx::query_scalar("SELECT is_archived FROM ticket_links WHERE id = $1")
            .bind(link_ab)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(a_archived);
    assert!(comment_archived);
    assert!(!link_archived_1, "link must remain active while B is open");

    // Close Ticket B 95 days ago and sweep again -> now B and Link A->B both archive!
    sqlx::query(
        "UPDATE tickets
         SET status = 'closed',
             closed_at = NOW() - INTERVAL '95 days',
             updated_at = NOW() - INTERVAL '95 days'
         WHERE id = $1",
    )
    .bind(ticket_b)
    .execute(&pool)
    .await
    .unwrap();

    let stats_2 = run_archive_sweep(&pool, 90)
        .await
        .expect("second archive sweep");
    assert_eq!(
        stats_2,
        ArchiveStats {
            acquired_lock: true,
            archived_tickets: 1,
            archived_comments: 0,
            archived_links: 1,
            archived_attachments: 0,
            archived_watchers: 0,
            archived_approvals: 0,
        }
    );

    let link_archived_2: bool =
        sqlx::query_scalar("SELECT is_archived FROM ticket_links WHERE id = $1")
            .bind(link_ab)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        link_archived_2,
        "link must archive once both endpoints are archived"
    );

    // Reopen A as Operator -> restores A, A's comment, and Link A->B in one transaction
    let reopen_resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/tickets/{ticket_a}/reopen"),
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (reopen_status, _, reopen_body) = common::read_response_json(reopen_resp).await;
    assert_eq!(
        reopen_status,
        StatusCode::OK,
        "reopen failed: {reopen_body}"
    );
    assert_eq!(reopen_body["id"], ticket_a.to_string());
    assert_eq!(reopen_body["status"], "in_progress");
    assert_eq!(reopen_body["closed_at"], Value::Null);
    assert_eq!(reopen_body["is_archived"], false);
    assert_eq!(reopen_body["version"], 2);

    let comment_archived_after: bool =
        sqlx::query_scalar("SELECT is_archived FROM ticket_comments WHERE id = $1")
            .bind(comment_a)
            .fetch_one(&pool)
            .await
            .unwrap();
    let link_archived_after: bool =
        sqlx::query_scalar("SELECT is_archived FROM ticket_links WHERE id = $1")
            .bind(link_ab)
            .fetch_one(&pool)
            .await
            .unwrap();
    let b_archived_after: bool =
        sqlx::query_scalar("SELECT is_archived FROM tickets WHERE id = $1")
            .bind(ticket_b)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!comment_archived_after, "comment must be un-archived");
    assert!(!link_archived_after, "connected link must be un-archived");
    assert!(b_archived_after, "unrelated peer B stays archived");

    // Audit log records "reopened" with actor_display_name and status + is_archived diffs
    let audit_resp = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/tickets/{ticket_a}/audit-logs"),
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (audit_status, audit_headers, audit_body) = common::read_raw_json(audit_resp).await;
    assert_eq!(audit_status, StatusCode::OK, "audit body: {audit_body}");
    assert!(audit_body["error"].is_null(), "audit body: {audit_body}");
    assert_eq!(
        audit_headers
            .get("x-request-id")
            .and_then(|v| v.to_str().ok()),
        audit_body["meta"]["request_id"].as_str()
    );
    let items = audit_body["data"]["items"]
        .as_array()
        .expect("audit data array");
    assert!(!items.is_empty());
    let reopened_entry = items
        .iter()
        .find(|entry| entry["action"] == "reopened")
        .expect("reopened audit log entry");
    assert_eq!(reopened_entry["actor_id"], ops_id.to_string());
    assert_eq!(reopened_entry["actor_display_name"], "Ops One");
    assert_eq!(reopened_entry["diffs"]["status"]["before"], "closed");
    assert_eq!(reopened_entry["diffs"]["status"]["after"], "in_progress");
    assert_eq!(reopened_entry["diffs"]["is_archived"]["before"], true);
    assert_eq!(reopened_entry["diffs"]["is_archived"]["after"], false);

    // Reopening an already-open ticket returns 400 Bad Request
    let reopen_again = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/tickets/{ticket_a}/reopen"),
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(reopen_again.status(), StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = "./migrations")]
async fn search_finds_archived_tickets_by_keyword_type_and_status_and_blocks_requesters(
    pool: sqlx::PgPool,
) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = common::create_local_user(
        &pool,
        "ops@example.com",
        "Ops One",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let ops2_id = common::create_local_user(
        &pool,
        "ops2@example.com",
        "Ops Two",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req@example.com",
        "Alice Requester",
        "ReqPassword123!",
        Role::Requester,
        true,
    )
    .await;

    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);
    let req_auth = common::bearer_for(&state, req_id, Role::Requester);

    let archived_incident = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "INC-10",
            ticket_type: "incident",
            title: "Primary database failover",
            description: "Observed elevated replication lag",
            status: "closed",
            priority: "urgent",
            requester_id: req_id,
            assignee_id: Some(ops_id),
            closed_days_ago: Some(120),
            is_archived: true,
        },
    )
    .await;
    let active_problem = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "PRB-20",
            ticket_type: "problem",
            title: "Memory leak in worker",
            description: "Affects database connection cleanup",
            status: "investigating",
            priority: "high",
            requester_id: req_id,
            assignee_id: Some(ops2_id),
            closed_days_ago: None,
            is_archived: false,
        },
    )
    .await;
    let outgoing_change = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "CHG-30",
            ticket_type: "change_request",
            title: "Tune PostgreSQL checkpoints",
            description: "Reduces IO spikes",
            status: "closed",
            priority: "medium",
            requester_id: ops_id,
            assignee_id: Some(ops_id),
            closed_days_ago: Some(130),
            is_archived: true,
        },
    )
    .await;

    // Comments (both public and internal) on archived_incident
    insert_comment(
        &pool,
        archived_incident,
        ops_id,
        "public",
        "Failover completed cleanly",
        true,
        1,
    )
    .await;
    insert_comment(
        &pool,
        archived_incident,
        ops2_id,
        "internal",
        "Internal note: check replica WAL retention",
        true,
        2,
    )
    .await;

    // Outgoing link: archived_incident -> outgoing_change
    insert_link(
        &pool,
        archived_incident,
        outgoing_change,
        "resolved_by",
        ops_id,
        true,
    )
    .await;
    // Incoming link: active_problem -> archived_incident
    insert_link(
        &pool,
        active_problem,
        archived_incident,
        "related_to",
        ops2_id,
        false,
    )
    .await;

    // Search matches both archived & active containing "database"
    let resp_inc = common::send_request(
        &app,
        Method::GET,
        "/api/v1/tickets/search?q=text:like:database",
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (status_inc, _, body_inc) = common::read_response_json(resp_inc).await;
    assert_eq!(status_inc, StatusCode::OK, "search body: {body_inc}");
    assert_eq!(body_inc["total"], 2);
    assert_eq!(body_inc["limit"], 20);
    assert_eq!(body_inc["offset"], 0);
    let ids_inc: Vec<&str> = body_inc["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    assert!(ids_inc.contains(&archived_incident.to_string().as_str()));
    assert!(ids_inc.contains(&active_problem.to_string().as_str()));

    // Search with is_archived:eq:false excludes archived match
    let resp_active = common::send_request(
        &app,
        Method::GET,
        "/api/v1/tickets/search?q=text:like:database&q=is_archived:eq:false",
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (status_active, _, body_active) = common::read_response_json(resp_active).await;
    assert_eq!(status_active, StatusCode::OK);
    assert_eq!(body_active["total"], 1);
    assert_eq!(body_active["items"][0]["id"], active_problem.to_string());

    // Filter by ticket_type, status, priority, assignee_id
    let resp_filtered = common::send_request(
        &app,
        Method::GET,
        &format!(
            "/api/v1/tickets/search?q=ticket_type:eq:incident&q=status:eq:closed&q=priority:eq:urgent&q=assignee_id:eq:{ops_id}"
        ),
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (status_filtered, _, body_filtered) = common::read_response_json(resp_filtered).await;
    assert_eq!(status_filtered, StatusCode::OK, "filtered: {body_filtered}");
    assert_eq!(body_filtered["total"], 1);
    assert_eq!(
        body_filtered["items"][0]["id"],
        archived_incident.to_string()
    );

    // Empty query parameters are ignored cleanly with defaults
    let resp_empty = common::send_request(
        &app,
        Method::GET,
        "/api/v1/tickets/search?q=&s=&limit=&offset=",
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (status_empty, _, body_empty) = common::read_response_json(resp_empty).await;
    assert_eq!(status_empty, StatusCode::OK, "empty params: {body_empty}");
    assert_eq!(body_empty["total"], 3);
    assert_eq!(body_empty["limit"], 20);
    assert_eq!(body_empty["offset"], 0);

    // Invalid query parameters return 400 Bad Request
    for bad_query in [
        "/api/v1/tickets/search?q=ticket_type:eq:bogus",
        "/api/v1/tickets/search?q=text:eq:x",
        "/api/v1/tickets/search?q=assignee_id:in:unassigned",
        "/api/v1/tickets/search?field=status",
        "/api/v1/tickets/search?limit=0",
        "/api/v1/tickets/search?limit=101",
        "/api/v1/tickets/search?limit=1001",
        "/api/v1/tickets/search?q=priority:eq:critical",
        "/api/v1/tickets/search?q=assignee_id:eq:not-a-uuid",
        "/api/v1/tickets/search?q=is_archived:eq:maybe",
        "/api/v1/tickets/search?include_archived=true",
        "/api/v1/tickets/search?limit=abc",
        "/api/v1/tickets/search?offset=xyz",
    ] {
        let r =
            common::send_request(&app, Method::GET, bad_query, None, Some(&ops_auth), None).await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "bad query {bad_query}");
    }

    // An offset past the end keeps the total
    let resp_clamped = common::send_request(
        &app,
        Method::GET,
        "/api/v1/tickets/search?limit=100&offset=10",
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (status_clamped, _, body_clamped) = common::read_response_json(resp_clamped).await;
    assert_eq!(status_clamped, StatusCode::OK);
    assert_eq!(body_clamped["limit"], 100);
    assert_eq!(body_clamped["offset"], 10);
    assert_eq!(body_clamped["total"], 3);
    assert_eq!(body_clamped["items"].as_array().unwrap().len(), 0);

    // Detail endpoint returns archived ticket + ordered comments (public & internal) + outgoing & incoming links
    let detail_resp = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/tickets/{archived_incident}"),
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (detail_status, _, detail_body) = common::read_response_json(detail_resp).await;
    assert_eq!(detail_status, StatusCode::OK, "detail body: {detail_body}");
    assert_eq!(detail_body["ticket"]["id"], archived_incident.to_string());
    assert_eq!(detail_body["ticket"]["ticket_key"], "INC-10");
    assert_eq!(detail_body["ticket"]["is_archived"], true);

    // Related records are separate lists.
    assert_eq!(detail_body.as_object().unwrap().len(), 1, "{detail_body}");
    let base = format!("/api/v1/tickets/{archived_incident}");

    let (_, body) = common::call(
        &app,
        Method::GET,
        &format!("{base}/comments"),
        None,
        &ops_auth,
    )
    .await;
    assert_eq!(body["total"], 2);
    let comments = body["items"].as_array().unwrap();
    assert_eq!(comments.len(), 2);
    assert_eq!(comments[0]["visibility"], "public");
    assert_eq!(comments[0]["author_display_name"], "Ops One");
    assert_eq!(comments[1]["visibility"], "internal");
    assert_eq!(comments[1]["author_display_name"], "Ops Two");

    // Paging, sorting and filtering.
    let (_, page) = common::call(
        &app,
        Method::GET,
        &format!("{base}/comments?s=-created_at&limit=1"),
        None,
        &ops_auth,
    )
    .await;
    assert_eq!(page["total"], 2);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["id"], comments[1]["id"]);
    let (_, public) = common::call(
        &app,
        Method::GET,
        &format!("{base}/comments?q=visibility:eq:public"),
        None,
        &ops_auth,
    )
    .await;
    assert_eq!(public["total"], 1);
    assert_eq!(public["items"][0]["id"], comments[0]["id"]);
    for bad in [
        "comments?q=body:like:x",
        "attachments?q=on_comment:eq:maybe",
        "links?q=link_type:eq:bogus",
        "watchers?s=nope",
    ] {
        let (status, body) =
            common::call(&app, Method::GET, &format!("{base}/{bad}"), None, &ops_auth).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
    }

    let (_, body) =
        common::call(&app, Method::GET, &format!("{base}/links"), None, &ops_auth).await;
    assert_eq!(body["total"], 2);
    let links = body["items"].as_array().unwrap();
    assert_eq!(links.len(), 2);
    let out_link = links
        .iter()
        .find(|l| l["direction"] == "outgoing")
        .expect("outgoing link");
    assert_eq!(out_link["peer_ticket_key"], "CHG-30");
    assert_eq!(out_link["peer_title"], "Tune PostgreSQL checkpoints");
    assert_eq!(out_link["link_type"], "resolved_by");

    let in_link = links
        .iter()
        .find(|l| l["direction"] == "incoming")
        .expect("incoming link");
    assert_eq!(in_link["peer_ticket_key"], "PRB-20");
    assert_eq!(in_link["peer_title"], "Memory leak in worker");
    assert_eq!(in_link["link_type"], "related_to");

    let (_, by_peer) = common::call(
        &app,
        Method::GET,
        &format!("{base}/links?q=peer_ticket_key:eq:PRB-20"),
        None,
        &ops_auth,
    )
    .await;
    assert_eq!(by_peer["total"], 1);
    assert_eq!(by_peer["items"][0]["id"], in_link["id"]);

    // 404 on non-existent ticket across detail, its lists, audit-logs, reopen
    let missing = Uuid::now_v7();
    for (method, path) in [
        (Method::GET, format!("/api/v1/tickets/{missing}")),
        (Method::GET, format!("/api/v1/tickets/{missing}/audit-logs")),
        (Method::GET, format!("/api/v1/tickets/{missing}/comments")),
        (
            Method::GET,
            format!("/api/v1/tickets/{missing}/attachments"),
        ),
        (Method::GET, format!("/api/v1/tickets/{missing}/links")),
        (Method::GET, format!("/api/v1/tickets/{missing}/watchers")),
        (Method::POST, format!("/api/v1/tickets/{missing}/reopen")),
    ] {
        let r = common::send_request(&app, method, &path, None, Some(&ops_auth), None).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "path {path}");
    }

    // 401 unauthenticated and 403 requester on the operator ticket endpoints
    for (method, path) in [
        (Method::GET, "/api/v1/tickets/search".to_string()),
        (Method::GET, format!("/api/v1/tickets/{archived_incident}")),
        (Method::GET, format!("{base}/comments")),
        (Method::GET, format!("{base}/attachments")),
        (Method::GET, format!("{base}/links")),
        (Method::GET, format!("{base}/watchers")),
        (
            Method::GET,
            format!("/api/v1/tickets/{archived_incident}/audit-logs"),
        ),
        (
            Method::POST,
            format!("/api/v1/tickets/{archived_incident}/reopen"),
        ),
    ] {
        let unauth = common::send_request(&app, method.clone(), &path, None, None, None).await;
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED, "unauth {path}");

        let forbidden =
            common::send_request(&app, method, &path, None, Some(&req_auth), None).await;
        assert_eq!(forbidden.status(), StatusCode::FORBIDDEN, "req {path}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn search_escapes_ilike_wildcards_and_matches_key_title_and_description(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = common::create_local_user(
        &pool,
        "ops@example.com",
        "Ops One",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);

    let literal_specials = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "INC-101",
            ticket_type: "incident",
            title: "100% CPU_spike in \\var\\log",
            description: "No matching words here",
            status: "new",
            priority: "high",
            requester_id: ops_id,
            assignee_id: None,
            closed_days_ago: None,
            is_archived: false,
        },
    )
    .await;
    let false_wildcard_match = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "INC-102",
            ticket_type: "incident",
            title: "1000 CPUXspike in XvarXlog",
            description: "Still nothing here",
            status: "new",
            priority: "medium",
            requester_id: ops_id,
            assignee_id: None,
            closed_days_ago: None,
            is_archived: false,
        },
    )
    .await;
    let desc_match = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "PRB-202",
            ticket_type: "problem",
            title: "Plain problem title",
            description: "Observed pool_exhausted at 95%",
            status: "closed",
            priority: "low",
            requester_id: ops_id,
            assignee_id: None,
            closed_days_ago: Some(100),
            is_archived: true,
        },
    )
    .await;

    // Searching "100%" must match literal_specials only, NOT false_wildcard_match ("1000")
    let r_pct = common::send_request(
        &app,
        Method::GET,
        "/api/v1/tickets/search?q=text:like:100%25",
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (_, _, b_pct) = common::read_response_json(r_pct).await;
    assert_eq!(b_pct["total"], 1, "b_pct: {b_pct}");
    assert_eq!(b_pct["items"][0]["id"], literal_specials.to_string());

    // Searching "CPU_spike" must NOT match "CPUXspike"
    let r_under = common::send_request(
        &app,
        Method::GET,
        "/api/v1/tickets/search?q=text:like:CPU_spike",
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (_, _, b_under) = common::read_response_json(r_under).await;
    assert_eq!(b_under["total"], 1, "b_under: {b_under}");
    assert_eq!(b_under["items"][0]["id"], literal_specials.to_string());

    // Searching "\var\log" must match literal backslashes only
    let r_slash = common::send_request(
        &app,
        Method::GET,
        "/api/v1/tickets/search?q=text:like:%5Cvar%5Clog",
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (_, _, b_slash) = common::read_response_json(r_slash).await;
    assert_eq!(b_slash["total"], 1, "b_slash: {b_slash}");
    assert_eq!(b_slash["items"][0]["id"], literal_specials.to_string());

    // Searching description case-insensitively
    let r_desc = common::send_request(
        &app,
        Method::GET,
        "/api/v1/tickets/search?q=text:like:POOL_EXHAUSTED",
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (_, _, b_desc) = common::read_response_json(r_desc).await;
    assert_eq!(b_desc["total"], 1, "b_desc: {b_desc}");
    assert_eq!(b_desc["items"][0]["id"], desc_match.to_string());

    // Searching by ticket_key case-insensitively and by substring
    let r_key = common::send_request(
        &app,
        Method::GET,
        "/api/v1/tickets/search?q=text:like:inc-102",
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (_, _, b_key) = common::read_response_json(r_key).await;
    assert_eq!(b_key["total"], 1, "b_key: {b_key}");
    assert_eq!(b_key["items"][0]["id"], false_wildcard_match.to_string());

    let r_key_sub = common::send_request(
        &app,
        Method::GET,
        "/api/v1/tickets/search?q=text:like:202",
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (_, _, b_key_sub) = common::read_response_json(r_key_sub).await;
    assert_eq!(b_key_sub["total"], 1, "b_key_sub: {b_key_sub}");
    assert_eq!(b_key_sub["items"][0]["id"], desc_match.to_string());

    // Verify ticket_key has a pg_trgm GIN index so BitmapOr across (ticket_key, title, description) is index-backed
    let trgm_indexdef: Option<String> = sqlx::query_scalar(
        "SELECT indexdef
         FROM pg_indexes
         WHERE schemaname = 'public'
           AND tablename = 'tickets'
           AND indexname = 'idx_tickets_ticket_key_trgm'",
    )
    .fetch_optional(&pool)
    .await
    .unwrap();
    let indexdef = trgm_indexdef.expect("idx_tickets_ticket_key_trgm must exist in pg_indexes");
    assert!(
        indexdef.contains("gin_trgm_ops"),
        "expected gin_trgm_ops index, got: {indexdef}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn archive_sweep_respects_advisory_lock_retention_and_reopen_targets_all_types(
    pool: sqlx::PgPool,
) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = common::create_local_user(
        &pool,
        "ops@example.com",
        "Ops One",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);

    // 89 days closed -> must NOT archive on retention_days=90
    let recent_closed = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "INC-201",
            ticket_type: "incident",
            title: "Recent closed",
            description: "",
            status: "closed",
            priority: "medium",
            requester_id: ops_id,
            assignee_id: None,
            closed_days_ago: Some(89),
            is_archived: false,
        },
    )
    .await;
    // 91 days closed -> eligible to archive on retention_days=90
    let old_problem = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "PRB-201",
            ticket_type: "problem",
            title: "Old problem",
            description: "",
            status: "closed",
            priority: "medium",
            requester_id: ops_id,
            assignee_id: None,
            closed_days_ago: Some(91),
            is_archived: false,
        },
    )
    .await;
    let old_change = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "CHG-201",
            ticket_type: "change_request",
            title: "Old rolled back change",
            description: "",
            status: "rolled_back",
            priority: "high",
            requester_id: ops_id,
            assignee_id: None,
            closed_days_ago: Some(91),
            is_archived: false,
        },
    )
    .await;
    // Incoming link: old_change -> old_problem
    let incoming_link =
        insert_link(&pool, old_change, old_problem, "caused_by", ops_id, false).await;

    // Hold the advisory xact lock on another transaction -> sweep must skip immediately
    let mut lock_tx = pool.begin().await.unwrap();
    let got_lock: bool =
        sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(7739836486043099506)")
            .fetch_one(&mut *lock_tx)
            .await
            .unwrap();
    assert!(got_lock);

    let skipped = run_archive_sweep(&pool, 90).await.unwrap();
    assert_eq!(
        skipped,
        ArchiveStats {
            acquired_lock: false,
            archived_tickets: 0,
            archived_comments: 0,
            archived_links: 0,
            archived_attachments: 0,
            archived_watchers: 0,
            archived_approvals: 0,
        }
    );

    lock_tx.rollback().await.unwrap();

    // Now lock is free -> archives old_problem, old_change, and incoming_link, leaving recent_closed active
    let swept = run_archive_sweep(&pool, 90).await.unwrap();
    assert_eq!(
        swept,
        ArchiveStats {
            acquired_lock: true,
            archived_tickets: 2,
            archived_comments: 0,
            archived_links: 1,
            archived_attachments: 0,
            archived_watchers: 0,
            archived_approvals: 0,
        }
    );

    let recent_archived: bool = sqlx::query_scalar("SELECT is_archived FROM tickets WHERE id = $1")
        .bind(recent_closed)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!recent_archived);

    // Reopen old_problem -> status becomes "investigating", incoming_link becomes is_archived=false
    let r_prb = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/tickets/{old_problem}/reopen"),
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (s_prb, _, b_prb) = common::read_response_json(r_prb).await;
    assert_eq!(s_prb, StatusCode::OK, "reopen problem: {b_prb}");
    assert_eq!(b_prb["status"], "investigating");
    assert_eq!(b_prb["is_archived"], false);

    let incoming_link_archived: bool =
        sqlx::query_scalar("SELECT is_archived FROM ticket_links WHERE id = $1")
            .bind(incoming_link)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!incoming_link_archived, "incoming link must be un-archived");

    // Reopen old_change -> status becomes "draft"
    let r_chg = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/tickets/{old_change}/reopen"),
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (s_chg, _, b_chg) = common::read_response_json(r_chg).await;
    assert_eq!(s_chg, StatusCode::OK, "reopen change_request: {b_chg}");
    assert_eq!(b_chg["status"], "draft");

    // Verify scheduler spawns and runs initial sweep, then shuts down cleanly on abort
    let rel = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "REL-201",
            ticket_type: "release",
            title: "Old release",
            description: "",
            status: "cancelled",
            priority: "low",
            requester_id: ops_id,
            assignee_id: None,
            closed_days_ago: Some(95),
            is_archived: false,
        },
    )
    .await;

    let handle = spawn_archive_scheduler(pool.clone(), 90);
    // Give background task a short moment to complete its initial tick
    for _ in 0..40 {
        let archived: bool = sqlx::query_scalar("SELECT is_archived FROM tickets WHERE id = $1")
            .bind(rel)
            .fetch_one(&pool)
            .await
            .unwrap();
        if archived {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let rel_archived: bool = sqlx::query_scalar("SELECT is_archived FROM tickets WHERE id = $1")
        .bind(rel)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(rel_archived, "scheduler should archive on initial run");

    handle.abort();
    let _ = handle.await;

    // Also verify Release reopens to "planned"
    let r_rel = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/tickets/{rel}/reopen"),
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (s_rel, _, b_rel) = common::read_response_json(r_rel).await;
    assert_eq!(s_rel, StatusCode::OK, "reopen release: {b_rel}");
    assert_eq!(b_rel["status"], "planned");

    // Audit logs ordered DESC by created_at (insert earlier audit log and verify order)
    sqlx::query(
        "INSERT INTO ticket_audit_logs (id, ticket_id, actor_id, action, diffs, created_at, tenant_id)
         VALUES ($1, $2, $3, 'created', '{}'::jsonb, NOW() - INTERVAL '10 days', '01950000-0000-7000-8000-000000000001')",
    )
    .bind(Uuid::now_v7())
    .bind(rel)
    .bind(ops_id)
    .execute(&pool)
    .await
    .unwrap();

    let audit_resp = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/tickets/{rel}/audit-logs"),
        None,
        Some(&ops_auth),
        None,
    )
    .await;
    let (audit_status, _, audit_body) = common::read_response_json(audit_resp).await;
    assert_eq!(audit_status, StatusCode::OK);
    let logs = audit_body["items"].as_array().unwrap();
    assert_eq!(logs.len(), 2);
    assert_eq!(logs[0]["action"], "reopened");
    assert_eq!(logs[1]["action"], "created");
}

#[sqlx::test(migrations = "./migrations")]
async fn search_supports_column_filters_sorting_unassigned_and_custom_detail_fields(
    pool: sqlx::PgPool,
) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin-sort@example.com",
        "Admin Sorter",
        "AdminPassword123!",
        Role::Admin,
        true,
    )
    .await;
    let ops_a = common::create_local_user(
        &pool,
        "alice-ops@example.com",
        "Alice Ops",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let ops_z = common::create_local_user(
        &pool,
        "zara-ops@example.com",
        "Zara Ops",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let req_bob = common::create_local_user(
        &pool,
        "bob-req@example.com",
        "Bob Requester",
        "ReqPassword123!",
        Role::Requester,
        true,
    )
    .await;

    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);
    let ops_auth = common::bearer_for(&state, ops_a, Role::Operator);

    // Create custom boolean, number, and multi_select detail fields on incident
    let (st_bool, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(serde_json::json!({
                "field_key": "customer_impact",
                "label": "Customer Impact",
                "scope": "incident",
                "field_kind": "boolean"
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st_bool, StatusCode::CREATED);

    let (st_num, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(serde_json::json!({
                "field_key": "affected_users",
                "label": "Affected Users",
                "scope": "incident",
                "field_kind": "number"
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st_num, StatusCode::CREATED);

    let (st_multi, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(serde_json::json!({
                "field_key": "regions",
                "label": "Regions",
                "scope": "incident",
                "field_kind": "multi_select",
                "options": [
                    { "option_key": "ap_east", "label": "AP East" },
                    { "option_key": "us_west", "label": "US West" }
                ]
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st_multi, StatusCode::CREATED);

    let t1 = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "INC-2",
            ticket_type: "incident",
            title: "Beta gateway timeout",
            description: "Timeout details",
            status: "new",
            priority: "low",
            requester_id: req_bob,
            assignee_id: Some(ops_z),
            closed_days_ago: None,
            is_archived: false,
        },
    )
    .await;
    let t2 = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "INC-10",
            ticket_type: "incident",
            title: "Alpha payment 502",
            description: "Payment details",
            status: "in_progress",
            priority: "urgent",
            requester_id: ops_a,
            assignee_id: None,
            closed_days_ago: None,
            is_archived: false,
        },
    )
    .await;

    sqlx::query("UPDATE tickets SET details = $2 WHERE id = $1")
        .bind(t1)
        .bind(serde_json::json!({
            "severity": "sev2",
            "affected_service": "gateway-edge",
            "customer_impact": false,
            "affected_users": 25,
            "regions": ["us_west"]
        }))
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query("UPDATE tickets SET details = $2 WHERE id = $1")
        .bind(t2)
        .bind(serde_json::json!({
            "severity": "sev1",
            "affected_service": "payments-core",
            "customer_impact": true,
            "affected_users": 500,
            "regions": ["ap_east", "us_west"]
        }))
        .execute(&pool)
        .await
        .unwrap();

    // 1. Natural ticket_key ascending sort: INC-2 comes before INC-10
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/tickets/search?s=ticket_key",
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let keys: Vec<&str> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["ticket_key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, vec!["INC-2", "INC-10"]);

    // 2. Priority schema order ascending: urgent before low
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/tickets/search?s=priority,-created_at&q=status:in:new,in_progress",
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["items"][0]["ticket_key"], "INC-10");
    assert_eq!(body["items"][1]["ticket_key"], "INC-2");

    // 3. Unassigned filter + requester filter
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/tickets/search?q=assignee_id:eq:unassigned",
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["ticket_key"], "INC-10");

    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/tickets/search?q=requester:like:Bob",
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["ticket_key"], "INC-2");

    // 4. Custom detail filters (select + boolean + multi_select AND) and numeric detail sort
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/tickets/search?q=details.severity:eq:sev1&q=details.customer_impact:eq:true&q=details.regions:eq:ap_east&q=details.regions:eq:us_west&q=details.affected_service:like:PAY",
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["ticket_key"], "INC-10");

    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/tickets/search?s=-details.affected_users",
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["items"][0]["ticket_key"], "INC-10");
    assert_eq!(body["items"][1]["ticket_key"], "INC-2");

    // 5. Reject invalid sorts, detail filters and the former parameters with 400
    for bad_url in [
        "/api/v1/tickets/search?s=nonexistent",
        "/api/v1/tickets/search?s=details.regions",
        "/api/v1/tickets/search?sort_by=title",
        "/api/v1/tickets/search?q=details.unknown_key:eq:x",
        "/api/v1/tickets/search?q=details.severity:like:sev",
        "/api/v1/tickets/search?q=details.customer_impact:eq:maybe",
    ] {
        let resp =
            common::send_request(&app, Method::GET, bad_url, None, Some(&ops_auth), None).await;
        assert_eq!(
            resp.status(),
            StatusCode::BAD_REQUEST,
            "expected 400 for {bad_url}"
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn ticket_audit_logs_supports_pagination_sort_filter_and_envelope(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let ops_a = common::create_local_user(
        &pool,
        "audit-alice@example.com",
        "Alice Auditor",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let ops_b = common::create_local_user(
        &pool,
        "audit-bob@example.com",
        "Bob Operator",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let req_user = common::create_local_user(
        &pool,
        "audit-req@example.com",
        "Req User",
        "ReqPassword123!",
        Role::Requester,
        true,
    )
    .await;

    let ops_auth = common::bearer_for(&state, ops_a, Role::Operator);
    let req_auth = common::bearer_for(&state, req_user, Role::Requester);

    let ticket_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tickets (
             id, ticket_key, ticket_type, title, description, status, priority,
             requester_id, requester_email, details, version, is_archived, closed_at, tenant_id
         )
         VALUES (
             $1, 'INC-700', 'incident', 'Archived audit test', 'desc', 'closed', 'high',
             $2, 'audit-req@example.com', '{\"severity\":\"sev1\"}'::jsonb, 4, TRUE,
             NOW() - INTERVAL '120 days'
         , '01950000-0000-7000-8000-000000000001')",
    )
    .bind(ticket_id)
    .bind(req_user)
    .execute(&pool)
    .await
    .unwrap();

    // Seed 4 audit entries with distinct timestamps, actors, actions, and diffs
    let entries = [
        (
            ops_a,
            "created",
            json!({ "title": { "before": null, "after": "Archived audit test" }, "status": { "before": null, "after": "new" } }),
            "2026-10-01T10:00:00Z",
        ),
        (
            ops_b,
            "updated",
            json!({ "details.severity": { "before": "sev2", "after": "sev1" } }),
            "2026-10-02T10:00:00Z",
        ),
        (
            ops_a,
            "status_changed",
            json!({ "status": { "before": "new", "after": "closed" } }),
            "2026-10-03T10:00:00Z",
        ),
        (
            ops_b,
            "reopened",
            json!({ "status": { "before": "closed", "after": "in_progress" }, "is_archived": { "before": true, "after": false } }),
            "2026-10-04T10:00:00Z",
        ),
    ];
    for (actor, action, diffs, ts) in entries {
        sqlx::query(
            "INSERT INTO ticket_audit_logs (id, ticket_id, actor_id, action, diffs, created_at, tenant_id)
             VALUES ($1, $2, $3, $4, $5, $6::timestamptz, '01950000-0000-7000-8000-000000000001')",
        )
        .bind(Uuid::now_v7())
        .bind(ticket_id)
        .bind(actor)
        .bind(action)
        .bind(diffs)
        .bind(ts)
        .execute(&pool)
        .await
        .unwrap();
    }

    // 1. Paginate default newest-first (limit=2, offset=0 -> page 1; offset=2 -> page 2)
    let (st, headers, page1) = common::read_raw_json(
        common::send_request(
            &app,
            Method::GET,
            &format!("/api/v1/tickets/{ticket_id}/audit-logs?limit=2&offset=0"),
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "page1: {page1}");
    assert!(page1["error"].is_null());
    assert!(page1["meta"]["received_at"].is_string());
    assert!(page1["meta"]["responded_at"].is_string());
    assert_eq!(
        headers.get("x-request-id").and_then(|v| v.to_str().ok()),
        page1["meta"]["request_id"].as_str()
    );
    let p1 = page1["data"]["items"].as_array().expect("page1 data");
    assert_eq!(p1.len(), 2);
    assert_eq!(p1[0]["action"], "reopened");
    assert_eq!(p1[1]["action"], "status_changed");
    assert_eq!(page1["data"]["total"], 4);

    let (st, _, page2) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            &format!("/api/v1/tickets/{ticket_id}/audit-logs?limit=2&offset=2"),
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "page2: {page2}");
    let p2 = page2["items"].as_array().expect("page2 data");
    assert_eq!(p2.len(), 2);
    assert_eq!(p2[0]["action"], "updated");
    assert_eq!(p2[1]["action"], "created");

    // `total` is the same on a full page, a short one and one past the end.
    for query in ["limit=2&offset=0", "limit=3&offset=2", "limit=2&offset=50"] {
        let (st, _, page) = common::read_response_json(
            common::send_request(
                &app,
                Method::GET,
                &format!("/api/v1/tickets/{ticket_id}/audit-logs?{query}"),
                None,
                Some(&ops_auth),
                None,
            )
            .await,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{query}: {page}");
        assert_eq!(page["total"], 4, "{query}");
    }

    // 2. Sort ascending by created_at (including same-timestamp UUIDv7 tie-breaker ASC)
    let same_ts = "2026-10-05T10:00:00Z";
    let tie_first = Uuid::parse_str("01950000-0000-7000-8000-000000000001").unwrap();
    let tie_second = Uuid::parse_str("01950000-0000-7000-8000-000000000002").unwrap();
    for (id, action) in [(tie_first, "comment_added"), (tie_second, "comment_edited")] {
        sqlx::query(
            "INSERT INTO ticket_audit_logs (id, ticket_id, actor_id, action, diffs, created_at, tenant_id)
             VALUES ($1, $2, $3, $4, '{}'::jsonb, $5::timestamptz, '01950000-0000-7000-8000-000000000001')",
        )
        .bind(id)
        .bind(ticket_id)
        .bind(ops_a)
        .bind(action)
        .bind(same_ts)
        .execute(&pool)
        .await
        .unwrap();
    }

    let (st, _, asc_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            &format!("/api/v1/tickets/{ticket_id}/audit-logs?s=created_at"),
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "asc: {asc_body}");
    let asc_items = asc_body["items"].as_array().unwrap();
    assert_eq!(asc_items[0]["action"], "created");
    assert_eq!(asc_items[3]["action"], "reopened");
    assert_eq!(asc_items[4]["id"], tie_first.to_string());
    assert_eq!(asc_items[5]["id"], tie_second.to_string());

    // 3. Filter with repeatable q (action:in, actor_display_name:like, created_at:gte with encoded colons)
    let (st, _, filtered) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            &format!(
                "/api/v1/tickets/{ticket_id}/audit-logs?q=action:in:created,status_changed&q=actor_display_name:like:alice&q=created_at:gte:2026-10-02T00%3A00%3A00Z"
            ),
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "filtered: {filtered}");
    let f_items = filtered["items"].as_array().unwrap();
    assert_eq!(f_items.len(), 1);
    assert_eq!(filtered["total"], 1);
    assert_eq!(f_items[0]["action"], "status_changed");

    // 4. Filter with repeatable field (JSONB diffs key presence, conjunctive)
    let (st, _, field_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            &format!("/api/v1/tickets/{ticket_id}/audit-logs?field=status&field=is_archived"),
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "field filter: {field_body}");
    let field_items = field_body["items"].as_array().unwrap();
    assert_eq!(field_items.len(), 1);
    assert_eq!(field_body["total"], 1);
    assert_eq!(field_items[0]["action"], "reopened");

    let (st, _, nested_field_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            &format!("/api/v1/tickets/{ticket_id}/audit-logs?field=details.severity"),
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let nested_items = nested_field_body["items"].as_array().unwrap();
    assert_eq!(nested_items.len(), 1);
    assert_eq!(nested_items[0]["action"], "updated");

    // 5. Validation errors return 400 in { meta, data: null, error } envelope
    for bad_query in [
        "limit=0",
        "limit=101",
        "limit=1001",
        "offset=-1",
        "q=ticket_id:eq:00000000-0000-0000-0000-000000000000",
        "q=unknown_field:eq:foo",
        "q=action:contains:foo",
        "q=created_at:gte:not-a-timestamp",
        "s=unknown_col",
    ] {
        let (st, _, err_body) = common::read_response_json(
            common::send_request(
                &app,
                Method::GET,
                &format!("/api/v1/tickets/{ticket_id}/audit-logs?{bad_query}"),
                None,
                Some(&ops_auth),
                None,
            )
            .await,
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "expected 400 for '{bad_query}', got {err_body}"
        );
        assert_eq!(err_body["code"], "validation_error");
    }

    // 6. Missing ticket returns 404 envelope
    let missing_id = Uuid::now_v7();
    let (st, _, nf_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            &format!("/api/v1/tickets/{missing_id}/audit-logs"),
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "missing: {nf_body}");
    assert_eq!(nf_body["code"], "not_found");

    // 7. Requester is forbidden (403)
    let req_resp = common::send_request(
        &app,
        Method::GET,
        &format!("/api/v1/tickets/{ticket_id}/audit-logs"),
        None,
        Some(&req_auth),
        None,
    )
    .await;
    assert_eq!(req_resp.status(), StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn resolve_user_and_ticket_names_batch_endpoints(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let active_ops = common::create_local_user(
        &pool,
        "resolve-active@example.com",
        "Active Operator",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let inactive_user = common::create_local_user(
        &pool,
        "resolve-inactive@example.com",
        "Former Colleague",
        "OpsPassword123!",
        Role::Operator,
        false,
    )
    .await;
    let req_user = common::create_local_user(
        &pool,
        "resolve-req@example.com",
        "Portal Requester",
        "ReqPassword123!",
        Role::Requester,
        true,
    )
    .await;

    let ops_auth = common::bearer_for(&state, active_ops, Role::Operator);
    let req_auth = common::bearer_for(&state, req_user, Role::Requester);

    let active_ticket = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "INC-801",
            ticket_type: "incident",
            title: "Active incident",
            description: "desc",
            status: "in_progress",
            priority: "high",
            requester_id: req_user,
            assignee_id: Some(active_ops),
            closed_days_ago: None,
            is_archived: false,
        },
    )
    .await;
    let archived_ticket = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "PRB-802",
            ticket_type: "problem",
            title: "Archived root cause",
            description: "desc",
            status: "closed",
            priority: "medium",
            requester_id: req_user,
            assignee_id: Some(inactive_user),
            closed_days_ago: Some(120),
            is_archived: true,
        },
    )
    .await;
    let unknown_id = Uuid::now_v7();

    // 1. POST /api/v1/users/resolve-names resolves active & inactive users, deduplicates, omits unknown
    let (st, headers, body) = common::read_raw_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/users/resolve-names",
            Some(json!({ "ids": [active_ops, inactive_user, active_ops, unknown_id] })),
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "resolve users: {body}");
    assert!(body["error"].is_null());
    assert_eq!(
        headers.get("x-request-id").and_then(|v| v.to_str().ok()),
        body["meta"]["request_id"].as_str()
    );
    let resolved_users = body["data"].as_array().expect("resolved users array");
    assert_eq!(resolved_users.len(), 2);
    assert!(resolved_users
        .iter()
        .any(|u| u["id"] == active_ops.to_string() && u["display_name"] == "Active Operator"));
    assert!(resolved_users
        .iter()
        .any(|u| u["id"] == inactive_user.to_string() && u["display_name"] == "Former Colleague"));

    // Empty ids -> 200 with empty data array
    let (st, _, empty_users) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/users/resolve-names",
            Some(json!({ "ids": [] })),
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(empty_users.as_array().unwrap().len(), 0);

    // > 1000 ids -> 400 envelope
    let too_many: Vec<Uuid> = (0..1001).map(|_| Uuid::now_v7()).collect();
    let (st, _, err_users) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/users/resolve-names",
            Some(json!({ "ids": too_many })),
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "too many users: {err_users}");
    assert_eq!(err_users["code"], "validation_error");

    // Requester -> 403
    let req_users = common::send_request(
        &app,
        Method::POST,
        "/api/v1/users/resolve-names",
        Some(json!({ "ids": [active_ops] })),
        Some(&req_auth),
        None,
    )
    .await;
    assert_eq!(req_users.status(), StatusCode::FORBIDDEN);

    // 2. POST /api/v1/tickets/resolve-names resolves active & archived tickets, deduplicates, omits unknown
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/tickets/resolve-names",
            Some(json!({ "ids": [active_ticket, archived_ticket, archived_ticket, unknown_id] })),
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "resolve tickets: {body}");
    let resolved_tickets = body.as_array().expect("resolved tickets array");
    assert_eq!(resolved_tickets.len(), 2);
    assert!(resolved_tickets.iter().any(|t| {
        t["id"] == active_ticket.to_string()
            && t["ticket_key"] == "INC-801"
            && t["title"] == "Active incident"
    }));
    assert!(resolved_tickets.iter().any(|t| {
        t["id"] == archived_ticket.to_string()
            && t["ticket_key"] == "PRB-802"
            && t["title"] == "Archived root cause"
    }));

    // > 1000 ids -> 400 envelope
    let (st, _, err_tickets) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/tickets/resolve-names",
            Some(json!({ "ids": too_many })),
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "too many tickets: {err_tickets}"
    );
    assert_eq!(err_tickets["code"], "validation_error");

    // Requester -> 403
    let req_tickets = common::send_request(
        &app,
        Method::POST,
        "/api/v1/tickets/resolve-names",
        Some(json!({ "ids": [active_ticket] })),
        Some(&req_auth),
        None,
    )
    .await;
    assert_eq!(req_tickets.status(), StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn ticket_detail_and_audit_logs_include_author_and_actor_avatar_styles(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let ops_id = common::create_local_user(
        &pool,
        "critter-auditor@example.com",
        "Critter Auditor",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    sqlx::query("UPDATE users SET avatar_style = 'critter' WHERE id = $1")
        .bind(ops_id)
        .execute(&pool)
        .await
        .unwrap();

    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);
    let ticket_id = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "INC-901",
            ticket_type: "incident",
            title: "Avatar detail check",
            description: "desc",
            status: "new",
            priority: "medium",
            requester_id: ops_id,
            assignee_id: Some(ops_id),
            closed_days_ago: None,
            is_archived: false,
        },
    )
    .await;
    insert_comment(&pool, ticket_id, ops_id, "public", "Hello avatar", false, 1).await;
    sqlx::query(
        "INSERT INTO ticket_audit_logs (id, ticket_id, actor_id, action, diffs, tenant_id)
         VALUES ($1, $2, $3, 'created', '{}'::jsonb, '01950000-0000-7000-8000-000000000001')",
    )
    .bind(Uuid::now_v7())
    .bind(ticket_id)
    .bind(ops_id)
    .execute(&pool)
    .await
    .unwrap();

    let (det_st, _, det_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            &format!("/api/v1/tickets/{ticket_id}/comments"),
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(det_st, StatusCode::OK, "comments: {det_body}");
    assert_eq!(det_body["items"][0]["author_avatar_style"], "critter");

    let (aud_st, _, aud_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            &format!("/api/v1/tickets/{ticket_id}/audit-logs"),
            None,
            Some(&ops_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(aud_st, StatusCode::OK, "audit: {aud_body}");
    assert_eq!(aud_body["items"][0]["actor_avatar_style"], "critter");
}

#[sqlx::test(migrations = "./migrations")]
async fn archive_sweep_overrides_pool_statement_timeout_locally(pool: sqlx::PgPool) {
    let ops_id = common::create_local_user(
        &pool,
        "ops-timeout@example.com",
        "Ops Timeout",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;

    let ticket_id = insert_ticket(
        &pool,
        SeedTicket {
            ticket_key: "INC-952",
            ticket_type: "incident",
            title: "Slow archive sweep ticket",
            description: "Simulates a sweep statement exceeding DB_STATEMENT_TIMEOUT_MS",
            status: "closed",
            priority: "medium",
            requester_id: ops_id,
            assignee_id: Some(ops_id),
            closed_days_ago: Some(95),
            is_archived: false,
        },
    )
    .await;
    let comment_id = insert_comment(
        &pool,
        ticket_id,
        ops_id,
        "internal",
        "Archived alongside ticket",
        false,
        0,
    )
    .await;

    // Make archiving a ticket exceed the 100ms pool statement_timeout deterministically.
    sqlx::query(
        "CREATE FUNCTION slow_archive_update_for_test() RETURNS TRIGGER AS $$
         BEGIN
             IF NEW.is_archived = TRUE AND OLD.is_archived = FALSE THEN
                 PERFORM pg_sleep(0.25);
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TRIGGER trg_slow_archive_update_for_test
         BEFORE UPDATE ON tickets
         FOR EACH ROW
         EXECUTE FUNCTION slow_archive_update_for_test()",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Build a single-connection pool with a tight statement_timeout (100ms), mirroring
    // DB_STATEMENT_TIMEOUT_MS on the shared API pool.
    let timeout_opts = (*pool.connect_options())
        .clone()
        .options([("statement_timeout", "100")]);
    let timeout_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(timeout_opts)
        .await
        .unwrap();

    let before_timeout: String = sqlx::query_scalar("SHOW statement_timeout")
        .fetch_one(&timeout_pool)
        .await
        .unwrap();
    assert_eq!(before_timeout, "100ms");

    // Skipping when the advisory lock is held must also leave the session timeout intact.
    let mut lock_tx = pool.begin().await.unwrap();
    let got_lock: bool =
        sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(7739836486043099506)")
            .fetch_one(&mut *lock_tx)
            .await
            .unwrap();
    assert!(got_lock);

    let skipped = run_archive_sweep(&timeout_pool, 90)
        .await
        .expect("skipped sweep must succeed");
    assert!(!skipped.acquired_lock);
    lock_tx.rollback().await.unwrap();

    let after_skip_timeout: String = sqlx::query_scalar("SHOW statement_timeout")
        .fetch_one(&timeout_pool)
        .await
        .unwrap();
    assert_eq!(after_skip_timeout, "100ms");

    // The actual sweep takes >250ms on the UPDATE tickets statement and must still complete.
    let stats = run_archive_sweep(&timeout_pool, 90)
        .await
        .expect("archive sweep must not be canceled by pool statement_timeout");
    assert_eq!(
        stats,
        ArchiveStats {
            acquired_lock: true,
            archived_tickets: 1,
            archived_comments: 1,
            archived_links: 0,
            archived_attachments: 0,
            archived_watchers: 0,
            archived_approvals: 0,
        }
    );

    let ticket_archived: bool = sqlx::query_scalar("SELECT is_archived FROM tickets WHERE id = $1")
        .bind(ticket_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    let comment_archived: bool =
        sqlx::query_scalar("SELECT is_archived FROM ticket_comments WHERE id = $1")
            .bind(comment_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(ticket_archived);
    assert!(comment_archived);

    // The same pooled connection must still enforce the 100ms statement_timeout afterward.
    let after_sweep_timeout: String = sqlx::query_scalar("SHOW statement_timeout")
        .fetch_one(&timeout_pool)
        .await
        .unwrap();
    assert_eq!(after_sweep_timeout, "100ms");

    let sleep_err = sqlx::query("SELECT pg_sleep(0.3)")
        .execute(&timeout_pool)
        .await
        .expect_err("subsequent slow query on the same connection must still time out");
    let sqlstate = sleep_err
        .as_database_error()
        .and_then(|e| e.code())
        .map(|c| c.into_owned());
    assert_eq!(
        sqlstate.as_deref(),
        Some("57014"),
        "expected PostgreSQL query_canceled (57014), got: {sleep_err:?}"
    );

    timeout_pool.close().await;
}
