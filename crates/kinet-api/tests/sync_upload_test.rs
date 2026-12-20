mod common;

use axum::http::{Method, StatusCode};
use chrono::{DateTime, Utc};
use kinet_api::auth::Role;
use serde_json::{json, Value};
use uuid::Uuid;

#[sqlx::test(migrations = "./migrations")]
async fn put_ticket_assigns_sequence_key_is_idempotent_and_writes_audit_log(pool: sqlx::PgPool) {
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
    let req_user_id = common::create_local_user(
        &pool,
        "alice@example.com",
        "Alice Requester",
        "ReqPassword123!",
        Role::Requester,
        true,
    )
    .await;
    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);

    let incident_id = Uuid::now_v7();
    let put_payload = json!({
        "transaction_id": 101,
        "ops": [
            {
                "op": "PUT",
                "table": "tickets",
                "id": incident_id,
                "data": {
                    "ticket_type": "incident",
                    "title": "API 502 errors on checkout",
                    "description": "Gateway returning 502 since 09:00 UTC",
                    "priority": "high",
                    "requester_id": null,
                    "requester_email": " Ops-User@Example.COM ",
                    "requester_name": "Shadow Ops",
                    "details": "{\"severity\":\"sev2\",\"affected_service\":\"checkout\"}"
                }
            }
        ]
    });

    let resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(put_payload.clone()),
        Some(&ops_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "PUT ticket body: {body}");
    assert_eq!(body["ok"], true);
    assert_eq!(body["ticket_keys"][incident_id.to_string()], "INC-1");

    #[derive(sqlx::FromRow)]
    struct TicketRow {
        ticket_key: String,
        ticket_type: String,
        title: String,
        status: String,
        priority: String,
        requester_id: Option<Uuid>,
        requester_email: Option<String>,
        requester_name: Option<String>,
        details: Value,
        version: i32,
        is_archived: bool,
        closed_at: Option<DateTime<Utc>>,
    }

    let row: TicketRow = sqlx::query_as(
        "SELECT ticket_key, ticket_type, title, status, priority,
                requester_id, requester_email, requester_name,
                details, version, is_archived, closed_at
         FROM tickets WHERE id = $1",
    )
    .bind(incident_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(row.ticket_key, "INC-1");
    assert_eq!(row.ticket_type, "incident");
    assert_eq!(row.title, "API 502 errors on checkout");
    assert_eq!(row.status, "new");
    assert_eq!(row.priority, "high");
    assert_eq!(row.requester_id, None);
    assert_eq!(row.requester_email.as_deref(), Some("ops-user@example.com"));
    assert_eq!(row.requester_name.as_deref(), Some("Shadow Ops"));
    assert_eq!(row.details["severity"], "sev2");
    assert_eq!(row.details["affected_service"], "checkout");
    assert_eq!(row.version, 1);
    assert!(!row.is_archived);
    assert!(row.closed_at.is_none());

    #[derive(sqlx::FromRow)]
    struct AuditRow {
        actor_id: Uuid,
        action: String,
        diffs: Value,
        request_id: Option<String>,
    }

    let audits: Vec<AuditRow> = sqlx::query_as(
        "SELECT actor_id, action, diffs, request_id
         FROM ticket_audit_logs
         WHERE ticket_id = $1
         ORDER BY created_at ASC",
    )
    .bind(incident_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0].actor_id, ops_id);
    assert_eq!(audits[0].action, "created");
    assert_eq!(audits[0].diffs["ticket_key"]["after"], "INC-1");
    assert!(audits[0].request_id.is_some());

    // Replay exact same PUT -> idempotent 200 with INC-1, still 1 row & 1 audit log, sequence not burned
    let replay_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(put_payload),
        Some(&ops_auth),
        None,
    )
    .await;
    let (replay_status, _, replay_body) = common::read_response_json(replay_resp).await;
    assert_eq!(replay_status, StatusCode::OK, "replay body: {replay_body}");
    assert_eq!(replay_body["ticket_keys"][incident_id.to_string()], "INC-1");

    let ticket_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tickets WHERE id = $1")
        .bind(incident_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(ticket_count, 1);

    let audit_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM ticket_audit_logs WHERE ticket_id = $1")
            .bind(incident_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(audit_count, 1);

    // Second incident gets INC-2, and a change_request matching existing user email links requester_id
    let incident_2_id = Uuid::now_v7();
    let chg_id = Uuid::now_v7();
    let batch_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "transaction_id": 102,
            "ops": [
                {
                    "op": "PUT",
                    "table": "tickets",
                    "id": incident_2_id,
                    "data": {
                        "ticket_type": "incident",
                        "title": "Second incident",
                        "requester_email": "second@example.com"
                    }
                },
                {
                    "op": "PUT",
                    "table": "tickets",
                    "id": chg_id,
                    "data": {
                        "ticket_type": "change_request",
                        "title": "Upgrade gateway",
                        "requester_email": " ALICE@EXAMPLE.COM ",
                        "details": {
                            "change_type": "normal",
                            "risk_level": "medium"
                        }
                    }
                }
            ]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    let (batch_status, _, batch_body) = common::read_response_json(batch_resp).await;
    assert_eq!(batch_status, StatusCode::OK, "batch body: {batch_body}");
    assert_eq!(
        batch_body["ticket_keys"][incident_2_id.to_string()],
        "INC-2"
    );
    assert_eq!(batch_body["ticket_keys"][chg_id.to_string()], "CHG-1");

    let linked_req_id: Option<Uuid> =
        sqlx::query_scalar("SELECT requester_id FROM tickets WHERE id = $1")
            .bind(chg_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(linked_req_id, Some(req_user_id));

    let chg_status: String = sqlx::query_scalar("SELECT status FROM tickets WHERE id = $1")
        .bind(chg_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(chg_status, "draft");
}

#[sqlx::test(migrations = "./migrations")]
async fn patch_auto_merges_disjoint_fields_and_returns_409_on_same_field_collision(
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

    let ticket_id = Uuid::now_v7();
    let create_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "transaction_id": 200,
            "ops": [{
                "op": "PUT",
                "table": "tickets",
                "id": ticket_id,
                "data": {
                    "ticket_type": "incident",
                    "title": "Database latency spike",
                    "priority": "medium",
                    "requester_email": "ops@example.com",
                    "details": {
                        "severity": "sev2",
                        "affected_service": "orders-db"
                    }
                }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(create_resp.status(), StatusCode::OK);

    // Op A patches priority -> 200 (v1 -> v2)
    let op_a_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "transaction_id": 201,
            "ops": [{
                "op": "PATCH",
                "table": "tickets",
                "id": ticket_id,
                "expected_version": 1,
                "data": {
                    "priority": "high"
                },
                "previous": {
                    "priority": "medium"
                }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    let (op_a_status, _, op_a_body) = common::read_response_json(op_a_resp).await;
    assert_eq!(op_a_status, StatusCode::OK, "Op A: {op_a_body}");

    // Op B (stale version from previous["version"] = "1" SQLite string) patches details.severity="sev1"
    // while details arrives as a JSON-encoded TEXT string from PowerSync SQLite -> auto-merges cleanly (v2 -> v3)
    let op_b_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "transaction_id": 202,
            "ops": [{
                "op": "PATCH",
                "table": "tickets",
                "id": ticket_id,
                "data": {
                    "details": "{\"severity\":\"sev1\",\"affected_service\":\"orders-db\"}"
                },
                "previous": {
                    "version": "1",
                    "details": "{\"severity\":\"sev2\",\"affected_service\":\"orders-db\"}"
                }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    let (op_b_status, _, op_b_body) = common::read_response_json(op_b_resp).await;
    assert_eq!(op_b_status, StatusCode::OK, "Op B: {op_b_body}");

    #[derive(sqlx::FromRow)]
    struct MergedRow {
        priority: String,
        details: Value,
        version: i32,
    }
    let after_b: MergedRow =
        sqlx::query_as("SELECT priority, details, version FROM tickets WHERE id = $1")
            .bind(ticket_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(after_b.version, 3);
    assert_eq!(after_b.priority, "high");
    assert_eq!(after_b.details["severity"], "sev1");
    assert_eq!(after_b.details["affected_service"], "orders-db");

    // Op C (stale expected_version=1, previous details.severity="sev2") patches details.severity="sev3" -> 409 Conflict
    let op_c_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "transaction_id": 203,
            "ops": [{
                "op": "PATCH",
                "table": "tickets",
                "id": ticket_id,
                "expected_version": 1,
                "data": {
                    "details": {
                        "severity": "sev3"
                    }
                },
                "previous": {
                    "details": "{\"severity\":\"sev2\"}"
                }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    let (op_c_status, _, op_c_body) = common::read_response_json(op_c_resp).await;
    assert_eq!(op_c_status, StatusCode::CONFLICT, "Op C: {op_c_body}");
    assert_eq!(op_c_body["code"], "conflict");
    let conflicts = op_c_body["details"]["conflicts"]
        .as_array()
        .expect("conflicts array");
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0]["field"], "details.severity");
    assert_eq!(conflicts[0]["server_value"], "sev1");
    assert_eq!(conflicts[0]["client_value"], "sev3");

    // DB unchanged at v3 with severity = sev1
    let after_c: MergedRow =
        sqlx::query_as("SELECT priority, details, version FROM tickets WHERE id = $1")
            .bind(ticket_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(after_c.version, 3);
    assert_eq!(after_c.details["severity"], "sev1");
}

#[sqlx::test(migrations = "./migrations")]
async fn patch_updates_closed_at_on_transitions_and_rolls_back_failed_batch(pool: sqlx::PgPool) {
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

    let ticket_id = Uuid::now_v7();
    let create_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PUT",
                "table": "tickets",
                "id": ticket_id,
                "data": {
                    "ticket_type": "incident",
                    "title": "TLS cert expiry",
                    "requester_email": "ops@example.com"
                }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(create_resp.status(), StatusCode::OK);

    // Open -> Closed sets closed_at and records status_changed
    let close_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PATCH",
                "table": "tickets",
                "id": ticket_id,
                "expected_version": 1,
                "data": { "status": "closed" }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(close_resp.status(), StatusCode::OK);
    let closed_at_1: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT closed_at FROM tickets WHERE id = $1")
            .bind(ticket_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(closed_at_1.is_some());

    // Closed -> Open clears closed_at, sets is_archived=false, records reopened
    let reopen_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PATCH",
                "table": "tickets",
                "id": ticket_id,
                "expected_version": 2,
                "data": { "status": "in_progress" }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(reopen_resp.status(), StatusCode::OK);
    let closed_at_2: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT closed_at FROM tickets WHERE id = $1")
            .bind(ticket_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(closed_at_2.is_none());

    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM ticket_audit_logs WHERE ticket_id = $1 ORDER BY created_at ASC",
    )
    .bind(ticket_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(actions, vec!["created", "status_changed", "reopened"]);

    // Atomic batch rollback: valid PUT followed by invalid PATCH (404) rolls back the PUT too
    let rolled_back_id = Uuid::now_v7();
    let missing_id = Uuid::now_v7();
    let bad_batch = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [
                {
                    "op": "PUT",
                    "table": "tickets",
                    "id": rolled_back_id,
                    "data": {
                        "ticket_type": "inquiry",
                        "title": "Should rollback",
                        "requester_email": "someone@example.com"
                    }
                },
                {
                    "op": "PATCH",
                    "table": "tickets",
                    "id": missing_id,
                    "data": { "title": "Does not exist" }
                }
            ]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(bad_batch.status(), StatusCode::NOT_FOUND);

    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tickets WHERE id = $1)")
        .bind(rolled_back_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!exists, "failed batch must roll back earlier ops in tx");
}

#[sqlx::test(migrations = "./migrations")]
async fn enforces_immutability_and_delete_rules(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let ops1_id = common::create_local_user(
        &pool,
        "ops1@example.com",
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
        "Requester",
        "ReqPassword123!",
        Role::Requester,
        true,
    )
    .await;

    let ops1_auth = common::bearer_for(&state, ops1_id, Role::Operator);
    let ops2_auth = common::bearer_for(&state, ops2_id, Role::Operator);
    let req_auth = common::bearer_for(&state, req_id, Role::Requester);

    let ticket_a = Uuid::now_v7();
    let ticket_b = Uuid::now_v7();
    let comment_id = Uuid::now_v7();
    let link_id = Uuid::now_v7();

    // Unauthenticated -> 401
    let unauth_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({ "ops": [] })),
        None,
        None,
    )
    .await;
    assert_eq!(unauth_resp.status(), StatusCode::UNAUTHORIZED);

    // Non-operator requester -> 403
    let req_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({ "ops": [] })),
        Some(&req_auth),
        None,
    )
    .await;
    assert_eq!(req_resp.status(), StatusCode::FORBIDDEN);

    // Seed two tickets, a comment by ops1, and a link A -> B
    let seed_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "transaction_id": 300,
            "ops": [
                {
                    "op": "PUT",
                    "table": "tickets",
                    "id": ticket_a,
                    "data": {
                        "ticket_type": "incident",
                        "title": "Incident A",
                        "requester_email": "alice@example.com"
                    }
                },
                {
                    "op": "PUT",
                    "table": "tickets",
                    "id": ticket_b,
                    "data": {
                        "ticket_type": "problem",
                        "title": "Problem B",
                        "requester_email": "alice@example.com"
                    }
                },
                {
                    "op": "PUT",
                    "table": "ticket_comments",
                    "id": comment_id,
                    "data": {
                        "ticket_id": ticket_a,
                        "visibility": "internal",
                        "body": "Initial triage note"
                    }
                },
                {
                    "op": "PUT",
                    "table": "ticket_links",
                    "id": link_id,
                    "data": {
                        "source_ticket_id": ticket_a,
                        "target_ticket_id": ticket_b,
                        "link_type": "caused_by"
                    }
                }
            ]
        })),
        Some(&ops1_auth),
        None,
    )
    .await;
    let (seed_status, _, seed_body) = common::read_response_json(seed_resp).await;
    assert_eq!(seed_status, StatusCode::OK, "seed body: {seed_body}");
    assert_eq!(seed_body["ticket_keys"][ticket_a.to_string()], "INC-1");
    assert_eq!(seed_body["ticket_keys"][ticket_b.to_string()], "PRB-1");

    // DELETE tickets -> 405
    let del_ticket_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{ "op": "DELETE", "table": "tickets", "id": ticket_a }]
        })),
        Some(&ops1_auth),
        None,
    )
    .await;
    assert_eq!(del_ticket_resp.status(), StatusCode::METHOD_NOT_ALLOWED);

    // DELETE ticket_comments -> 405
    let del_comment_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{ "op": "DELETE", "table": "ticket_comments", "id": comment_id }]
        })),
        Some(&ops1_auth),
        None,
    )
    .await;
    assert_eq!(del_comment_resp.status(), StatusCode::METHOD_NOT_ALLOWED);

    // PATCH changing ticket_type -> 400
    let change_type_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PATCH",
                "table": "tickets",
                "id": ticket_a,
                "expected_version": 1,
                "data": { "ticket_type": "problem" }
            }]
        })),
        Some(&ops1_auth),
        None,
    )
    .await;
    assert_eq!(change_type_resp.status(), StatusCode::BAD_REQUEST);

    // PATCH changing comment visibility -> 400
    let change_vis_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PATCH",
                "table": "ticket_comments",
                "id": comment_id,
                "data": { "visibility": "public", "body": "Attempted flip" }
            }]
        })),
        Some(&ops1_auth),
        None,
    )
    .await;
    assert_eq!(change_vis_resp.status(), StatusCode::BAD_REQUEST);

    // PATCH editing another operator's comment -> 403
    let edit_other_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PATCH",
                "table": "ticket_comments",
                "id": comment_id,
                "data": { "body": "Hijacked comment" }
            }]
        })),
        Some(&ops2_auth),
        None,
    )
    .await;
    assert_eq!(edit_other_resp.status(), StatusCode::FORBIDDEN);

    // PATCH editing own comment -> 200 + comment_edited audit log
    let edit_own_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PATCH",
                "table": "ticket_comments",
                "id": comment_id,
                "data": { "body": "Updated triage note" }
            }]
        })),
        Some(&ops1_auth),
        None,
    )
    .await;
    assert_eq!(edit_own_resp.status(), StatusCode::OK);

    let edited_body: String = sqlx::query_scalar("SELECT body FROM ticket_comments WHERE id = $1")
        .bind(comment_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(edited_body, "Updated triage note");

    let comment_edit_diffs: Value = sqlx::query_scalar(
        "SELECT diffs FROM ticket_audit_logs
         WHERE ticket_id = $1 AND action = 'comment_edited'",
    )
    .bind(ticket_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(comment_edit_diffs["body"]["before"], "Initial triage note");
    assert_eq!(comment_edit_diffs["body"]["after"], "Updated triage note");

    // Self-link -> 400
    let self_link_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PUT",
                "table": "ticket_links",
                "id": Uuid::now_v7(),
                "data": {
                    "source_ticket_id": ticket_a,
                    "target_ticket_id": ticket_a,
                    "link_type": "related_to"
                }
            }]
        })),
        Some(&ops1_auth),
        None,
    )
    .await;
    assert_eq!(self_link_resp.status(), StatusCode::BAD_REQUEST);

    // DELETE ticket_links -> 200 + link_removed audit log, and replay DELETE -> 200 idempotent
    let del_link_payload = json!({
        "ops": [{ "op": "DELETE", "table": "ticket_links", "id": link_id }]
    });
    let del_link_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(del_link_payload.clone()),
        Some(&ops1_auth),
        None,
    )
    .await;
    assert_eq!(del_link_resp.status(), StatusCode::OK);

    let link_exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM ticket_links WHERE id = $1)")
            .bind(link_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!link_exists);

    let link_removed_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticket_audit_logs
         WHERE ticket_id = $1 AND action = 'link_removed'",
    )
    .bind(ticket_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(link_removed_count, 1);

    let del_link_replay = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(del_link_payload),
        Some(&ops1_auth),
        None,
    )
    .await;
    assert_eq!(del_link_replay.status(), StatusCode::OK);

    let link_removed_count_after: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticket_audit_logs
         WHERE ticket_id = $1 AND action = 'link_removed'",
    )
    .bind(ticket_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(link_removed_count_after, 1);

    // Unknown table & unknown op & missing requester -> 400
    for bad_payload in [
        json!({ "ops": [{ "op": "PUT", "table": "users", "id": Uuid::now_v7(), "data": {} }] }),
        json!({ "ops": [{ "op": "UPSERT", "table": "tickets", "id": Uuid::now_v7(), "data": {} }] }),
        json!({ "ops": [{ "op": "PUT", "table": "tickets", "id": Uuid::now_v7(), "data": { "ticket_type": "incident", "title": "No requester" } }] }),
    ] {
        let resp = common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(bad_payload),
            Some(&ops1_auth),
            None,
        )
        .await;
        assert_eq!(
            resp.status(),
            StatusCode::BAD_REQUEST,
            "expected 400 for invalid sync op"
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn handles_default_version_fallback_idempotent_comments_links_and_404_errors(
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

    let ticket_a = Uuid::now_v7();
    let ticket_b = Uuid::now_v7();
    let comment_id = Uuid::now_v7();
    let link_id = Uuid::now_v7();

    let seed = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [
                {
                    "op": "PUT",
                    "table": "tickets",
                    "id": ticket_a,
                    "data": {
                        "ticket_type": "inquiry",
                        "title": "Billing inquiry",
                        "priority": "low",
                        "requester_email": "cust@example.com",
                        "details": { "category": "billing", "channel": "portal" }
                    }
                },
                {
                    "op": "PUT",
                    "table": "tickets",
                    "id": ticket_b,
                    "data": {
                        "ticket_type": "request",
                        "title": "Access request",
                        "requester_email": "cust@example.com"
                    }
                },
                {
                    "op": "PUT",
                    "table": "ticket_comments",
                    "id": comment_id,
                    "data": {
                        "ticket_id": ticket_a,
                        "visibility": "public",
                        "body": "Looking into this"
                    }
                },
                {
                    "op": "PUT",
                    "table": "ticket_links",
                    "id": link_id,
                    "data": {
                        "source_ticket_id": ticket_a,
                        "target_ticket_id": ticket_b,
                        "link_type": "related_to"
                    }
                }
            ]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(seed.status(), StatusCode::OK);

    // Replay comment PUT + link PUT (same id) + duplicate link tuple (different id) -> idempotent 200
    let replay = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [
                {
                    "op": "PUT",
                    "table": "ticket_comments",
                    "id": comment_id,
                    "data": {
                        "ticket_id": ticket_a,
                        "visibility": "public",
                        "body": "Looking into this"
                    }
                },
                {
                    "op": "PUT",
                    "table": "ticket_links",
                    "id": link_id,
                    "data": {
                        "source_ticket_id": ticket_a,
                        "target_ticket_id": ticket_b,
                        "link_type": "related_to"
                    }
                },
                {
                    "op": "PUT",
                    "table": "ticket_links",
                    "id": Uuid::now_v7(),
                    "data": {
                        "source_ticket_id": ticket_a,
                        "target_ticket_id": ticket_b,
                        "link_type": "related_to"
                    }
                }
            ]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(replay.status(), StatusCode::OK);

    let comment_added_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticket_audit_logs WHERE ticket_id = $1 AND action = 'comment_added'",
    )
    .bind(ticket_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(comment_added_count, 1);

    let link_added_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticket_audit_logs WHERE ticket_id = $1 AND action = 'link_added'",
    )
    .bind(ticket_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(link_added_count, 1);

    // Omitting both expected_version and previous.version defaults to current.version - 1:
    // - without matching previous -> 409 Conflict (no blind overwrite)
    let no_prev = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PATCH",
                "table": "tickets",
                "id": ticket_a,
                "data": { "priority": "high" }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(no_prev.status(), StatusCode::CONFLICT);

    // - with matching previous -> 200 OK
    let with_prev = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PATCH",
                "table": "tickets",
                "id": ticket_a,
                "data": { "priority": "high" },
                "previous": { "priority": "low" }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(with_prev.status(), StatusCode::OK);

    // Clearing requester_email when requester_id is NULL -> 400
    let clear_email = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PATCH",
                "table": "tickets",
                "id": ticket_a,
                "expected_version": 2,
                "data": { "requester_email": null }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(clear_email.status(), StatusCode::BAD_REQUEST);

    // 404 cases: comment PUT on missing ticket, comment PATCH on missing comment, link PUT to missing ticket
    let missing_ticket = Uuid::now_v7();
    for not_found_payload in [
        json!({
            "ops": [{
                "op": "PUT",
                "table": "ticket_comments",
                "id": Uuid::now_v7(),
                "data": { "ticket_id": missing_ticket, "visibility": "public", "body": "Hi" }
            }]
        }),
        json!({
            "ops": [{
                "op": "PATCH",
                "table": "ticket_comments",
                "id": Uuid::now_v7(),
                "data": { "body": "Edited" }
            }]
        }),
        json!({
            "ops": [{
                "op": "PUT",
                "table": "ticket_links",
                "id": Uuid::now_v7(),
                "data": { "source_ticket_id": ticket_a, "target_ticket_id": missing_ticket, "link_type": "duplicates" }
            }]
        }),
    ] {
        let resp = common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(not_found_payload),
            Some(&ops_auth),
            None,
        )
        .await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }

    // PATCH details validation: bad enum, unknown key, and unknown key with null -> 400; clearing valid key -> 200
    let inc_id = Uuid::now_v7();
    let seed_inc = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PUT",
                "table": "tickets",
                "id": inc_id,
                "data": {
                    "ticket_type": "incident",
                    "title": "Latency alert",
                    "requester_email": "ops@example.com",
                    "details": { "severity": "sev2", "affected_service": "api" }
                }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(seed_inc.status(), StatusCode::OK);

    for bad_details in [
        json!({ "severity": "sev9" }),
        json!({ "unknown_key": "value" }),
        json!({ "unknown_key": null }),
    ] {
        let resp = common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(json!({
                "ops": [{
                    "op": "PATCH",
                    "table": "tickets",
                    "id": inc_id,
                    "expected_version": 1,
                    "data": { "details": bad_details }
                }]
            })),
            Some(&ops_auth),
            None,
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    let clear_valid_detail = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PATCH",
                "table": "tickets",
                "id": inc_id,
                "expected_version": 1,
                "data": { "details": { "affected_service": null } }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(clear_valid_detail.status(), StatusCode::OK);

    let updated_details: Value = sqlx::query_scalar("SELECT details FROM tickets WHERE id = $1")
        .bind(inc_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(updated_details, json!({ "severity": "sev2" }));
}

#[sqlx::test(migrations = "./migrations")]
async fn concurrent_duplicate_put_is_idempotent_across_tickets_comments_and_links(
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

    let ticket_id = Uuid::now_v7();
    let other_ticket_id = Uuid::now_v7();
    let seed_other = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PUT",
                "table": "tickets",
                "id": other_ticket_id,
                "data": {
                    "ticket_type": "problem",
                    "title": "Existing problem",
                    "requester_email": "ops@example.com"
                }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(seed_other.status(), StatusCode::OK);

    let ticket_payload = json!({
        "transaction_id": 901,
        "ops": [{
            "op": "PUT",
            "table": "tickets",
            "id": ticket_id,
            "data": {
                "ticket_type": "incident",
                "title": "Concurrent duplicate ticket",
                "requester_email": "ops@example.com"
            }
        }]
    });

    let (resp_a, resp_b) = tokio::join!(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(ticket_payload.clone()),
            Some(&ops_auth),
            None,
        ),
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(ticket_payload),
            Some(&ops_auth),
            None,
        ),
    );
    let (status_a, _, body_a) = common::read_response_json(resp_a).await;
    let (status_b, _, body_b) = common::read_response_json(resp_b).await;
    assert_eq!(status_a, StatusCode::OK, "response A: {body_a}");
    assert_eq!(status_b, StatusCode::OK, "response B: {body_b}");
    assert_eq!(
        body_a["ticket_keys"][ticket_id.to_string()],
        body_b["ticket_keys"][ticket_id.to_string()]
    );
    assert_eq!(body_a["ticket_keys"][ticket_id.to_string()], "INC-1");

    let ticket_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tickets WHERE id = $1")
        .bind(ticket_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(ticket_count, 1);

    let created_audit_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticket_audit_logs WHERE ticket_id = $1 AND action = 'created'",
    )
    .bind(ticket_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(created_audit_count, 1);

    // Concurrent duplicate PUT for comment & link
    let comment_id = Uuid::now_v7();
    let comment_payload = json!({
        "ops": [{
            "op": "PUT",
            "table": "ticket_comments",
            "id": comment_id,
            "data": {
                "ticket_id": ticket_id,
                "visibility": "public",
                "body": "Concurrent comment"
            }
        }]
    });
    let (c_resp_a, c_resp_b) = tokio::join!(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(comment_payload.clone()),
            Some(&ops_auth),
            None,
        ),
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(comment_payload),
            Some(&ops_auth),
            None,
        ),
    );
    assert_eq!(c_resp_a.status(), StatusCode::OK);
    assert_eq!(c_resp_b.status(), StatusCode::OK);

    let comment_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM ticket_comments WHERE id = $1")
            .bind(comment_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(comment_count, 1);
    let comment_audit_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticket_audit_logs WHERE ticket_id = $1 AND action = 'comment_added'",
    )
    .bind(ticket_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(comment_audit_count, 1);

    let link_id = Uuid::now_v7();
    let link_payload = json!({
        "ops": [{
            "op": "PUT",
            "table": "ticket_links",
            "id": link_id,
            "data": {
                "source_ticket_id": ticket_id,
                "target_ticket_id": other_ticket_id,
                "link_type": "caused_by"
            }
        }]
    });
    let (l_resp_a, l_resp_b) = tokio::join!(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(link_payload.clone()),
            Some(&ops_auth),
            None,
        ),
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(link_payload),
            Some(&ops_auth),
            None,
        ),
    );
    assert_eq!(l_resp_a.status(), StatusCode::OK);
    assert_eq!(l_resp_b.status(), StatusCode::OK);

    let link_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticket_links WHERE source_ticket_id = $1 AND target_ticket_id = $2",
    )
    .bind(ticket_id)
    .bind(other_ticket_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(link_count, 1);
    let link_audit_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticket_audit_logs WHERE ticket_id = $1 AND action = 'link_added'",
    )
    .bind(ticket_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(link_audit_count, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn patch_reopen_archived_ticket_unarchives_comments_and_links_in_same_tx(pool: sqlx::PgPool) {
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

    let ticket_a = Uuid::now_v7();
    let ticket_b = Uuid::now_v7();
    let ticket_c = Uuid::now_v7();
    let comment_a_pub = Uuid::now_v7();
    let comment_a_int = Uuid::now_v7();
    let comment_b = Uuid::now_v7();
    let link_ab = Uuid::now_v7();
    let link_ca = Uuid::now_v7();
    let link_bc = Uuid::now_v7();

    let seed = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [
                {
                    "op": "PUT",
                    "table": "tickets",
                    "id": ticket_a,
                    "data": {
                        "ticket_type": "incident",
                        "title": "Archived incident A",
                        "requester_email": "ops@example.com"
                    }
                },
                {
                    "op": "PUT",
                    "table": "tickets",
                    "id": ticket_b,
                    "data": {
                        "ticket_type": "problem",
                        "title": "Archived problem B",
                        "requester_email": "ops@example.com"
                    }
                },
                {
                    "op": "PUT",
                    "table": "tickets",
                    "id": ticket_c,
                    "data": {
                        "ticket_type": "change_request",
                        "title": "Archived change C",
                        "requester_email": "ops@example.com"
                    }
                },
                {
                    "op": "PUT",
                    "table": "ticket_comments",
                    "id": comment_a_pub,
                    "data": {
                        "ticket_id": ticket_a,
                        "visibility": "public",
                        "body": "Public update on A"
                    }
                },
                {
                    "op": "PUT",
                    "table": "ticket_comments",
                    "id": comment_a_int,
                    "data": {
                        "ticket_id": ticket_a,
                        "visibility": "internal",
                        "body": "Internal note on A"
                    }
                },
                {
                    "op": "PUT",
                    "table": "ticket_comments",
                    "id": comment_b,
                    "data": {
                        "ticket_id": ticket_b,
                        "visibility": "internal",
                        "body": "Unrelated comment on B"
                    }
                },
                {
                    "op": "PUT",
                    "table": "ticket_links",
                    "id": link_ab,
                    "data": {
                        "source_ticket_id": ticket_a,
                        "target_ticket_id": ticket_b,
                        "link_type": "caused_by"
                    }
                },
                {
                    "op": "PUT",
                    "table": "ticket_links",
                    "id": link_ca,
                    "data": {
                        "source_ticket_id": ticket_c,
                        "target_ticket_id": ticket_a,
                        "link_type": "related_to"
                    }
                },
                {
                    "op": "PUT",
                    "table": "ticket_links",
                    "id": link_bc,
                    "data": {
                        "source_ticket_id": ticket_b,
                        "target_ticket_id": ticket_c,
                        "link_type": "related_to"
                    }
                }
            ]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(seed.status(), StatusCode::OK);

    // Close all 3 tickets 100 days ago and run the archive sweep so tickets, comments, and links are archived
    sqlx::query(
        "UPDATE tickets
         SET status = 'closed',
             closed_at = NOW() - INTERVAL '100 days',
             updated_at = NOW() - INTERVAL '100 days'
         WHERE id = ANY($1)",
    )
    .bind(&[ticket_a, ticket_b, ticket_c][..])
    .execute(&pool)
    .await
    .unwrap();

    let stats = kinet_api::tickets::run_archive_sweep(&pool, 90)
        .await
        .expect("archive sweep");
    assert_eq!(stats.archived_tickets, 3);
    assert_eq!(stats.archived_comments, 3);
    assert_eq!(stats.archived_links, 3);

    // A failed batch that includes a reopen PATCH rolls back ticket, comment, and link un-archival atomically
    let rolled_back_reopen = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [
                {
                    "op": "PATCH",
                    "table": "tickets",
                    "id": ticket_a,
                    "expected_version": 1,
                    "data": { "status": "in_progress" }
                },
                {
                    "op": "PATCH",
                    "table": "tickets",
                    "id": Uuid::now_v7(),
                    "data": { "title": "Missing" }
                }
            ]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(rolled_back_reopen.status(), StatusCode::NOT_FOUND);

    let a_archived_before: bool =
        sqlx::query_scalar("SELECT is_archived FROM tickets WHERE id = $1")
            .bind(ticket_a)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(a_archived_before);

    // Reopen archived ticket A via PATCH /api/v1/sync/upload -> un-archives A, A's comments, and A's connected links
    let reopen_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({
            "ops": [{
                "op": "PATCH",
                "table": "tickets",
                "id": ticket_a,
                "expected_version": 1,
                "data": { "status": "in_progress" }
            }]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    let (reopen_status, _, reopen_body) = common::read_response_json(reopen_resp).await;
    assert_eq!(
        reopen_status,
        StatusCode::OK,
        "reopen PATCH body: {reopen_body}"
    );

    #[derive(sqlx::FromRow)]
    struct TicketState {
        status: String,
        is_archived: bool,
        closed_at: Option<DateTime<Utc>>,
        version: i32,
    }
    let a_after: TicketState =
        sqlx::query_as("SELECT status, is_archived, closed_at, version FROM tickets WHERE id = $1")
            .bind(ticket_a)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(a_after.status, "in_progress");
    assert!(!a_after.is_archived);
    assert!(a_after.closed_at.is_none());
    assert_eq!(a_after.version, 2);

    for (comment_id, expected_archived, label) in [
        (comment_a_pub, false, "ticket_a public comment"),
        (comment_a_int, false, "ticket_a internal comment"),
        (comment_b, true, "unrelated ticket_b comment"),
    ] {
        let actual: bool =
            sqlx::query_scalar("SELECT is_archived FROM ticket_comments WHERE id = $1")
                .bind(comment_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(actual, expected_archived, "{label}");
    }

    for (link_id, expected_archived, label) in [
        (link_ab, false, "outgoing link A -> B"),
        (link_ca, false, "incoming link C -> A"),
        (link_bc, true, "unrelated link B -> C"),
    ] {
        let actual: bool = sqlx::query_scalar("SELECT is_archived FROM ticket_links WHERE id = $1")
            .bind(link_id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(actual, expected_archived, "{label}");
    }

    for (peer_id, label) in [(ticket_b, "peer ticket_b"), (ticket_c, "peer ticket_c")] {
        let peer_archived: bool =
            sqlx::query_scalar("SELECT is_archived FROM tickets WHERE id = $1")
                .bind(peer_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(peer_archived, "{label} must remain archived");
    }

    #[derive(sqlx::FromRow)]
    struct ReopenAudit {
        action: String,
        diffs: Value,
    }
    let audit: ReopenAudit = sqlx::query_as(
        "SELECT action, diffs
         FROM ticket_audit_logs
         WHERE ticket_id = $1
         ORDER BY created_at DESC
         LIMIT 1",
    )
    .bind(ticket_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit.action, "reopened");
    assert_eq!(audit.diffs["status"]["before"], "closed");
    assert_eq!(audit.diffs["status"]["after"], "in_progress");
    assert_eq!(audit.diffs["is_archived"]["before"], true);
    assert_eq!(audit.diffs["is_archived"]["after"], false);
}
