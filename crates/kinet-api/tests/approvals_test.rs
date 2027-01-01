//! Approval policies, steps, decisions, and the status gates they enforce.

mod common;

use axum::http::{Method, StatusCode};
use axum::Router;
use common::{call, upload};
use kinet_api::auth::Role;
use kinet_api::notifications::worker::is_outbox_recipient_eligible;
use kinet_api::tickets::archive_job::run_archive_sweep;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

struct Actor {
    id: Uuid,
    auth: String,
}

struct World {
    app: Router,
    pool: PgPool,
    admin: Actor,
    operator: Actor,
    colleague: Actor,
    manager: Actor,
    requester: Actor,
}

impl World {
    async fn new(pool: PgPool) -> Self {
        let (app, state) = common::test_app(pool.clone());
        let mut actors = Vec::new();
        for (name, role) in [
            ("admin", Role::Admin),
            ("operator", Role::Operator),
            ("colleague", Role::Operator),
            ("manager", Role::Requester),
            ("requester", Role::Requester),
        ] {
            let email = format!("{name}@example.com");
            let id =
                common::create_local_user(&pool, &email, name, "Password123!Password", role, true)
                    .await;
            actors.push(Actor {
                id,
                auth: common::bearer_for(&state, id, role),
            });
        }
        let [admin, operator, colleague, manager, requester] =
            <[_; 5]>::try_from(actors).ok().unwrap();
        Self {
            app,
            pool,
            admin,
            operator,
            colleague,
            manager,
            requester,
        }
    }

    async fn post(&self, uri: &str, body: Value, auth: &str) -> (StatusCode, Value) {
        call(&self.app, Method::POST, uri, Some(body), auth).await
    }

    /// Creates the usual CHG policy (submitted -> scheduled) with `changes` applied.
    async fn policy(&self, changes: Value) -> Uuid {
        let mut body = json!({
            "name": "CAB", "ticket_type": "change_request",
            "criteria": { "change_type": "normal" },
            "trigger_status": "submitted",
            "gated_statuses": ["scheduled", "in_progress", "completed"],
            "on_approved_status": "scheduled", "on_rejected_status": "draft",
            "quorum_mode": "any", "approver_user_ids": [self.manager.id],
        });
        body.as_object_mut()
            .unwrap()
            .extend(changes.as_object().unwrap().clone());
        let (status, policy) = self
            .post("/api/v1/approval-policies", body, &self.admin.auth)
            .await;
        assert_eq!(status, StatusCode::CREATED, "{policy}");
        policy["id"].as_str().unwrap().parse().unwrap()
    }

    async fn ticket(&self, ticket_type: &str, extra: Value) -> Uuid {
        let (id, status, body) = self.try_ticket(ticket_type, extra).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        id
    }

    async fn try_ticket(&self, ticket_type: &str, extra: Value) -> (Uuid, StatusCode, Value) {
        let id = Uuid::now_v7();
        let mut data = json!({
            "ticket_type": ticket_type, "title": "Upgrade database",
            "requester_id": self.requester.id,
        });
        data.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let op = json!({ "op": "PUT", "table": "tickets", "id": id, "data": data });
        let (status, body) = upload(&self.app, &self.operator.auth, op).await;
        (id, status, body)
    }

    async fn normal_change(&self) -> Uuid {
        self.ticket(
            "change_request",
            json!({ "details": { "change_type": "normal" } }),
        )
        .await
    }

    async fn patch(&self, id: Uuid, data: Value) -> (StatusCode, Value) {
        let version: i32 = sqlx::query_scalar("SELECT version FROM tickets WHERE id = $1")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .unwrap();
        let op = json!({
            "op": "PATCH", "table": "tickets", "id": id,
            "expected_version": version, "data": data
        });
        upload(&self.app, &self.operator.auth, op).await
    }

    async fn submit(&self, id: Uuid) {
        let (status, body) = self.patch(id, json!({ "status": "submitted" })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    async fn status(&self, id: Uuid) -> String {
        sqlx::query_scalar("SELECT status FROM tickets WHERE id = $1")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn steps(&self, id: Uuid) -> Vec<Value> {
        let uri = format!("/api/v1/tickets/{id}/approvals?s=created_at");
        let (status, page) = call(&self.app, Method::GET, &uri, None, &self.operator.auth).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        page["items"].as_array().unwrap().clone()
    }

    async fn step_statuses(&self, id: Uuid) -> Vec<String> {
        let steps = self.steps(id).await;
        steps
            .iter()
            .map(|s| s["status"].as_str().unwrap().to_string())
            .collect()
    }

    /// ID of the newest step.
    async fn last_step(&self, id: Uuid) -> String {
        let steps = self.steps(id).await;
        steps.last().unwrap()["id"].as_str().unwrap().to_string()
    }

    async fn vote(&self, step: &str, actor: &Actor, body: Value) -> (StatusCode, Value) {
        let portal = actor.id == self.manager.id || actor.id == self.requester.id;
        let prefix = if portal { "/api/v1/portal" } else { "/api/v1" };
        self.post(
            &format!("{prefix}/approvals/{step}/decide"),
            body,
            &actor.auth,
        )
        .await
    }

    async fn approve(&self, step: &str, actor: &Actor) {
        let (status, body) = self
            .vote(step, actor, json!({ "decision": "approve" }))
            .await;
        assert!(status.is_success(), "{status} {body}");
    }

    async fn reject(&self, step: &str, actor: &Actor) {
        let body = json!({ "decision": "reject", "comment": "Not now" });
        let (status, body) = self.vote(step, actor, body).await;
        assert!(status.is_success(), "{status} {body}");
    }

    async fn audit_actions(&self, id: Uuid) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT action FROM ticket_audit_logs WHERE ticket_id = $1 ORDER BY created_at, id",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    async fn notified(&self, kind: &str) -> Vec<Uuid> {
        sqlx::query_scalar(
            "SELECT user_id FROM notifications WHERE notification_type = $1 ORDER BY created_at, id",
        )
        .bind(kind)
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn a_change_waits_for_a_portal_approver_and_then_moves_by_itself(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({})).await;
    let id = w.normal_change().await;
    assert!(w.steps(id).await.is_empty());

    // Skipping the approval request is refused, and nothing changes.
    for target in ["scheduled", "in_progress"] {
        let (status, body) = w.patch(id, json!({ "status": target })).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert!(body["message"].as_str().unwrap().contains("Submitted"));
    }
    assert_eq!(w.status(id).await, "draft");

    w.submit(id).await;
    let step = w.last_step(id).await;
    assert_eq!(w.notified("approval_requested").await, [w.manager.id]);
    let (status, _) = w.patch(id, json!({ "status": "in_progress" })).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, page) = call(
        &w.app,
        Method::GET,
        "/api/v1/portal/approvals?q=actionable:eq:true",
        None,
        &w.manager.auth,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["total"], 1);
    let item = &page["items"][0];
    assert_eq!(item["ticket_title"], "Upgrade database");
    assert_eq!(item["ticket_status_label"], "Submitted");
    assert_eq!(item["requester_name"], "requester");
    // `change_type` is not requester-visible by default.
    assert_eq!(item["fields"], json!([]));

    w.approve(&step, &w.manager).await;
    assert_eq!(w.status(id).await, "scheduled");
    assert_eq!(w.step_statuses(id).await, ["approved"]);
    assert_eq!(w.notified("approval_decided").await, [w.operator.id]);
    assert_eq!(
        w.audit_actions(id).await,
        [
            "created",
            "status_changed",
            "approval_requested",
            "approval_approved",
            "status_changed"
        ]
    );
    // Moving on behind the same gate is free.
    let (status, body) = w.patch(id, json!({ "status": "in_progress" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[sqlx::test(migrations = "./migrations")]
async fn only_designated_approvers_vote_and_only_once(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({
        "quorum_mode": "all",
        "approver_user_ids": [w.manager.id, w.colleague.id],
    }))
    .await;
    let id = w.normal_change().await;
    w.submit(id).await;
    let step = w.last_step(id).await;

    for stranger in [&w.operator, &w.admin, &w.requester] {
        let (status, _) = w
            .vote(&step, stranger, json!({ "decision": "approve" }))
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    // Each approver uses the endpoint of their own workspace.
    let (status, _) = w
        .post(
            &format!("/api/v1/approvals/{step}/decide"),
            json!({ "decision": "approve" }),
            &w.manager.auth,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = w
        .vote(
            &step,
            &w.manager,
            json!({ "decision": "reject", "comment": "  " }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    w.approve(&step, &w.manager).await;
    let (status, _) = w
        .vote(&step, &w.manager, json!({ "decision": "approve" }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(w.status(id).await, "submitted");

    // A requester cannot read operator data or another approver's queue.
    let uri = format!("/api/v1/tickets/{id}/approvals");
    let (status, _) = call(&w.app, Method::GET, &uri, None, &w.manager.auth).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, page) = call(
        &w.app,
        Method::GET,
        "/api/v1/portal/approvals",
        None,
        &w.requester.auth,
    )
    .await;
    assert_eq!(page["total"], 0);

    w.approve(&step, &w.colleague).await;
    assert_eq!(w.status(id).await, "scheduled");
}

#[sqlx::test(migrations = "./migrations")]
async fn quorums_reject_once_they_cannot_be_reached(pool: PgPool) {
    let w = World::new(pool).await;
    let everyone = json!([w.manager.id, w.colleague.id, w.admin.id]);
    for (mode, count, votes, expected) in [
        ("any", 1, "ra", "approved"),
        ("any", 1, "rrr", "rejected"),
        ("all", 1, "aaa", "approved"),
        ("all", 1, "ar", "rejected"),
        ("min_count", 2, "ara", "approved"),
        ("min_count", 2, "arr", "rejected"),
    ] {
        let policy = w
            .policy(json!({
                "quorum_mode": mode, "required_count": count, "approver_user_ids": everyone,
            }))
            .await;
        let id = w.normal_change().await;
        w.submit(id).await;
        let step = w.last_step(id).await;
        for (vote, actor) in votes.chars().zip([&w.manager, &w.colleague, &w.admin]) {
            assert_eq!(w.step_statuses(id).await, ["pending"], "{mode} {votes}");
            match vote {
                'a' => w.approve(&step, actor).await,
                _ => w.reject(&step, actor).await,
            }
        }
        assert_eq!(w.step_statuses(id).await, [expected], "{mode} {votes}");
        let target = if expected == "approved" {
            "scheduled"
        } else {
            "draft"
        };
        assert_eq!(w.status(id).await, target, "{mode} {votes}");
        let uri = format!("/api/v1/approval-policies/{policy}");
        let (status, _) = w.delete(&uri).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn steps_run_in_order_and_the_last_one_moves_the_ticket(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({ "name": "Owner", "on_approved_status": "in_progress" }))
        .await;
    w.policy(json!({
        "name": "Board", "step_order": 2, "criteria": {},
        "approver_user_ids": [w.colleague.id],
    }))
    .await;
    let id = w.normal_change().await;
    w.submit(id).await;
    let steps = w.steps(id).await;
    let owner = steps[0]["id"].as_str().unwrap();
    let board = steps[1]["id"].as_str().unwrap();
    assert_eq!(w.notified("approval_requested").await, [w.manager.id]);

    let (status, _) = w
        .vote(board, &w.colleague, json!({ "decision": "approve" }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    w.approve(owner, &w.manager).await;
    assert_eq!(w.status(id).await, "submitted");
    assert_eq!(
        w.notified("approval_requested").await,
        [w.manager.id, w.colleague.id]
    );
    w.approve(board, &w.colleague).await;
    assert_eq!(w.status(id).await, "scheduled");
}

#[sqlx::test(migrations = "./migrations")]
async fn rejection_sends_the_change_back_and_resubmitting_starts_over(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({})).await;
    w.policy(json!({ "name": "Board", "step_order": 2 })).await;
    let id = w.normal_change().await;
    w.submit(id).await;
    let first = w.steps(id).await[0]["id"].as_str().unwrap().to_string();
    w.reject(&first, &w.manager).await;
    assert_eq!(w.status(id).await, "draft");
    assert_eq!(w.step_statuses(id).await, ["rejected", "cancelled"]);
    let (status, body) = w.patch(id, json!({ "status": "scheduled" })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    w.submit(id).await;
    assert_eq!(
        w.step_statuses(id).await,
        ["cancelled", "cancelled", "pending", "pending"]
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn a_status_changed_meanwhile_is_not_overwritten(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({})).await;
    let id = w.normal_change().await;
    w.submit(id).await;
    let step = w.last_step(id).await;
    let (status, _) = w.patch(id, json!({ "status": "draft" })).await;
    assert_eq!(status, StatusCode::OK);
    w.approve(&step, &w.manager).await;
    assert_eq!(w.status(id).await, "draft");
}

#[sqlx::test(migrations = "./migrations")]
async fn editing_an_approved_change_requires_approval_again(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({})).await;
    let id = w.normal_change().await;
    w.submit(id).await;
    w.approve(&w.last_step(id).await, &w.manager).await;
    let (status, _) = w.patch(id, json!({ "status": "in_progress" })).await;
    assert_eq!(status, StatusCode::OK);

    // Routing does not touch what was approved.
    let (status, _) = w
        .patch(
            id,
            json!({ "assignee_id": w.colleague.id, "priority": "high" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(w.status(id).await, "in_progress");

    for edit in [
        json!({ "title": "Upgrade every database" }),
        json!({ "description": "Different plan" }),
        json!({ "details": { "change_type": "normal", "rollback_plan": "None" } }),
        // A status sent along with the edit does not help.
        json!({ "title": "Upgrade nothing", "status": "completed" }),
    ] {
        let (status, body) = w.patch(id, edit.clone()).await;
        assert_eq!(status, StatusCode::OK, "{edit}: {body}");
        assert_eq!(w.status(id).await, "submitted", "{edit}");
        let steps = w.step_statuses(id).await;
        assert_eq!(steps.last().unwrap(), "pending", "{edit}");
        assert!(!steps.contains(&"approved".to_string()), "{edit}");
        w.approve(&w.last_step(id).await, &w.manager).await;
        assert_eq!(w.status(id).await, "scheduled");
    }

    // A draft stays a draft, but its old approval is void.
    let (status, _) = w.patch(id, json!({ "status": "draft" })).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = w.patch(id, json!({ "title": "Upgrade later" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(w.status(id).await, "draft");
    let (status, _) = w.patch(id, json!({ "status": "scheduled" })).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn an_edit_before_any_approval_keeps_the_request(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({})).await;
    let id = w.normal_change().await;
    w.submit(id).await;
    let (status, _) = w.patch(id, json!({ "title": "Better title" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(w.step_statuses(id).await, ["pending"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn changing_the_criteria_does_not_dodge_a_policy(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({})).await;

    // Leaving the criteria after submitting keeps the attached step.
    let id = w.normal_change().await;
    w.submit(id).await;
    let (status, _) = w
        .patch(id, json!({ "details": { "change_type": "standard" } }))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = w.patch(id, json!({ "status": "scheduled" })).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Entering the criteria behind the gate sends the change back.
    let id = w
        .ticket(
            "change_request",
            json!({ "status": "scheduled", "details": { "change_type": "standard" } }),
        )
        .await;
    let (status, body) = w
        .patch(id, json!({ "details": { "change_type": "normal" } }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(w.status(id).await, "submitted");
    assert_eq!(w.step_statuses(id).await, ["pending"]);

    // So does creating a ticket behind the gate.
    let (_, status, body) = w
        .try_ticket(
            "change_request",
            json!({ "status": "scheduled", "details": { "change_type": "normal" } }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

#[sqlx::test(migrations = "./migrations")]
async fn tickets_already_past_a_new_gate_are_not_stuck(pool: PgPool) {
    let w = World::new(pool).await;
    let id = w.normal_change().await;
    let (status, _) = w.patch(id, json!({ "status": "scheduled" })).await;
    assert_eq!(status, StatusCode::OK);
    w.policy(json!({})).await;
    let (status, body) = w
        .patch(id, json!({ "status": "in_progress", "title": "Same" }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(w.status(id).await, "in_progress");
}

#[sqlx::test(migrations = "./migrations")]
async fn portal_requests_are_gated_on_every_path(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({
        "ticket_type": "request", "criteria": { "request_category": "access" },
        "trigger_status": "new", "gated_statuses": ["in_progress", "fulfilled"],
        "on_approved_status": "in_progress", "on_rejected_status": "rejected",
    }))
    .await;
    let create = || async {
        let (status, ticket) = w
            .post(
                "/api/v1/portal/tickets",
                json!({
                    "ticket_type": "request", "title": "VPN access",
                    "details": { "request_category": "Access" },
                }),
                &w.requester.auth,
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{ticket}");
        ticket["id"].as_str().unwrap().parse::<Uuid>().unwrap()
    };

    // A requester's comment is kept but does not resume an unapproved request.
    let id = create().await;
    let (status, _) = w
        .patch(id, json!({ "status": "waiting_on_requester" }))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = w
        .post(
            &format!("/api/v1/portal/tickets/{id}/comments"),
            json!({ "body": "Here you go" }),
            &w.requester.auth,
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["ticket_status"], "waiting_on_requester");

    // Rejection closes the request; reopening it asks again instead of starting the work.
    let id = create().await;
    let (_, page) = call(
        &w.app,
        Method::GET,
        "/api/v1/portal/approvals",
        None,
        &w.manager.auth,
    )
    .await;
    assert_eq!(
        page["items"][0]["fields"],
        json!([{ "label": "Request Category", "value": "Access" }])
    );
    w.reject(&w.last_step(id).await, &w.manager).await;
    assert_eq!(w.status(id).await, "rejected");
    let closed: bool =
        sqlx::query_scalar("SELECT closed_at IS NOT NULL FROM tickets WHERE id = $1")
            .bind(id)
            .fetch_one(&w.pool)
            .await
            .unwrap();
    assert!(closed);
    let (status, body) = w
        .post(
            &format!("/api/v1/tickets/{id}/reopen"),
            json!({}),
            &w.operator.auth,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "new");
    assert_eq!(w.step_statuses(id).await, ["cancelled", "pending"]);
    w.approve(&w.last_step(id).await, &w.manager).await;
    assert_eq!(w.status(id).await, "in_progress");

    // The workbench reopens tickets that are not archived through sync upload.
    let id = create().await;
    w.reject(&w.last_step(id).await, &w.manager).await;
    let (status, body) = w.patch(id, json!({ "status": "in_progress" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(w.status(id).await, "new");

    // Cancelling the ticket withdraws the question.
    let id = create().await;
    let step = w.last_step(id).await;
    let (status, _) = w
        .post(
            &format!("/api/v1/portal/tickets/{id}/cancel"),
            json!({}),
            &w.requester.auth,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = w
        .vote(&step, &w.manager, json!({ "decision": "approve" }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn requesters_withdraw_new_requests_without_approval(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({
        "ticket_type": "request", "criteria": {}, "trigger_status": "new",
        "gated_statuses": ["in_progress", "cancelled"],
        "on_approved_status": "in_progress", "on_rejected_status": null,
    }))
    .await;
    let id = w.ticket("request", json!({})).await;

    // Operators need approval to cancel the request, its requester does not.
    let (status, _) = w.patch(id, json!({ "status": "cancelled" })).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let uri = format!("/api/v1/portal/tickets/{id}/cancel");
    let (status, body) = w.post(&uri, json!({}), &w.requester.auth).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "cancelled");
    assert_eq!(body["version"], 2);
    assert_eq!(body["closed_at"], body["updated_at"]);
    assert_eq!(w.step_statuses(id).await, ["cancelled"]);

    // Withdrawing is no approval: reopening asks for it, by endpoint and by sync upload.
    let reopen = format!("/api/v1/tickets/{id}/reopen");
    let (status, body) = w.post(&reopen, json!({}), &w.operator.auth).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "new");
    assert_eq!(w.step_statuses(id).await, ["cancelled", "pending"]);

    let (status, body) = w.post(&uri, json!({}), &w.requester.auth).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = w.patch(id, json!({ "status": "in_progress" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(w.status(id).await, "new");
    assert_eq!(
        w.step_statuses(id).await,
        ["cancelled", "cancelled", "pending"]
    );

    // Once approved, closing and reopening keeps the approval.
    w.approve(&w.last_step(id).await, &w.manager).await;
    assert_eq!(w.status(id).await, "in_progress");
    let (status, body) = w.patch(id, json!({ "status": "cancelled" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = w.post(&reopen, json!({}), &w.operator.auth).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "in_progress");
    assert_eq!(
        w.step_statuses(id).await,
        ["cancelled", "cancelled", "approved"]
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn requesters_may_approve_their_own_ticket_when_designated(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({ "approver_user_ids": [w.requester.id] }))
        .await;
    let id = w.normal_change().await;
    w.submit(id).await;
    w.approve(&w.last_step(id).await, &w.requester).await;
    assert_eq!(w.status(id).await, "scheduled");
}

#[sqlx::test(migrations = "./migrations")]
async fn operators_manage_ad_hoc_steps_and_admins_manage_policy_steps(pool: PgPool) {
    let w = World::new(pool).await;
    let id = w.normal_change().await;
    let uri = format!("/api/v1/tickets/{id}/approvals");
    let ad_hoc = json!({
        "title": "Owner sign-off", "approver_user_ids": [w.manager.id],
        "quorum_mode": "any", "gated_statuses": ["completed"],
    });
    for (field, value) in [
        ("title", json!(" ")),
        ("gated_statuses", json!([])),
        ("gated_statuses", json!(["draft"])),
        ("gated_statuses", json!(["nonsense"])),
        ("approver_user_ids", json!([])),
        ("approver_user_ids", json!([Uuid::now_v7()])),
        ("quorum_mode", json!("min_count")),
        ("step_order", json!(0)),
    ] {
        let mut bad = ad_hoc.clone();
        bad[field] = value;
        let (status, body) = w.post(&uri, bad, &w.operator.auth).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field}: {body}");
    }
    let (status, step) = w.post(&uri, ad_hoc.clone(), &w.operator.auth).await;
    assert_eq!(status, StatusCode::CREATED, "{step}");
    let (status, _) = w.patch(id, json!({ "status": "completed" })).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let cancel = format!("/api/v1/approvals/{}/cancel", step["id"].as_str().unwrap());
    let (status, _) = w.post(&cancel, json!({}), &w.operator.auth).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = w.post(&cancel, json!({}), &w.operator.auth).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = w.patch(id, json!({ "status": "completed" })).await;
    assert_eq!(status, StatusCode::OK);

    // An edit after the approval asks the same people again.
    let id = w.normal_change().await;
    let uri = format!("/api/v1/tickets/{id}/approvals");
    let (_, step) = w.post(&uri, ad_hoc, &w.operator.auth).await;
    w.approve(step["id"].as_str().unwrap(), &w.manager).await;
    let (status, _) = w.patch(id, json!({ "title": "Something else" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(w.step_statuses(id).await, ["cancelled", "pending"]);
    let copy = w.steps(id).await.pop().unwrap();
    assert_eq!(copy["decisions"][0]["approver_id"], json!(w.manager.id));

    // Policy steps.
    w.policy(json!({})).await;
    let id = w.normal_change().await;
    w.submit(id).await;
    let step = w.last_step(id).await;
    let cancel = format!("/api/v1/approvals/{step}/cancel");
    let approvers = format!("/api/v1/approvals/{step}/approvers");
    let replacement = json!({ "approver_user_ids": [w.colleague.id] });
    let (status, _) = w.post(&cancel, json!({}), &w.operator.auth).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &w.app,
        Method::PUT,
        &approvers,
        Some(replacement.clone()),
        &w.operator.auth,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = call(
        &w.app,
        Method::PUT,
        &approvers,
        Some(replacement),
        &w.admin.auth,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = w
        .vote(&step, &w.manager, json!({ "decision": "approve" }))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Cancelling a policy's step does not open its gate.
    let (status, _) = w.post(&cancel, json!({}), &w.admin.auth).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(w.status(id).await, "submitted");
    let (status, _) = w.patch(id, json!({ "status": "scheduled" })).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn admins_override_approval_of_emergency_changes_only(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({ "criteria": {} })).await;
    let normal = w.normal_change().await;
    let id = w
        .ticket(
            "change_request",
            json!({ "details": { "change_type": "emergency" } }),
        )
        .await;
    let reason = json!({ "reason": "Production is down" });
    let uri = |id: Uuid| format!("/api/v1/tickets/{id}/approvals/override");
    let (status, _) = w.post(&uri(id), reason.clone(), &w.operator.auth).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = w
        .post(&uri(id), json!({ "reason": " " }), &w.admin.auth)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = w.post(&uri(normal), reason.clone(), &w.admin.auth).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = w.post(&uri(id), reason, &w.admin.auth).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(w.step_statuses(id).await, ["overridden"]);
    assert!(w
        .audit_actions(id)
        .await
        .contains(&"approval_overridden".to_string()));
    // Neither submitting nor editing asks for approval again...
    w.submit(id).await;
    let (status, body) = w
        .patch(
            id,
            json!({ "status": "in_progress", "description": "Failing over" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(w.status(id).await, "in_progress");
    // ...until the change stops being an emergency.
    let (status, _) = w
        .patch(id, json!({ "details": { "change_type": "normal" } }))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(w.status(id).await, "submitted");
}

#[sqlx::test(migrations = "./migrations")]
async fn concurrent_votes_are_counted_once_each(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({
        "quorum_mode": "all",
        "approver_user_ids": [w.manager.id, w.colleague.id, w.admin.id],
    }))
    .await;
    let id = w.normal_change().await;
    w.submit(id).await;
    let step = w.last_step(id).await;
    let approve = || json!({ "decision": "approve" });
    let (a, b, c, again) = tokio::join!(
        w.vote(&step, &w.manager, approve()),
        w.vote(&step, &w.colleague, approve()),
        w.vote(&step, &w.admin, approve()),
        w.vote(&step, &w.admin, approve()),
    );
    assert!(a.0.is_success() && b.0.is_success());
    let mut admin_votes = [c.0, again.0];
    admin_votes.sort();
    assert_eq!(admin_votes, [StatusCode::OK, StatusCode::CONFLICT]);
    assert_eq!(w.status(id).await, "scheduled");
    let decided = w
        .audit_actions(id)
        .await
        .iter()
        .filter(|action| *action == "approval_approved")
        .count();
    assert_eq!(decided, 3);
}

#[sqlx::test(migrations = "./migrations")]
async fn policies_are_validated_listed_and_admin_only(pool: PgPool) {
    let w = World::new(pool).await;
    let valid = json!({
        "name": "CAB", "ticket_type": "change_request", "trigger_status": "submitted",
        "gated_statuses": ["scheduled"], "quorum_mode": "any",
        "approver_user_ids": [w.manager.id],
    });
    let uri = "/api/v1/approval-policies";
    let (status, _) = w.post(uri, valid.clone(), &w.operator.auth).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for (field, value) in [
        ("name", json!("")),
        ("ticket_type", json!("incident")),
        ("trigger_status", json!("closed")),
        ("gated_statuses", json!([])),
        ("gated_statuses", json!(["submitted"])),
        ("gated_statuses", json!(["draft"])),
        ("criteria", json!({ "nonsense": "x" })),
        ("criteria", json!({ "change_type": 1 })),
        ("on_approved_status", json!("submitted")),
        ("on_rejected_status", json!("scheduled")),
        ("on_rejected_status", json!("rejected")),
        ("quorum_mode", json!("min_count")),
        ("approver_user_ids", json!([])),
        ("approver_group_ids", json!([Uuid::now_v7()])),
    ] {
        let mut bad = valid.clone();
        bad[field] = value;
        let (status, body) = w.post(uri, bad, &w.admin.auth).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field}: {body}");
    }

    let (_, policy) = w.post(uri, valid.clone(), &w.admin.auth).await;
    let one = format!("{uri}/{}", policy["id"].as_str().unwrap());
    let mut changed = valid;
    changed["name"] = json!("Board");
    changed["is_active"] = json!(false);
    let (status, body) = call(&w.app, Method::PUT, &one, Some(changed), &w.admin.auth).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, page) = call(
        &w.app,
        Method::GET,
        &format!("{uri}?q=is_active:eq:false"),
        None,
        &w.admin.auth,
    )
    .await;
    assert_eq!(page["items"][0]["name"], "Board");
    assert_eq!(page["items"][0]["approver_user_ids"], json!([w.manager.id]));
    // An inactive policy gates nothing.
    let id = w.normal_change().await;
    let (status, _) = w.patch(id, json!({ "status": "scheduled" })).await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn groups_expand_to_active_members_and_steps_follow_the_archive(pool: PgPool) {
    let w = World::new(pool).await;
    let (_, group) = w
        .post(
            "/api/v1/user-groups",
            json!({ "name": "CAB", "slug": "cab" }),
            &w.admin.auth,
        )
        .await;
    let group = group["id"].as_str().unwrap().to_string();
    for member in [&w.operator, &w.colleague] {
        let uri = format!("/api/v1/user-groups/{group}/members/{}", member.id);
        let (status, _) = call(&w.app, Method::PUT, &uri, None, &w.admin.auth).await;
        assert_eq!(status, StatusCode::OK);
    }
    w.policy(json!({
        "quorum_mode": "all", "approver_user_ids": [w.colleague.id],
        "approver_group_ids": [group],
    }))
    .await;
    let id = w.normal_change().await;
    w.submit(id).await;
    let step = w.steps(id).await.remove(0);
    assert_eq!(step["required_count"], 2);
    assert_eq!(step["decisions"].as_array().unwrap().len(), 2);

    let archived = || async {
        sqlx::query_as::<_, (bool, bool)>(
            "SELECT bool_and(a.is_archived), bool_and(d.is_archived)
             FROM ticket_approvals a JOIN ticket_approval_decisions d ON d.approval_id = a.id",
        )
        .fetch_one(&w.pool)
        .await
        .unwrap()
    };
    let (status, _) = w.patch(id, json!({ "status": "cancelled" })).await;
    assert_eq!(status, StatusCode::OK);
    let stats = run_archive_sweep(&w.pool, 0).await.unwrap();
    assert_eq!(stats.archived_approvals, 1);
    assert_eq!(archived().await, (true, true));
    let (status, _) = w
        .post(
            &format!("/api/v1/tickets/{id}/reopen"),
            json!({}),
            &w.operator.auth,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(archived().await, (false, false));
}

#[sqlx::test(migrations = "./migrations")]
async fn requesters_get_approval_emails_for_tickets_they_cannot_open(pool: PgPool) {
    let w = World::new(pool).await;
    common::enable_smtp(&w.pool).await;
    w.policy(json!({})).await;
    let id = w.normal_change().await;
    w.submit(id).await;
    let recipients: Vec<Uuid> = sqlx::query_scalar(
        "SELECT recipient_user_id FROM notification_outbox
         WHERE notification_type = 'approval_requested'",
    )
    .fetch_all(&w.pool)
    .await
    .unwrap();
    assert_eq!(recipients, [w.manager.id]);

    let eligible = |user: Uuid, kind: &'static str, email: &'static str| {
        is_outbox_recipient_eligible(&w.pool, Some(user), Some(id), kind, email)
    };
    let manager = "manager@example.com";
    assert!(eligible(w.manager.id, "approval_requested", manager)
        .await
        .unwrap());
    assert!(!eligible(w.manager.id, "ticket_status_changed", manager)
        .await
        .unwrap());
    let other = "requester@example.com";
    assert!(!eligible(w.requester.id, "approval_requested", other)
        .await
        .unwrap());
    // A settled step needs no reminder.
    w.approve(&w.last_step(id).await, &w.manager).await;
    assert!(!eligible(w.manager.id, "approval_requested", manager)
        .await
        .unwrap());
}

impl World {
    async fn ok_patch(&self, id: Uuid, data: Value) {
        let (status, body) = self.patch(id, data.clone()).await;
        assert_eq!(status, StatusCode::OK, "{data}: {body}");
    }

    async fn reopen(&self, id: Uuid) {
        let uri = format!("/api/v1/tickets/{id}/reopen");
        let (status, body) = self.post(&uri, json!({}), &self.operator.auth).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    async fn ad_hoc(&self, id: Uuid, changes: Value) -> String {
        let mut body = json!({
            "title": "Security review", "approver_user_ids": [self.colleague.id],
            "quorum_mode": "any", "gated_statuses": ["in_progress"],
        });
        body.as_object_mut()
            .unwrap()
            .extend(changes.as_object().unwrap().clone());
        let uri = format!("/api/v1/tickets/{id}/approvals");
        let (status, step) = self.post(&uri, body, &self.operator.auth).await;
        assert_eq!(status, StatusCode::CREATED, "{step}");
        step["id"].as_str().unwrap().to_string()
    }

    async fn put(&self, uri: &str, body: Value) -> (StatusCode, Value) {
        call(&self.app, Method::PUT, uri, Some(body), &self.admin.auth).await
    }

    async fn delete(&self, uri: &str) -> (StatusCode, Value) {
        call(&self.app, Method::DELETE, uri, None, &self.admin.auth).await
    }

    /// Stored criteria of a policy.
    async fn criteria(&self, policy: Uuid) -> Value {
        sqlx::query_scalar("SELECT criteria FROM approval_policies WHERE id = $1")
            .bind(policy)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    /// URI of an option of a Change Request field.
    async fn option_uri(&self, field_key: &str, option_key: &str) -> String {
        let id: Uuid = sqlx::query_scalar(
            "SELECT o.id FROM ticket_field_options o
             JOIN ticket_field_definitions f ON f.id = o.field_definition_id
             WHERE f.scope = 'change_request' AND f.field_key = $1 AND o.option_key = $2",
        )
        .bind(field_key)
        .bind(option_key)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        format!("/api/v1/schema/options/{id}")
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn an_edit_of_a_closed_ticket_voids_the_approval_on_reopening(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({})).await;
    let approved = || async {
        let id = w.normal_change().await;
        w.submit(id).await;
        w.approve(&w.last_step(id).await, &w.manager).await;
        id
    };

    // Closing and reopening alone keeps the approval.
    let id = approved().await;
    w.ok_patch(id, json!({ "status": "cancelled" })).await;
    w.ok_patch(id, json!({ "status": "scheduled" })).await;
    assert_eq!(w.step_statuses(id).await, ["approved"]);

    // Edited while closed, along with closing, or along with reopening.
    for (closing, edit, reopening) in [
        (
            json!({ "status": "closed" }),
            Some(json!({ "description": "Drop all tables" })),
            json!({ "status": "scheduled" }),
        ),
        (
            json!({ "status": "closed", "title": "Drop all tables" }),
            None,
            json!({ "status": "scheduled" }),
        ),
        (
            json!({ "status": "closed" }),
            None,
            json!({ "status": "scheduled", "title": "Drop all tables" }),
        ),
    ] {
        let id = approved().await;
        w.ok_patch(id, closing).await;
        if let Some(edit) = edit {
            w.ok_patch(id, edit).await;
        }
        // The closed ticket still shows that it was approved.
        assert_eq!(w.step_statuses(id).await, ["approved"]);
        w.ok_patch(id, reopening.clone()).await;
        assert_eq!(w.status(id).await, "submitted", "{reopening}");
        assert_eq!(w.step_statuses(id).await, ["cancelled", "pending"]);
    }

    // The same through the reopen endpoint, whatever status it leads to.
    let id = approved().await;
    w.ok_patch(
        id,
        json!({ "status": "closed", "title": "Drop all tables" }),
    )
    .await;
    w.reopen(id).await;
    assert_eq!(w.step_statuses(id).await[0], "cancelled");
    let (status, _) = w.patch(id, json!({ "status": "scheduled" })).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "./migrations")]
async fn an_edit_goes_back_to_the_first_of_several_stages(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({ "gated_statuses": ["scheduled"], "on_approved_status": null }))
        .await;
    w.policy(json!({
        "name": "Go-live", "trigger_status": "scheduled", "gated_statuses": ["in_progress"],
        "on_approved_status": null, "on_rejected_status": null,
    }))
    .await;
    let id = w.normal_change().await;
    w.submit(id).await;
    w.approve(&w.last_step(id).await, &w.manager).await;
    w.ok_patch(id, json!({ "status": "scheduled" })).await;
    w.approve(&w.last_step(id).await, &w.manager).await;
    w.ok_patch(id, json!({ "status": "in_progress" })).await;

    w.ok_patch(id, json!({ "title": "Something else" })).await;
    assert_eq!(w.status(id).await, "submitted");
    let steps = w.steps(id).await;
    let pending: Vec<_> = steps.iter().filter(|s| s["status"] == "pending").collect();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["title"], "CAB");
}

#[sqlx::test(migrations = "./migrations")]
async fn an_edit_in_the_request_status_can_make_a_policy_apply(pool: PgPool) {
    let w = World::new(pool).await;
    let id = w.ticket("request", json!({})).await;
    w.policy(json!({
        "ticket_type": "request", "criteria": { "request_category": "access" },
        "trigger_status": "new", "gated_statuses": ["in_progress", "fulfilled"],
        "on_approved_status": "in_progress", "on_rejected_status": "rejected",
    }))
    .await;
    w.ok_patch(id, json!({ "title": "VPN" })).await;
    assert!(w.steps(id).await.is_empty());
    w.ok_patch(id, json!({ "details": { "request_category": "access" } }))
        .await;
    assert_eq!(w.step_statuses(id).await, ["pending"]);
    assert_eq!(w.notified("approval_requested").await, [w.manager.id]);
    w.approve(&w.last_step(id).await, &w.manager).await;
    assert_eq!(w.status(id).await, "in_progress");
}

#[sqlx::test(migrations = "./migrations")]
async fn ad_hoc_steps_survive_rejection_and_closing(pool: PgPool) {
    let w = World::new(pool).await;
    w.policy(json!({})).await;
    let id = w.normal_change().await;
    w.submit(id).await;
    let cab = w.last_step(id).await;
    let review = w.ad_hoc(id, json!({})).await;
    w.reject(&cab, &w.manager).await;
    assert_eq!(w.step_statuses(id).await, ["rejected", "pending"]);
    w.submit(id).await;
    w.approve(&w.last_step(id).await, &w.manager).await;
    let (status, _) = w.patch(id, json!({ "status": "in_progress" })).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Nobody can vote while the ticket is closed, and the step still blocks afterwards.
    w.ok_patch(id, json!({ "status": "cancelled" })).await;
    let approve = json!({ "decision": "approve" });
    let (status, _) = w.vote(&review, &w.colleague, approve).await;
    assert_eq!(status, StatusCode::CONFLICT);
    w.ok_patch(id, json!({ "status": "scheduled" })).await;
    let (status, _) = w.patch(id, json!({ "status": "in_progress" })).await;
    assert_eq!(status, StatusCode::CONFLICT);
    w.approve(&review, &w.colleague).await;
    w.ok_patch(id, json!({ "status": "in_progress" })).await;

    // Portal approvers are not asked about closed tickets either.
    let id = w.ticket("request", json!({})).await;
    w.ad_hoc(id, json!({ "approver_user_ids": [w.manager.id] }))
        .await;
    let waiting = || async {
        let uri = "/api/v1/portal/approvals?q=actionable:eq:true";
        let (_, page) = call(&w.app, Method::GET, uri, None, &w.manager.auth).await;
        page["total"].clone()
    };
    assert_eq!(waiting().await, 1);
    w.ok_patch(id, json!({ "status": "cancelled" })).await;
    assert_eq!(waiting().await, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn policies_can_be_deactivated_and_ignore_inactive_groups(pool: PgPool) {
    let w = World::new(pool).await;
    let group = json!({ "name": "Old CAB", "slug": "old-cab" });
    let (_, group) = w.post("/api/v1/user-groups", group, &w.admin.auth).await;
    let group = group["id"].as_str().unwrap().to_string();
    let member = format!("/api/v1/user-groups/{group}/members/{}", w.colleague.id);
    let (status, _) = w.put(&member, json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let id = w
        .policy(json!({ "approver_group_ids": [group], "approver_user_ids": [w.manager.id] }))
        .await;
    sqlx::query("UPDATE user_groups SET is_active = FALSE")
        .execute(&w.pool)
        .await
        .unwrap();

    let ticket = w.normal_change().await;
    w.submit(ticket).await;
    let step = w.steps(ticket).await.remove(0);
    let decisions = step["decisions"].as_array().unwrap();
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0]["approver_id"], json!(w.manager.id));

    let uri = format!("/api/v1/approval-policies/{id}");
    let mut body = json!({
        "name": "CAB", "ticket_type": "change_request", "trigger_status": "submitted",
        "gated_statuses": ["scheduled"], "quorum_mode": "any",
        "approver_group_ids": [group],
    });
    let (status, _) = w.put(&uri, body.clone()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    body["is_active"] = json!(false);
    let (status, saved) = w.put(&uri, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    // Unknown approvers stay invalid.
    body["approver_group_ids"] = json!([Uuid::now_v7()]);
    let (status, _) = w.put(&uri, body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = "./migrations")]
async fn statuses_an_active_policy_uses_cannot_be_taken_away(pool: PgPool) {
    let w = World::new(pool).await;
    let policy = w.policy(json!({})).await;
    let submitted = w.option_uri("status", "submitted").await;
    let scheduled = w.option_uri("status", "scheduled").await;
    let change = |uri: String, body: Value| {
        let (app, auth) = (w.app.clone(), w.admin.auth.clone());
        async move { call(&app, Method::PATCH, &uri, Some(body), &auth).await }
    };
    for (uri, body) in [
        (&submitted, json!({ "is_active": false })),
        (&submitted, json!({ "is_closed": true })),
        (&scheduled, json!({ "is_active": false })),
        (&scheduled, json!({ "is_initial": true })),
    ] {
        let (status, reply) = change(uri.clone(), body.clone()).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}: {reply}");
        assert!(reply["message"].as_str().unwrap().contains("CAB"));
    }
    let (status, _) = w.delete(&submitted).await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Other edits are fine, and so is everything once the policy is gone.
    let (status, reply) = change(submitted.clone(), json!({ "label": "Sent" })).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let uri = format!("/api/v1/approval-policies/{policy}");
    let (status, _) = w.delete(&uri).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, reply) = change(submitted, json!({ "is_active": false })).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
}

#[sqlx::test(migrations = "./migrations")]
async fn criteria_of_an_active_policy_cannot_be_deleted(pool: PgPool) {
    let w = World::new(pool).await;
    // The option is found regardless of case and surrounding spaces, and saved as its key.
    let criteria = json!({ "change_type": " Normal " });
    let policy = w.policy(json!({ "criteria": criteria })).await;
    assert_eq!(w.criteria(policy).await, json!({ "change_type": "normal" }));
    let field: Uuid = sqlx::query_scalar(
        "SELECT id FROM ticket_field_definitions
         WHERE scope = 'change_request' AND field_key = 'change_type'",
    )
    .fetch_one(&w.pool)
    .await
    .unwrap();
    let normal = w.option_uri("change_type", "normal").await;
    let standard = w.option_uri("change_type", "standard").await;
    let field = format!("/api/v1/schema/fields/{field}");

    for uri in [&normal, &field] {
        let (status, reply) = w.delete(uri).await;
        assert_eq!(status, StatusCode::CONFLICT, "{uri}: {reply}");
        assert!(reply["message"].as_str().unwrap().contains("CAB"));
    }
    // Options that no policy names can go, and deactivating stays allowed.
    let (status, reply) = w.delete(&standard).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{reply}");
    let body = Some(json!({ "is_active": false }));
    let (status, reply) = call(&w.app, Method::PATCH, &normal, body, &w.admin.auth).await;
    assert_eq!(status, StatusCode::OK, "{reply}");

    // An inactive policy does not hold the option, but cannot be activated without it.
    let uri = format!("/api/v1/approval-policies/{policy}");
    let mut body = json!({
        "name": "CAB", "ticket_type": "change_request", "criteria": criteria,
        "trigger_status": "submitted", "gated_statuses": ["scheduled"],
        "quorum_mode": "any", "approver_user_ids": [w.manager.id],
    });
    // A deactivated option is still a valid criterion.
    let (status, reply) = w.put(&uri, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    body["is_active"] = json!(false);
    let (status, reply) = w.put(&uri, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let (status, reply) = w.delete(&normal).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{reply}");
    body["is_active"] = json!(true);
    let (status, reply) = w.put(&uri, body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{reply}");
    let (status, reply) = w.delete(&field).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{reply}");
}

#[sqlx::test(migrations = "./migrations")]
async fn the_migration_turns_saved_select_criteria_into_option_keys(pool: PgPool) {
    let w = World::new(pool).await;
    let policy = w.policy(json!({})).await;
    let unconditional = w.policy(json!({ "name": "All", "criteria": {} })).await;
    // As older versions saved them. Free text stays as it was entered.
    sqlx::query("UPDATE approval_policies SET criteria = $2 WHERE id = $1")
        .bind(policy)
        .bind(json!({ "change_type": " Normal\t", "rollback_plan": " Restore Backup " }))
        .execute(&w.pool)
        .await
        .unwrap();

    sqlx::raw_sql(include_str!(
        "../migrations/0027_canonical_policy_criteria.sql"
    ))
    .execute(&w.pool)
    .await
    .unwrap();

    assert_eq!(
        w.criteria(policy).await,
        json!({ "change_type": "normal", "rollback_plan": " Restore Backup " })
    );
    assert_eq!(w.criteria(unconditional).await, json!({}));
}

#[sqlx::test(migrations = "./migrations")]
async fn a_demoted_approver_keeps_the_queued_request(pool: PgPool) {
    let w = World::new(pool).await;
    common::enable_smtp(&w.pool).await;
    w.policy(json!({ "approver_user_ids": [w.colleague.id] }))
        .await;
    let id = w.normal_change().await;
    w.submit(id).await;
    let uri = format!("/api/v1/users/{}", w.colleague.id);
    let body = json!({ "role": "requester" });
    let (status, reply) = call(&w.app, Method::PATCH, &uri, Some(body), &w.admin.auth).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let queued: Vec<String> = sqlx::query_scalar(
        "SELECT notification_type FROM notification_outbox WHERE recipient_user_id = $1",
    )
    .bind(w.colleague.id)
    .fetch_all(&w.pool)
    .await
    .unwrap();
    assert_eq!(queued, ["approval_requested"]);
}

/// Nobody can sign in as a service account, so a step it had to approve would block the ticket.
#[sqlx::test(migrations = "./migrations")]
async fn service_accounts_cannot_be_approvers(pool: PgPool) {
    let w = World::new(pool).await;
    let body = json!({ "name": "bot", "scopes": ["tickets:write"] });
    let (status, key) = w.post("/api/v1/api-keys", body, &w.admin.auth).await;
    assert_eq!(status, StatusCode::CREATED, "{key}");
    let service = &key["api_key"]["service_user_id"];

    let id = w.normal_change().await;
    let ad_hoc = json!({
        "title": "Sign-off", "approver_user_ids": [service],
        "quorum_mode": "any", "gated_statuses": ["completed"],
    });
    let uri = format!("/api/v1/tickets/{id}/approvals");
    let (status, body) = w.post(&uri, ad_hoc, &w.operator.auth).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // A policy that names one anyway does not ask it.
    let policy = w
        .policy(json!({ "approver_user_ids": [w.manager.id, w.colleague.id] }))
        .await;
    sqlx::query(
        "UPDATE approval_policy_approvers SET user_id = $1 WHERE policy_id = $2 AND user_id = $3",
    )
    .bind(service.as_str().unwrap().parse::<Uuid>().unwrap())
    .bind(policy)
    .bind(w.colleague.id)
    .execute(&w.pool)
    .await
    .unwrap();
    w.submit(id).await;
    let asked: Vec<Uuid> = sqlx::query_scalar("SELECT approver_id FROM ticket_approval_decisions")
        .fetch_all(&w.pool)
        .await
        .unwrap();
    assert_eq!(asked, [w.manager.id]);
}
