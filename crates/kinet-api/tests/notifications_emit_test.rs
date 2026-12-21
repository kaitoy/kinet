mod common;

use axum::http::{Method, StatusCode};
use kinet_api::auth::Role;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Debug, sqlx::FromRow)]
struct NotificationRow {
    user_id: Uuid,
    actor_id: Option<Uuid>,
    notification_type: String,
    title: String,
    body: Option<String>,
    payload: Value,
    read: bool,
}

async fn ops_upload(app: &axum::Router, ops_auth: &str, ops: Value) -> (StatusCode, Value) {
    let resp = common::send_request(
        app,
        Method::POST,
        "/api/v1/sync/upload",
        Some(json!({ "ops": ops })),
        Some(ops_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    (status, body)
}

async fn create_group(pool: &PgPool, name: &str, slug: &str, member_ids: &[Uuid]) -> Uuid {
    let group_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO user_groups (id, name, slug, description, is_active)
         VALUES ($1, $2, $3, '', TRUE)",
    )
    .bind(group_id)
    .bind(name)
    .bind(slug)
    .execute(pool)
    .await
    .expect("insert user group");

    for &uid in member_ids {
        sqlx::query(
            "INSERT INTO user_group_members (id, group_id, user_id)
             VALUES ($1, $2, $3)",
        )
        .bind(Uuid::now_v7())
        .bind(group_id)
        .bind(uid)
        .execute(pool)
        .await
        .expect("insert group member");
    }

    group_id
}

async fn add_watcher(pool: &PgPool, ticket_id: Uuid, user_id: Uuid) {
    sqlx::query(
        "INSERT INTO ticket_watchers (id, ticket_id, user_id, email, role)
         VALUES ($1, $2, $3, NULL, 'watcher')",
    )
    .bind(Uuid::now_v7())
    .bind(ticket_id)
    .bind(user_id)
    .execute(pool)
    .await
    .expect("insert ticket watcher");
}

async fn add_participant_row(pool: &PgPool, ticket_id: Uuid, email: &str) {
    sqlx::query(
        "INSERT INTO ticket_watchers (id, ticket_id, user_id, email, role)
         VALUES ($1, $2, NULL, $3, 'participant')",
    )
    .bind(Uuid::now_v7())
    .bind(ticket_id)
    .bind(email.trim().to_lowercase())
    .execute(pool)
    .await
    .expect("insert ticket participant");
}

async fn fetch_ticket_notifications(pool: &PgPool, ticket_id: Uuid) -> Vec<NotificationRow> {
    sqlx::query_as(
        "SELECT user_id, actor_id, notification_type, title, body, payload, read
         FROM notifications
         WHERE ticket_id = $1
         ORDER BY created_at ASC, id ASC",
    )
    .bind(ticket_id)
    .fetch_all(pool)
    .await
    .expect("fetch notifications")
}

#[sqlx::test(migrations = "./migrations")]
async fn put_ticket_emits_assignment_notifications_with_precedence_and_idempotency(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let actor_id = common::create_local_user(
        &pool,
        "actor@example.com",
        "Actor Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let bob_id = common::create_local_user(
        &pool,
        "bob@example.com",
        "Bob Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let charlie_id = common::create_local_user(
        &pool,
        "charlie@example.com",
        "Charlie Admin",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    let inactive_op_id = common::create_local_user(
        &pool,
        "inactive-op@example.com",
        "Inactive Ops",
        "Password123!",
        Role::Operator,
        false,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req@example.com",
        "Req User",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;

    let group_id = create_group(
        &pool,
        "Platform Ops",
        "platform-ops",
        &[bob_id, charlie_id, inactive_op_id, actor_id],
    )
    .await;
    let actor_auth = common::bearer_for(&state, actor_id, Role::Operator);

    // 1. PUT with assignee_id notifies bob (ticket_assigned) and does NOT emit ticket_status_changed.
    let ticket_a = Uuid::now_v7();
    let put_a = json!([
        {
            "op": "PUT",
            "table": "tickets",
            "id": ticket_a,
            "data": {
                "ticket_type": "incident",
                "title": "Database failover alert",
                "requester_id": req_id,
                "assignee_id": bob_id
            }
        }
    ]);
    let (status, body) = ops_upload(&app, &actor_auth, put_a.clone()).await;
    assert_eq!(status, StatusCode::OK, "put_a: {body}");

    let notifs_a = fetch_ticket_notifications(&pool, ticket_a).await;
    assert_eq!(notifs_a.len(), 1, "expected 1 notification for ticket_a");
    assert_eq!(notifs_a[0].user_id, bob_id);
    assert_eq!(notifs_a[0].actor_id, Some(actor_id));
    assert_eq!(notifs_a[0].notification_type, "ticket_assigned");
    assert_eq!(notifs_a[0].title, "INC-1 assigned to you");
    assert_eq!(notifs_a[0].body.as_deref(), Some("Database failover alert"));
    assert_eq!(notifs_a[0].payload["ticket_key"], "INC-1");
    assert_eq!(notifs_a[0].payload["ticket_type"], "incident");
    assert!(!notifs_a[0].read);

    // Replaying the same PUT op (idempotent retry) must not duplicate notifications.
    let (replay_status, replay_body) = ops_upload(&app, &actor_auth, put_a).await;
    assert_eq!(replay_status, StatusCode::OK, "replay put_a: {replay_body}");
    let notifs_a_after = fetch_ticket_notifications(&pool, ticket_a).await;
    assert_eq!(
        notifs_a_after.len(),
        1,
        "idempotent PUT replay must not duplicate notifications"
    );

    // 2. PUT with assignee_group_id notifies every active workbench member, excluding inactive & actor.
    let ticket_b = Uuid::now_v7();
    let (status, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": ticket_b,
                "data": {
                    "ticket_type": "incident",
                    "title": "Edge proxy errors",
                    "requester_id": req_id,
                    "assignee_group_id": group_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put_b: {body}");

    let notifs_b = fetch_ticket_notifications(&pool, ticket_b).await;
    assert_eq!(notifs_b.len(), 2, "expected bob and charlie only");
    for n in &notifs_b {
        assert_eq!(n.notification_type, "ticket_group_assigned");
        assert_eq!(n.actor_id, Some(actor_id));
        assert_eq!(n.title, "INC-2 assigned to Platform Ops");
        assert_eq!(n.payload["group_id"], group_id.to_string());
        assert_eq!(n.payload["group_name"], "Platform Ops");
    }
    assert!(notifs_b.iter().any(|n| n.user_id == bob_id));
    assert!(notifs_b.iter().any(|n| n.user_id == charlie_id));
    assert!(!notifs_b.iter().any(|n| n.user_id == inactive_op_id));
    assert!(!notifs_b.iter().any(|n| n.user_id == actor_id));

    // 3. PUT with both assignee_id = bob and assignee_group_id = g gives bob ticket_assigned and charlie ticket_group_assigned.
    let ticket_c = Uuid::now_v7();
    let (status, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": ticket_c,
                "data": {
                    "ticket_type": "incident",
                    "title": "Cache eviction storm",
                    "requester_id": req_id,
                    "assignee_id": bob_id,
                    "assignee_group_id": group_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put_c: {body}");

    let notifs_c = fetch_ticket_notifications(&pool, ticket_c).await;
    assert_eq!(notifs_c.len(), 2);
    let bob_notif = notifs_c
        .iter()
        .find(|n| n.user_id == bob_id)
        .expect("bob notification");
    assert_eq!(bob_notif.notification_type, "ticket_assigned");
    let charlie_notif = notifs_c
        .iter()
        .find(|n| n.user_id == charlie_id)
        .expect("charlie notification");
    assert_eq!(charlie_notif.notification_type, "ticket_group_assigned");

    // 4. Self-assignment (actor == assignee_id) emits 0 notifications.
    let ticket_d = Uuid::now_v7();
    let (status, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": ticket_d,
                "data": {
                    "ticket_type": "incident",
                    "title": "Self-assigned task",
                    "requester_id": req_id,
                    "assignee_id": actor_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put_d: {body}");
    assert!(
        fetch_ticket_notifications(&pool, ticket_d).await.is_empty(),
        "self-assignment must emit 0 notifications"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn patch_ticket_emits_assignment_status_dedup_and_enforces_boundaries(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let actor_id = common::create_local_user(
        &pool,
        "actor@example.com",
        "Actor Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let bob_id = common::create_local_user(
        &pool,
        "bob@example.com",
        "Bob Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let charlie_id = common::create_local_user(
        &pool,
        "charlie@example.com",
        "Charlie Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let dave_id = common::create_local_user(
        &pool,
        "dave@example.com",
        "Dave Watcher",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let inactive_op_id = common::create_local_user(
        &pool,
        "inactive-op@example.com",
        "Inactive Ops",
        "Password123!",
        Role::Operator,
        false,
    )
    .await;
    let inactive_watcher_id = common::create_local_user(
        &pool,
        "inactive-watcher@example.com",
        "Inactive Watcher",
        "Password123!",
        Role::Operator,
        false,
    )
    .await;
    let alice_id = common::create_local_user(
        &pool,
        "alice@example.com",
        "Alice Requester",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;
    let eve_id = common::create_local_user(
        &pool,
        "eve@example.com",
        "Eve Participant",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;
    let inactive_req_id = common::create_local_user(
        &pool,
        "inactive-req@example.com",
        "Inactive Requester",
        "Password123!",
        Role::Requester,
        false,
    )
    .await;
    let inactive_part_id = common::create_local_user(
        &pool,
        "inactive-part@example.com",
        "Inactive Participant",
        "Password123!",
        Role::Requester,
        false,
    )
    .await;

    let group_id = create_group(
        &pool,
        "SRE Team",
        "sre-team",
        &[bob_id, charlie_id, inactive_op_id],
    )
    .await;
    let actor_auth = common::bearer_for(&state, actor_id, Role::Operator);

    // 1. Assign None -> Some(bob) notifies bob; unassign Some(bob) -> None notifies nobody.
    let inc_1 = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": inc_1,
                "data": {
                    "ticket_type": "incident",
                    "title": "Latency spike",
                    "requester_id": alice_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PATCH",
                "table": "tickets",
                "id": inc_1,
                "expected_version": 1,
                "data": { "assignee_id": bob_id }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let notifs = fetch_ticket_notifications(&pool, inc_1).await;
    assert_eq!(notifs.len(), 1);
    assert_eq!(notifs[0].user_id, bob_id);
    assert_eq!(notifs[0].notification_type, "ticket_assigned");

    // Unassign -> no new notifications.
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PATCH",
                "table": "tickets",
                "id": inc_1,
                "expected_version": 2,
                "data": { "assignee_id": null }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(fetch_ticket_notifications(&pool, inc_1).await.len(), 1);

    // 2. Combined PATCH: assignee_id = bob, assignee_group_id = g (bob, charlie), status change, watchers dave & inactive_watcher & actor.
    // Also verify internal ticket boundary: requester alice gets 0 notifications on an incident.
    let inc_2 = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": inc_2,
                "data": {
                    "ticket_type": "incident",
                    "title": "Primary DB failover",
                    "requester_id": alice_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    add_watcher(&pool, inc_2, dave_id).await;
    add_watcher(&pool, inc_2, inactive_watcher_id).await;
    add_watcher(&pool, inc_2, actor_id).await;

    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PATCH",
                "table": "tickets",
                "id": inc_2,
                "expected_version": 1,
                "data": {
                    "assignee_id": bob_id,
                    "assignee_group_id": group_id,
                    "status": "in_progress"
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let notifs_inc2 = fetch_ticket_notifications(&pool, inc_2).await;
    assert_eq!(
        notifs_inc2.len(),
        3,
        "expected bob, charlie, dave only: {notifs_inc2:?}"
    );
    let bob_n = notifs_inc2.iter().find(|n| n.user_id == bob_id).unwrap();
    assert_eq!(bob_n.notification_type, "ticket_assigned");

    let charlie_n = notifs_inc2
        .iter()
        .find(|n| n.user_id == charlie_id)
        .unwrap();
    assert_eq!(charlie_n.notification_type, "ticket_group_assigned");

    let dave_n = notifs_inc2.iter().find(|n| n.user_id == dave_id).unwrap();
    assert_eq!(dave_n.notification_type, "ticket_status_changed");
    assert_eq!(dave_n.payload["from_status"], "new");
    assert_eq!(dave_n.payload["to_status"], "in_progress");
    assert_eq!(dave_n.payload["from_status_label"], "New");
    assert_eq!(dave_n.payload["to_status_label"], "In Progress");
    assert!(dave_n.payload.get("group_id").is_none());
    assert!(dave_n.payload.get("group_name").is_none());

    assert!(!notifs_inc2.iter().any(|n| n.user_id == actor_id));
    assert!(!notifs_inc2.iter().any(|n| n.user_id == alice_id));
    assert!(!notifs_inc2.iter().any(|n| n.user_id == inactive_op_id));
    assert!(!notifs_inc2.iter().any(|n| n.user_id == inactive_watcher_id));

    // 3. Status change on an inquiry notifies active requester_id (alice) and active participant (eve),
    // excluding inactive participant, with no group info in title/body/payload.
    let inq_1 = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": inq_1,
                "data": {
                    "ticket_type": "inquiry",
                    "title": "VPN setup question",
                    "requester_id": alice_id,
                    "assignee_group_id": group_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    add_participant_row(&pool, inq_1, "eve@example.com").await;
    add_participant_row(&pool, inq_1, "inactive-part@example.com").await;
    sqlx::query("DELETE FROM notifications WHERE ticket_id = $1")
        .bind(inq_1)
        .execute(&pool)
        .await
        .unwrap();

    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PATCH",
                "table": "tickets",
                "id": inq_1,
                "expected_version": 1,
                "data": { "status": "in_progress" }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let notifs_inq = fetch_ticket_notifications(&pool, inq_1).await;
    assert_eq!(
        notifs_inq.len(),
        4,
        "expected bob, charlie, alice, eve: {notifs_inq:?}"
    );
    for uid in [bob_id, charlie_id, alice_id, eve_id] {
        let n = notifs_inq
            .iter()
            .find(|n| n.user_id == uid)
            .unwrap_or_else(|| panic!("missing notification for {uid}"));
        assert_eq!(n.notification_type, "ticket_status_changed");
        assert!(n.payload.get("group_id").is_none());
        assert!(n.payload.get("group_name").is_none());
        assert!(!n.title.contains("SRE Team"));
        assert!(!n.body.as_deref().unwrap_or("").contains("SRE Team"));
        assert_eq!(n.payload["from_status"], "new");
        assert_eq!(n.payload["to_status"], "in_progress");
    }
    assert!(!notifs_inq.iter().any(|n| n.user_id == inactive_part_id));
    assert!(!notifs_inq.iter().any(|n| n.user_id == inactive_op_id));

    // 4. Review Focus #2: inactive requester receives 0 notifications; assigning to inactive or requester emits 0.
    let inq_inactive = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": inq_inactive,
                "data": {
                    "ticket_type": "inquiry",
                    "title": "Inactive requester inquiry",
                    "requester_id": inactive_req_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PATCH",
                "table": "tickets",
                "id": inq_inactive,
                "expected_version": 1,
                "data": {
                    "status": "in_progress",
                    "assignee_id": inactive_op_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        fetch_ticket_notifications(&pool, inq_inactive)
            .await
            .is_empty(),
        "inactive requester and inactive assignee must receive 0 notifications"
    );

    // Assigning a ticket to a requester-role user emits 0 assignment notifications.
    let inc_req_assignee = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": inc_req_assignee,
                "data": {
                    "ticket_type": "incident",
                    "title": "Misassigned to requester",
                    "requester_id": alice_id,
                    "assignee_id": alice_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        fetch_ticket_notifications(&pool, inc_req_assignee)
            .await
            .is_empty(),
        "requester-role user must never receive ticket_assigned"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn reopen_portal_comment_auto_resume_and_cancel_emit_status_notifications(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let actor_id = common::create_local_user(
        &pool,
        "actor@example.com",
        "Actor Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let bob_id = common::create_local_user(
        &pool,
        "bob@example.com",
        "Bob Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let charlie_id = common::create_local_user(
        &pool,
        "charlie@example.com",
        "Charlie Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let dave_id = common::create_local_user(
        &pool,
        "dave@example.com",
        "Dave Watcher",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let alice_id = common::create_local_user(
        &pool,
        "alice@example.com",
        "Alice Requester",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;
    let eve_id = common::create_local_user(
        &pool,
        "eve@example.com",
        "Eve Participant",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;

    let group_id = create_group(
        &pool,
        "Support Tier 1",
        "support-tier-1",
        &[bob_id, charlie_id],
    )
    .await;
    let actor_auth = common::bearer_for(&state, actor_id, Role::Operator);
    let alice_auth = common::bearer_for(&state, alice_id, Role::Requester);

    // 1. POST /api/v1/tickets/{id}/reopen on an inquiry notifies assignee, group, watchers, requester, participants (excl actor).
    let inq_reopen = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": inq_reopen,
                "data": {
                    "ticket_type": "inquiry",
                    "title": "Laptop replacement question",
                    "status": "closed",
                    "requester_id": alice_id,
                    "assignee_id": bob_id,
                    "assignee_group_id": group_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    add_watcher(&pool, inq_reopen, dave_id).await;
    add_watcher(&pool, inq_reopen, actor_id).await;
    add_participant_row(&pool, inq_reopen, "eve@example.com").await;
    sqlx::query("DELETE FROM notifications WHERE ticket_id = $1")
        .bind(inq_reopen)
        .execute(&pool)
        .await
        .unwrap();

    let reopen_resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/tickets/{inq_reopen}/reopen"),
        None,
        Some(&actor_auth),
        None,
    )
    .await;
    let (reopen_st, _, reopen_body) = common::read_response_json(reopen_resp).await;
    assert_eq!(reopen_st, StatusCode::OK, "reopen: {reopen_body}");

    let reopen_notifs = fetch_ticket_notifications(&pool, inq_reopen).await;
    assert_eq!(
        reopen_notifs.len(),
        5,
        "expected bob, charlie, dave, alice, eve: {reopen_notifs:?}"
    );
    for uid in [bob_id, charlie_id, dave_id, alice_id, eve_id] {
        let n = reopen_notifs
            .iter()
            .find(|n| n.user_id == uid)
            .unwrap_or_else(|| panic!("missing reopen notif for {uid}"));
        assert_eq!(n.notification_type, "ticket_status_changed");
        assert_eq!(n.actor_id, Some(actor_id));
        assert_eq!(n.payload["from_status"], "closed");
        assert_eq!(n.payload["to_status"], reopen_body["status"]);
    }
    assert!(!reopen_notifs.iter().any(|n| n.user_id == actor_id));

    // 2. POST /api/v1/portal/tickets/{id}/comments:
    // Regular comment (status unchanged) emits 0 notifications; auto-resume waiting_on_requester -> in_progress notifies all except commenting requester.
    let inq_comment = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": inq_comment,
                "data": {
                    "ticket_type": "inquiry",
                    "title": "SSO login issue",
                    "status": "in_progress",
                    "requester_id": alice_id,
                    "assignee_id": bob_id,
                    "assignee_group_id": group_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    add_watcher(&pool, inq_comment, dave_id).await;
    add_participant_row(&pool, inq_comment, "eve@example.com").await;
    sqlx::query("DELETE FROM notifications WHERE ticket_id = $1")
        .bind(inq_comment)
        .execute(&pool)
        .await
        .unwrap();

    // Regular comment while in_progress -> 0 notifications.
    let regular_resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{inq_comment}/comments"),
        Some(json!({ "body": "Just checking in" })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (reg_st, _, reg_body) = common::read_response_json(regular_resp).await;
    assert_eq!(reg_st, StatusCode::CREATED, "regular comment: {reg_body}");
    assert!(
        fetch_ticket_notifications(&pool, inq_comment)
            .await
            .is_empty(),
        "regular comment without status change must emit 0 notifications"
    );

    // Move to waiting_on_requester, clear notifications, then alice replies -> auto-resume notifies bob, charlie, dave, eve (excl alice).
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PATCH",
                "table": "tickets",
                "id": inq_comment,
                "expected_version": 1,
                "data": { "status": "waiting_on_requester" }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    sqlx::query("DELETE FROM notifications WHERE ticket_id = $1")
        .bind(inq_comment)
        .execute(&pool)
        .await
        .unwrap();

    let resume_resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{inq_comment}/comments"),
        Some(json!({ "body": "Here are the logs you asked for" })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (res_st, _, res_body) = common::read_response_json(resume_resp).await;
    assert_eq!(res_st, StatusCode::CREATED, "auto-resume: {res_body}");
    assert_eq!(res_body["ticket_status"], "in_progress");

    let resume_notifs = fetch_ticket_notifications(&pool, inq_comment).await;
    assert_eq!(
        resume_notifs.len(),
        4,
        "expected bob, charlie, dave, eve: {resume_notifs:?}"
    );
    for uid in [bob_id, charlie_id, dave_id, eve_id] {
        let n = resume_notifs
            .iter()
            .find(|n| n.user_id == uid)
            .unwrap_or_else(|| panic!("missing auto-resume notif for {uid}"));
        assert_eq!(n.notification_type, "ticket_status_changed");
        assert_eq!(n.actor_id, Some(alice_id));
        assert_eq!(n.payload["from_status"], "waiting_on_requester");
        assert_eq!(n.payload["to_status"], "in_progress");
    }
    assert!(!resume_notifs.iter().any(|n| n.user_id == alice_id));

    // 3. POST /api/v1/portal/tickets/{id}/cancel notifies assignee, group, watchers, participants (excl cancelling requester).
    let req_cancel = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": req_cancel,
                "data": {
                    "ticket_type": "request",
                    "title": "Monitor stand request",
                    "status": "new",
                    "requester_id": alice_id,
                    "assignee_id": bob_id,
                    "assignee_group_id": group_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    add_watcher(&pool, req_cancel, dave_id).await;
    add_participant_row(&pool, req_cancel, "eve@example.com").await;
    sqlx::query("DELETE FROM notifications WHERE ticket_id = $1")
        .bind(req_cancel)
        .execute(&pool)
        .await
        .unwrap();

    let cancel_resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{req_cancel}/cancel"),
        None,
        Some(&alice_auth),
        None,
    )
    .await;
    let (cancel_st, _, cancel_body) = common::read_response_json(cancel_resp).await;
    assert_eq!(cancel_st, StatusCode::OK, "cancel: {cancel_body}");
    assert_eq!(cancel_body["status"], "cancelled");

    let cancel_notifs = fetch_ticket_notifications(&pool, req_cancel).await;
    assert_eq!(
        cancel_notifs.len(),
        4,
        "expected bob, charlie, dave, eve: {cancel_notifs:?}"
    );
    for uid in [bob_id, charlie_id, dave_id, eve_id] {
        let n = cancel_notifs
            .iter()
            .find(|n| n.user_id == uid)
            .unwrap_or_else(|| panic!("missing cancel notif for {uid}"));
        assert_eq!(n.notification_type, "ticket_status_changed");
        assert_eq!(n.actor_id, Some(alice_id));
        assert_eq!(n.payload["from_status"], "new");
        assert_eq!(n.payload["to_status"], "cancelled");
    }
    assert!(!cancel_notifs.iter().any(|n| n.user_id == alice_id));
}

#[sqlx::test(migrations = "./migrations")]
async fn demoting_operator_to_requester_purges_workbench_and_inaccessible_notifications(
    pool: PgPool,
) {
    let (app, state) = common::test_app(pool.clone());

    let admin_id = common::create_local_user(
        &pool,
        "admin@example.com",
        "Admin User",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    let actor_id = common::create_local_user(
        &pool,
        "actor@example.com",
        "Actor Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let demoted_id = common::create_local_user(
        &pool,
        "demote-me@example.com",
        "Demoted Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let other_req_id = common::create_local_user(
        &pool,
        "other-req@example.com",
        "Other Requester",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;

    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);
    let actor_auth = common::bearer_for(&state, actor_id, Role::Operator);

    let incident_id = Uuid::now_v7();
    let other_request_id = Uuid::now_v7();
    let own_inquiry_id = Uuid::now_v7();
    let participant_request_id = Uuid::now_v7();

    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": incident_id,
                "data": {
                    "ticket_type": "incident",
                    "title": "Internal outage",
                    "requester_id": demoted_id
                }
            },
            {
                "op": "PUT",
                "table": "tickets",
                "id": other_request_id,
                "data": {
                    "ticket_type": "request",
                    "title": "Someone else's request",
                    "requester_id": other_req_id
                }
            },
            {
                "op": "PUT",
                "table": "tickets",
                "id": own_inquiry_id,
                "data": {
                    "ticket_type": "inquiry",
                    "title": "Own inquiry",
                    "requester_id": demoted_id
                }
            },
            {
                "op": "PUT",
                "table": "tickets",
                "id": participant_request_id,
                "data": {
                    "ticket_type": "request",
                    "title": "Shared request",
                    "requester_id": other_req_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    add_participant_row(&pool, participant_request_id, "demote-me@example.com").await;

    async fn seed_notif(
        pool: &PgPool,
        user_id: Uuid,
        ticket_id: Uuid,
        actor_id: Uuid,
        kind: &str,
        title: &str,
    ) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO notifications (id, user_id, ticket_id, actor_id, notification_type, title, body, payload)
             VALUES ($1, $2, $3, $4, $5, $6, NULL, '{}'::jsonb)",
        )
        .bind(id)
        .bind(user_id)
        .bind(ticket_id)
        .bind(actor_id)
        .bind(kind)
        .bind(title)
        .execute(pool)
        .await
        .expect("seed notification");
        id
    }

    // Notifications that MUST be deleted on demotion:
    let _assigned_on_own = seed_notif(
        &pool,
        demoted_id,
        own_inquiry_id,
        actor_id,
        "ticket_assigned",
        "INQ-1 assigned to you",
    )
    .await;
    let _group_assigned_on_own = seed_notif(
        &pool,
        demoted_id,
        own_inquiry_id,
        actor_id,
        "ticket_group_assigned",
        "INQ-1 assigned to Ops",
    )
    .await;
    let _status_on_incident = seed_notif(
        &pool,
        demoted_id,
        incident_id,
        actor_id,
        "ticket_status_changed",
        "INC-1 status changed",
    )
    .await;
    let _status_on_other_req = seed_notif(
        &pool,
        demoted_id,
        other_request_id,
        actor_id,
        "ticket_status_changed",
        "REQ-1 status changed",
    )
    .await;

    // Notifications that MUST be kept on demotion:
    let kept_own_inquiry = seed_notif(
        &pool,
        demoted_id,
        own_inquiry_id,
        actor_id,
        "ticket_status_changed",
        "INQ-1 status changed to In Progress",
    )
    .await;
    let kept_participant_request = seed_notif(
        &pool,
        demoted_id,
        participant_request_id,
        actor_id,
        "ticket_status_changed",
        "REQ-2 status changed to In Progress",
    )
    .await;

    // Another user's notification must remain untouched.
    let other_user_notif = seed_notif(
        &pool,
        actor_id,
        incident_id,
        admin_id,
        "ticket_assigned",
        "INC-1 assigned to you",
    )
    .await;

    let resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{demoted_id}"),
        Some(json!({ "role": "requester" })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(resp).await;
    assert_eq!(status, StatusCode::OK, "demote user: {body}");
    assert_eq!(body["role"], "requester");

    let remaining_demoted: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM notifications WHERE user_id = $1 ORDER BY created_at ASC, id ASC",
    )
    .bind(demoted_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        remaining_demoted.len(),
        2,
        "expected only accessible portal status notifications to remain"
    );
    assert!(remaining_demoted.contains(&kept_own_inquiry));
    assert!(remaining_demoted.contains(&kept_participant_request));

    let other_still_exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM notifications WHERE id = $1)")
            .bind(other_user_notif)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(other_still_exists, "other user's notifications must remain");
}
