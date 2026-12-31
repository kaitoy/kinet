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
        "INSERT INTO user_groups (id, name, slug, description, is_active, tenant_id)
         VALUES ($1, $2, $3, '', TRUE, '01950000-0000-7000-8000-000000000001')",
    )
    .bind(group_id)
    .bind(name)
    .bind(slug)
    .execute(pool)
    .await
    .expect("insert user group");

    for &uid in member_ids {
        sqlx::query(
            "INSERT INTO user_group_members (id, group_id, user_id, tenant_id)
             VALUES ($1, $2, $3, '01950000-0000-7000-8000-000000000001')",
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
        "INSERT INTO ticket_watchers (id, ticket_id, user_id, email, role, tenant_id)
         VALUES ($1, $2, $3, NULL, 'watcher', '01950000-0000-7000-8000-000000000001')",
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
        "INSERT INTO ticket_watchers (id, ticket_id, user_id, email, role, tenant_id)
         VALUES ($1, $2, NULL, $3, 'participant', '01950000-0000-7000-8000-000000000001')",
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
    // Clear ticket_created notifications from unassigned creation before asserting PATCH behavior.
    sqlx::query("DELETE FROM notifications WHERE ticket_id = $1")
        .bind(inc_1)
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
    // Clear ticket_created notifications from unassigned creation before asserting combined PATCH.
    sqlx::query("DELETE FROM notifications WHERE ticket_id = $1")
        .bind(inc_2)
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
    // Clear ticket_created notifications from unassigned creation before asserting PATCH exclusions.
    sqlx::query("DELETE FROM notifications WHERE ticket_id = $1")
        .bind(inq_inactive)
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

    // Regular comment while in_progress -> emits public_comment_added to bob, charlie, dave, eve (excl alice).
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
    let regular_notifs = fetch_ticket_notifications(&pool, inq_comment).await;
    assert_eq!(
        regular_notifs.len(),
        4,
        "regular public comment notifies bob, charlie, dave, eve: {regular_notifs:?}"
    );
    for uid in [bob_id, charlie_id, dave_id, eve_id] {
        let n = regular_notifs
            .iter()
            .find(|n| n.user_id == uid)
            .unwrap_or_else(|| panic!("missing regular comment notif for {uid}"));
        assert_eq!(n.notification_type, "public_comment_added");
        assert_eq!(n.actor_id, Some(alice_id));
    }
    assert!(!regular_notifs.iter().any(|n| n.user_id == alice_id));

    // Move to waiting_on_requester, clear notifications, then alice replies -> auto-resume deduplicates
    // to a single public_comment_added notification (precedence 4 > 6) for bob, charlie, dave, eve.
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
        assert_eq!(n.notification_type, "public_comment_added");
        assert_eq!(n.actor_id, Some(alice_id));
        assert_eq!(n.body.as_deref(), Some("Here are the logs you asked for"));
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
    // Clear ticket_created notifications emitted during fixture setup before seeding explicit cases.
    sqlx::query("DELETE FROM notifications")
        .execute(&pool)
        .await
        .unwrap();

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
            "INSERT INTO notifications (id, user_id, ticket_id, actor_id, notification_type, title, body, payload, tenant_id)
             VALUES ($1, $2, $3, $4, $5, $6, NULL, '{}'::jsonb, '01950000-0000-7000-8000-000000000001')",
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
    let _approval_decided_on_own = seed_notif(
        &pool,
        demoted_id,
        own_inquiry_id,
        actor_id,
        "approval_decided",
        "Approval decided on INQ-1",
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
    let kept_approval_requested = seed_notif(
        &pool,
        demoted_id,
        incident_id,
        actor_id,
        "approval_requested",
        "Your approval is requested on INC-1",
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
        3,
        "expected only accessible portal status and approval_requested notifications to remain"
    );
    assert!(remaining_demoted.contains(&kept_own_inquiry));
    assert!(remaining_demoted.contains(&kept_participant_request));
    assert!(remaining_demoted.contains(&kept_approval_requested));

    let other_still_exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM notifications WHERE id = $1)")
            .bind(other_user_notif)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(other_still_exists, "other user's notifications must remain");
}

#[derive(Debug, sqlx::FromRow)]
struct OutboxRow {
    id: Uuid,
    channel: String,
    notification_id: Option<Uuid>,
    ticket_id: Option<Uuid>,
    recipient_user_id: Option<Uuid>,
    notification_type: String,
    recipient: String,
    subject: Option<String>,
    payload: Value,
    status: String,
    attempts: i32,
    max_attempts: i32,
}

async fn fetch_ticket_outbox(pool: &PgPool, ticket_id: Uuid) -> Vec<OutboxRow> {
    sqlx::query_as(
        "SELECT id, channel, notification_id, ticket_id, recipient_user_id,
                notification_type, recipient, subject, payload, status, attempts, max_attempts
         FROM notification_outbox
         WHERE ticket_id = $1
         ORDER BY created_at ASC, id ASC",
    )
    .bind(ticket_id)
    .fetch_all(pool)
    .await
    .expect("fetch outbox rows")
}

fn test_app_with_base_url(pool: PgPool, base_url: &str) -> (axum::Router, kinet_api::AppState) {
    let mut cfg =
        kinet_api::config::Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    cfg.app_base_url = Some(base_url.to_string());
    cfg.email_worker.max_attempts = 7;
    common::test_app_with_config(pool, cfg)
}

#[sqlx::test(migrations = "./migrations")]
async fn emits_ticket_created_and_enqueues_email_for_unassigned_vs_assigned_tickets(pool: PgPool) {
    common::enable_smtp(&pool).await;
    let (app, state) = test_app_with_base_url(pool.clone(), "https://kinet.example.com");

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
    let admin_id = common::create_local_user(
        &pool,
        "admin@example.com",
        "Admin User",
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
    let alice_id = common::create_local_user(
        &pool,
        "alice@example.com",
        "Alice Requester",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;

    let actor_auth = common::bearer_for(&state, actor_id, Role::Operator);
    let alice_auth = common::bearer_for(&state, alice_id, Role::Requester);

    // 1. Portal ticket creation notifies all active operators/admins (excl actor) and enqueues outbox rows.
    let portal_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/portal/tickets",
        Some(json!({
            "ticket_type": "inquiry",
            "title": "Need Wi-Fi certificate",
            "description": "My laptop lost the corp cert."
        })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (st, _, portal_ticket) = common::read_response_json(portal_resp).await;
    assert_eq!(st, StatusCode::CREATED, "{portal_ticket}");
    let portal_tid = Uuid::parse_str(portal_ticket["id"].as_str().unwrap()).unwrap();

    let portal_notifs = fetch_ticket_notifications(&pool, portal_tid).await;
    assert_eq!(portal_notifs.len(), 3, "expected actor, bob, admin");
    for uid in [actor_id, bob_id, admin_id] {
        let n = portal_notifs.iter().find(|n| n.user_id == uid).unwrap();
        assert_eq!(n.notification_type, "ticket_created");
        assert_eq!(n.actor_id, Some(alice_id));
    }
    assert!(!portal_notifs.iter().any(|n| n.user_id == alice_id));
    assert!(!portal_notifs.iter().any(|n| n.user_id == inactive_op_id));

    let portal_outbox = fetch_ticket_outbox(&pool, portal_tid).await;
    assert_eq!(portal_outbox.len(), 3);
    for row in &portal_outbox {
        assert_eq!(row.channel, "email");
        assert_eq!(row.status, "pending");
        assert_eq!(row.attempts, 0);
        assert_eq!(row.max_attempts, 7);
        assert_eq!(row.notification_type, "ticket_created");
        assert!(row.notification_id.is_some());
        assert_eq!(row.ticket_id, Some(portal_tid));
        let subj = row.subject.as_deref().unwrap();
        assert!(subj.starts_with("[INQ-1] New Inquiry: Need Wi-Fi certificate"));
        assert_eq!(row.payload["ticket_key"], "INQ-1");
        assert_eq!(
            row.payload["message_id"],
            format!("<notif-{}@kinet.example.com>", row.id)
        );
        assert!(row.payload.get("in_reply_to").is_none() || row.payload["in_reply_to"].is_null());
        assert_eq!(
            row.payload["references"],
            json!([format!("<ticket-{portal_tid}@kinet.example.com>")])
        );
        assert_eq!(
            row.payload["deep_link"],
            format!("https://kinet.example.com/ops/tickets/{portal_tid}")
        );
        assert!(row.payload["body"]
            .as_str()
            .unwrap()
            .contains("My laptop lost the corp cert."));
    }

    // 2. Operator creating assigned inquiry notifies assignee via ticket_assigned (no all-op broadcast)
    // and notifies requester via ticket_created.
    let inq_assigned = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": inq_assigned,
                "data": {
                    "ticket_type": "inquiry",
                    "title": "Onboarding laptop request",
                    "description": "Assigned directly to Bob.",
                    "requester_id": alice_id,
                    "assignee_id": bob_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let inq_notifs = fetch_ticket_notifications(&pool, inq_assigned).await;
    assert_eq!(inq_notifs.len(), 2, "expected bob and alice only");
    let bob_n = inq_notifs.iter().find(|n| n.user_id == bob_id).unwrap();
    assert_eq!(bob_n.notification_type, "ticket_assigned");
    let alice_n = inq_notifs.iter().find(|n| n.user_id == alice_id).unwrap();
    assert_eq!(alice_n.notification_type, "ticket_created");
    assert!(!inq_notifs.iter().any(|n| n.user_id == admin_id));

    let inq_outbox = fetch_ticket_outbox(&pool, inq_assigned).await;
    assert_eq!(inq_outbox.len(), 2);
    let alice_mail = inq_outbox
        .iter()
        .find(|r| r.recipient_user_id == Some(alice_id))
        .unwrap();
    assert_eq!(alice_mail.recipient, "alice@example.com");
    assert_eq!(alice_mail.notification_type, "ticket_created");
    assert_eq!(
        alice_mail.payload["deep_link"],
        format!("https://kinet.example.com/portal/tickets/{inq_assigned}")
    );
    let bob_mail = inq_outbox
        .iter()
        .find(|r| r.recipient_user_id == Some(bob_id))
        .unwrap();
    assert_eq!(bob_mail.notification_type, "ticket_assigned");
    assert_eq!(
        bob_mail.payload["in_reply_to"],
        format!("<ticket-{inq_assigned}@kinet.example.com>")
    );

    // 3. Operator creating assigned incident notifies assignee only (never requester).
    let inc_assigned = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": inc_assigned,
                "data": {
                    "ticket_type": "incident",
                    "title": "Internal DB outage",
                    "requester_id": alice_id,
                    "assignee_id": bob_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let inc_notifs = fetch_ticket_notifications(&pool, inc_assigned).await;
    assert_eq!(inc_notifs.len(), 1);
    assert_eq!(inc_notifs[0].user_id, bob_id);
    assert_eq!(inc_notifs[0].notification_type, "ticket_assigned");
    let inc_outbox = fetch_ticket_outbox(&pool, inc_assigned).await;
    assert_eq!(inc_outbox.len(), 1);
    assert_eq!(inc_outbox[0].recipient_user_id, Some(bob_id));
}

#[sqlx::test(migrations = "./migrations")]
async fn emits_public_and_internal_comments_with_strict_requester_isolation(pool: PgPool) {
    common::enable_smtp(&pool).await;
    let (app, state) = test_app_with_base_url(pool.clone(), "https://kinet.example.com");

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

    let group_id = create_group(&pool, "Secret Tier 3", "secret-tier-3", &[charlie_id]).await;
    let actor_auth = common::bearer_for(&state, actor_id, Role::Operator);

    let inq_id = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": inq_id,
                "data": {
                    "ticket_type": "inquiry",
                    "title": "SSO issue",
                    "requester_id": alice_id,
                    "assignee_id": bob_id,
                    "assignee_group_id": group_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    add_watcher(&pool, inq_id, dave_id).await;
    add_participant_row(&pool, inq_id, "eve@example.com").await;

    sqlx::query("DELETE FROM notification_outbox WHERE ticket_id = $1")
        .bind(inq_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM notifications WHERE ticket_id = $1")
        .bind(inq_id)
        .execute(&pool)
        .await
        .unwrap();

    // 1. Internal comment notifies workbench recipients only; zero in-app or outbox rows for requester/participant.
    let internal_comment_id = Uuid::now_v7();
    let internal_op = json!([
        {
            "op": "PUT",
            "table": "ticket_comments",
            "id": internal_comment_id,
            "data": {
                "ticket_id": inq_id,
                "visibility": "internal",
                "body": "Internal triage note: check IdP logs"
            }
        }
    ]);
    let (st, body) = ops_upload(&app, &actor_auth, internal_op.clone()).await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let internal_notifs = fetch_ticket_notifications(&pool, inq_id).await;
    assert_eq!(internal_notifs.len(), 3, "expected bob, charlie, dave only");
    for uid in [bob_id, charlie_id, dave_id] {
        let n = internal_notifs.iter().find(|n| n.user_id == uid).unwrap();
        assert_eq!(n.notification_type, "internal_comment_added");
    }
    assert!(!internal_notifs.iter().any(|n| n.user_id == alice_id));
    assert!(!internal_notifs.iter().any(|n| n.user_id == eve_id));

    let internal_outbox = fetch_ticket_outbox(&pool, inq_id).await;
    assert_eq!(internal_outbox.len(), 3);
    for row in &internal_outbox {
        assert_eq!(row.notification_type, "internal_comment_added");
        assert!(row.payload["body"]
            .as_str()
            .unwrap()
            .contains("[Internal Note]"));
        assert!(row.payload["body"]
            .as_str()
            .unwrap()
            .contains("Internal triage note: check IdP logs"));
        assert_eq!(
            row.payload["in_reply_to"],
            format!("<ticket-{inq_id}@kinet.example.com>")
        );
    }

    // Idempotent replay produces zero extra notifications or outbox rows.
    let (st, body) = ops_upload(&app, &actor_auth, internal_op).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(fetch_ticket_notifications(&pool, inq_id).await.len(), 3);
    assert_eq!(fetch_ticket_outbox(&pool, inq_id).await.len(), 3);

    sqlx::query("DELETE FROM notification_outbox WHERE ticket_id = $1")
        .bind(inq_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM notifications WHERE ticket_id = $1")
        .bind(inq_id)
        .execute(&pool)
        .await
        .unwrap();

    // 2. Public comment notifies both workbench and portal recipients, without leaking group name to requesters.
    let public_comment_id = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "ticket_comments",
                "id": public_comment_id,
                "data": {
                    "ticket_id": inq_id,
                    "visibility": "public",
                    "body": "Please try signing in again."
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let public_notifs = fetch_ticket_notifications(&pool, inq_id).await;
    assert_eq!(
        public_notifs.len(),
        5,
        "expected bob, charlie, dave, alice, eve"
    );
    for uid in [bob_id, charlie_id, dave_id, alice_id, eve_id] {
        let n = public_notifs.iter().find(|n| n.user_id == uid).unwrap();
        assert_eq!(n.notification_type, "public_comment_added");
    }

    let public_outbox = fetch_ticket_outbox(&pool, inq_id).await;
    assert_eq!(public_outbox.len(), 5);
    for uid in [alice_id, eve_id] {
        let mail = public_outbox
            .iter()
            .find(|r| r.recipient_user_id == Some(uid))
            .unwrap();
        let body_text = mail.payload["body"].as_str().unwrap();
        assert!(body_text.contains("Please try signing in again."));
        assert!(!body_text.contains("Secret Tier 3"));
        assert!(!body_text.contains("[Internal Note]"));
        assert_eq!(
            mail.payload["deep_link"],
            format!("https://kinet.example.com/portal/tickets/{inq_id}")
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn portal_comment_auto_resume_deduplicates_to_single_comment_notification(pool: PgPool) {
    common::enable_smtp(&pool).await;
    let (app, state) = test_app_with_base_url(pool.clone(), "https://kinet.example.com");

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

    let group_id = create_group(&pool, "Desk Support", "desk-support", &[charlie_id]).await;
    let actor_auth = common::bearer_for(&state, actor_id, Role::Operator);
    let alice_auth = common::bearer_for(&state, alice_id, Role::Requester);

    let inq_id = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": inq_id,
                "data": {
                    "ticket_type": "inquiry",
                    "title": "Printer offline",
                    "status": "waiting_on_requester",
                    "requester_id": alice_id,
                    "assignee_id": bob_id,
                    "assignee_group_id": group_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    add_participant_row(&pool, inq_id, "eve@example.com").await;

    sqlx::query("DELETE FROM notification_outbox WHERE ticket_id = $1")
        .bind(inq_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM notifications WHERE ticket_id = $1")
        .bind(inq_id)
        .execute(&pool)
        .await
        .unwrap();

    let resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/portal/tickets/{inq_id}/comments"),
        Some(json!({ "body": "I rebooted the printer." })),
        Some(&alice_auth),
        None,
    )
    .await;
    let (st, _, resp_body) = common::read_response_json(resp).await;
    assert_eq!(st, StatusCode::CREATED, "{resp_body}");
    assert_eq!(resp_body["ticket_status"], "in_progress");

    let notifs = fetch_ticket_notifications(&pool, inq_id).await;
    assert_eq!(
        notifs.len(),
        3,
        "exactly 1 notification each for bob, charlie, eve"
    );
    for uid in [bob_id, charlie_id, eve_id] {
        let matching: Vec<_> = notifs.iter().filter(|n| n.user_id == uid).collect();
        assert_eq!(matching.len(), 1);
        assert_eq!(matching[0].notification_type, "public_comment_added");
    }

    let outbox = fetch_ticket_outbox(&pool, inq_id).await;
    assert_eq!(
        outbox.len(),
        3,
        "exactly 1 outbox row each for bob, charlie, eve"
    );
    for uid in [bob_id, charlie_id, eve_id] {
        let matching: Vec<_> = outbox
            .iter()
            .filter(|r| r.recipient_user_id == Some(uid))
            .collect();
        assert_eq!(matching.len(), 1);
        assert_eq!(matching[0].notification_type, "public_comment_added");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn emits_priority_escalated_only_when_display_order_decreases_and_never_to_requesters(
    pool: PgPool,
) {
    common::enable_smtp(&pool).await;
    let (app, state) = test_app_with_base_url(pool.clone(), "https://kinet.example.com");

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

    let actor_auth = common::bearer_for(&state, actor_id, Role::Operator);
    let inq_id = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": inq_id,
                "data": {
                    "ticket_type": "inquiry",
                    "title": "Slow export job",
                    "priority": "low",
                    "requester_id": alice_id,
                    "assignee_id": bob_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    add_watcher(&pool, inq_id, dave_id).await;
    add_participant_row(&pool, inq_id, "eve@example.com").await;

    sqlx::query("DELETE FROM notification_outbox WHERE ticket_id = $1")
        .bind(inq_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM notifications WHERE ticket_id = $1")
        .bind(inq_id)
        .execute(&pool)
        .await
        .unwrap();

    // 1. Escalate low -> urgent notifies workbench recipients only.
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PATCH",
                "table": "tickets",
                "id": inq_id,
                "expected_version": 1,
                "data": { "priority": "urgent" }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let notifs = fetch_ticket_notifications(&pool, inq_id).await;
    assert_eq!(notifs.len(), 2, "expected bob and dave only");
    for uid in [bob_id, dave_id] {
        let n = notifs.iter().find(|n| n.user_id == uid).unwrap();
        assert_eq!(n.notification_type, "priority_escalated");
        assert_eq!(n.payload["from_priority"], "low");
        assert_eq!(n.payload["to_priority"], "urgent");
    }
    assert!(!notifs.iter().any(|n| n.user_id == alice_id));
    assert!(!notifs.iter().any(|n| n.user_id == eve_id));

    let outbox = fetch_ticket_outbox(&pool, inq_id).await;
    assert_eq!(outbox.len(), 2);
    for row in &outbox {
        assert_eq!(row.notification_type, "priority_escalated");
        assert!(row.payload["body"]
            .as_str()
            .unwrap()
            .contains("Priority: Low -> Urgent"));
    }

    sqlx::query("DELETE FROM notification_outbox WHERE ticket_id = $1")
        .bind(inq_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM notifications WHERE ticket_id = $1")
        .bind(inq_id)
        .execute(&pool)
        .await
        .unwrap();

    // 2. De-escalate urgent -> low emits nothing.
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PATCH",
                "table": "tickets",
                "id": inq_id,
                "expected_version": 2,
                "data": { "priority": "low" }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(fetch_ticket_notifications(&pool, inq_id).await.is_empty());
    assert!(fetch_ticket_outbox(&pool, inq_id).await.is_empty());

    // 3. Combined escalation + status change: workbench gets priority_escalated, portal gets ticket_status_changed.
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PATCH",
                "table": "tickets",
                "id": inq_id,
                "expected_version": 3,
                "data": { "priority": "high", "status": "in_progress" }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let combined_notifs = fetch_ticket_notifications(&pool, inq_id).await;
    assert_eq!(combined_notifs.len(), 4);
    for uid in [bob_id, dave_id] {
        assert_eq!(
            combined_notifs
                .iter()
                .find(|n| n.user_id == uid)
                .unwrap()
                .notification_type,
            "priority_escalated"
        );
    }
    for uid in [alice_id, eve_id] {
        assert_eq!(
            combined_notifs
                .iter()
                .find(|n| n.user_id == uid)
                .unwrap()
                .notification_type,
            "ticket_status_changed"
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn skips_outbox_when_smtp_disabled_or_user_opted_out(pool: PgPool) {
    let (app, state) = test_app_with_base_url(pool.clone(), "https://kinet.example.com");

    let actor_id = common::create_local_user(
        &pool,
        "actor@example.com",
        "Actor Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let opted_out_id = common::create_local_user(
        &pool,
        "opted-out@example.com",
        "Opted Out",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let default_on_id = common::create_local_user(
        &pool,
        "default-on@example.com",
        "Default On",
        "Password123!",
        Role::Operator,
        true,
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

    let actor_auth = common::bearer_for(&state, actor_id, Role::Operator);
    let group_id = create_group(
        &pool,
        "Ops Team",
        "ops-team",
        &[opted_out_id, default_on_id],
    )
    .await;

    // 1. SMTP disabled -> notifications saved, 0 outbox rows.
    let ticket_disabled = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": ticket_disabled,
                "data": {
                    "ticket_type": "incident",
                    "title": "SMTP disabled test",
                    "requester_id": req_id,
                    "assignee_group_id": group_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(
        fetch_ticket_notifications(&pool, ticket_disabled)
            .await
            .len(),
        2
    );
    assert!(fetch_ticket_outbox(&pool, ticket_disabled).await.is_empty());

    // 2. SMTP enabled, opted_out_id opts out of ticket_group_assigned -> gets in-app only; default_on_id gets both.
    common::enable_smtp(&pool).await;
    sqlx::query(
        "INSERT INTO user_notification_preferences (user_id, notification_type, email_enabled)
         VALUES ($1, 'ticket_group_assigned', FALSE)",
    )
    .bind(opted_out_id)
    .execute(&pool)
    .await
    .unwrap();

    let ticket_opt_out = Uuid::now_v7();
    let (st, body) = ops_upload(
        &app,
        &actor_auth,
        json!([
            {
                "op": "PUT",
                "table": "tickets",
                "id": ticket_opt_out,
                "data": {
                    "ticket_type": "incident",
                    "title": "Opt-out preference test",
                    "requester_id": req_id,
                    "assignee_group_id": group_id
                }
            }
        ]),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(
        fetch_ticket_notifications(&pool, ticket_opt_out)
            .await
            .len(),
        2
    );
    let outbox = fetch_ticket_outbox(&pool, ticket_opt_out).await;
    assert_eq!(outbox.len(), 1);
    assert_eq!(outbox[0].recipient_user_id, Some(default_on_id));
}

#[sqlx::test(migrations = "./migrations")]
async fn demotion_and_deactivation_purge_pending_outbox_rows(pool: PgPool) {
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
    let demoted_id = common::create_local_user(
        &pool,
        "demote-outbox@example.com",
        "Demoted Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let deactivate_id = common::create_local_user(
        &pool,
        "deactivate-me@example.com",
        "Deactivate Ops",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let other_req_id = common::create_local_user(
        &pool,
        "other-req@example.com",
        "Other Req",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;

    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);
    let incident_id = Uuid::now_v7();
    let other_request_id = Uuid::now_v7();
    let own_inquiry_id = Uuid::now_v7();
    let participant_request_id = Uuid::now_v7();

    let (st, body) = ops_upload(
        &app,
        &admin_auth,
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
                    "title": "Other request",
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
    add_participant_row(&pool, participant_request_id, "demote-outbox@example.com").await;

    async fn seed_outbox(
        pool: &PgPool,
        user_id: Uuid,
        ticket_id: Option<Uuid>,
        kind: &str,
        status: &str,
    ) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO notification_outbox (
                 id, channel, ticket_id, recipient_user_id, notification_type,
                 recipient, subject, payload, status, attempts, max_attempts, tenant_id
             )
             VALUES ($1, 'email', $2, $3, $4, 'u@example.com', 'subj', '{}'::jsonb, $5, 0, 9, '01950000-0000-7000-8000-000000000001')",
        )
        .bind(id)
        .bind(ticket_id)
        .bind(user_id)
        .bind(kind)
        .bind(status)
        .execute(pool)
        .await
        .expect("seed outbox row");
        id
    }

    // Must be purged on demotion:
    let _p_assigned = seed_outbox(
        &pool,
        demoted_id,
        Some(own_inquiry_id),
        "ticket_assigned",
        "pending",
    )
    .await;
    let _p_internal = seed_outbox(
        &pool,
        demoted_id,
        Some(own_inquiry_id),
        "internal_comment_added",
        "pending",
    )
    .await;
    let _p_priority = seed_outbox(
        &pool,
        demoted_id,
        Some(own_inquiry_id),
        "priority_escalated",
        "pending",
    )
    .await;
    let _p_approval_decided = seed_outbox(
        &pool,
        demoted_id,
        Some(own_inquiry_id),
        "approval_decided",
        "pending",
    )
    .await;
    let _p_orphaned_approval =
        seed_outbox(&pool, demoted_id, None, "approval_requested", "pending").await;
    let _p_inc = seed_outbox(
        &pool,
        demoted_id,
        Some(incident_id),
        "ticket_status_changed",
        "pending",
    )
    .await;
    let _p_other = seed_outbox(
        &pool,
        demoted_id,
        Some(other_request_id),
        "ticket_status_changed",
        "pending",
    )
    .await;

    // Must be kept on demotion:
    let k_own_comment = seed_outbox(
        &pool,
        demoted_id,
        Some(own_inquiry_id),
        "public_comment_added",
        "pending",
    )
    .await;
    let k_part_created = seed_outbox(
        &pool,
        demoted_id,
        Some(participant_request_id),
        "ticket_created",
        "pending",
    )
    .await;
    let k_approval_requested = seed_outbox(
        &pool,
        demoted_id,
        Some(incident_id),
        "approval_requested",
        "pending",
    )
    .await;
    let k_sent = seed_outbox(
        &pool,
        demoted_id,
        Some(incident_id),
        "internal_comment_added",
        "sent",
    )
    .await;
    let k_failed = seed_outbox(
        &pool,
        demoted_id,
        Some(incident_id),
        "priority_escalated",
        "failed",
    )
    .await;

    // Deactivate user rows:
    let _deact_pending = seed_outbox(
        &pool,
        deactivate_id,
        Some(own_inquiry_id),
        "public_comment_added",
        "pending",
    )
    .await;
    let k_deact_sent = seed_outbox(
        &pool,
        deactivate_id,
        Some(incident_id),
        "ticket_assigned",
        "sent",
    )
    .await;
    let k_deact_failed = seed_outbox(
        &pool,
        deactivate_id,
        Some(incident_id),
        "priority_escalated",
        "failed",
    )
    .await;

    // Other user's pending row must remain untouched.
    let k_other_user = seed_outbox(
        &pool,
        admin_id,
        Some(incident_id),
        "internal_comment_added",
        "pending",
    )
    .await;

    // Demote operator -> requester.
    let resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{demoted_id}"),
        Some(json!({ "role": "requester" })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (st, _, body) = common::read_response_json(resp).await;
    assert_eq!(st, StatusCode::OK, "demote: {body}");

    let remaining_demoted: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM notification_outbox WHERE recipient_user_id = $1")
            .bind(demoted_id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(remaining_demoted.len(), 5);
    for id in [
        k_own_comment,
        k_part_created,
        k_approval_requested,
        k_sent,
        k_failed,
    ] {
        assert!(remaining_demoted.contains(&id), "missing kept row {id}");
    }

    // Deactivate user.
    let resp = common::send_request(
        &app,
        Method::PATCH,
        &format!("/api/v1/users/{deactivate_id}"),
        Some(json!({ "is_active": false })),
        Some(&admin_auth),
        None,
    )
    .await;
    let (st, _, body) = common::read_response_json(resp).await;
    assert_eq!(st, StatusCode::OK, "deactivate: {body}");

    let remaining_deact: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM notification_outbox WHERE recipient_user_id = $1")
            .bind(deactivate_id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(remaining_deact.len(), 2);
    assert!(remaining_deact.contains(&k_deact_sent));
    assert!(remaining_deact.contains(&k_deact_failed));

    let other_exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM notification_outbox WHERE id = $1)")
            .bind(k_other_user)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(other_exists, "other user's pending outbox row must remain");
}
