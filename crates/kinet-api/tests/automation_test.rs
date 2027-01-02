//! Automation rules: triggers, conditions, actions, loop prevention, and their admin API.

mod common;

use axum::http::{Method, StatusCode};
use axum::Router;
use common::{call, upload};
use kinet_api::auth::{Role, DEFAULT_TENANT_ID};
use kinet_api::automation::{process_pending, run_idle_rules};
use kinet_api::retention::run_retention_sweep;
use kinet_api::AppState;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

const RULES: &str = "/api/v1/automation-rules";

struct Actor {
    id: Uuid,
    auth: String,
}

struct World {
    app: Router,
    state: AppState,
    pool: PgPool,
    admin: Actor,
    operator: Actor,
    requester: Actor,
}

impl World {
    async fn new(pool: PgPool) -> Self {
        let (app, state) = common::test_app(pool.clone());
        let mut actors = Vec::new();
        for role in [Role::Admin, Role::Operator, Role::Requester] {
            let email = format!("{role}@example.com");
            let name = role.as_str();
            let id =
                common::create_local_user(&pool, &email, name, "Password123!Password", role, true)
                    .await;
            actors.push(Actor {
                id,
                auth: common::bearer_for(&state, id, role),
            });
        }
        let [admin, operator, requester] = <[_; 3]>::try_from(actors).ok().unwrap();
        Self {
            app,
            state,
            pool,
            admin,
            operator,
            requester,
        }
    }

    async fn admin_call(&self, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
        let body = (!body.is_null()).then_some(body);
        call(&self.app, method, uri, body, &self.admin.auth).await
    }

    async fn rule(&self, trigger: &str, conditions: Value, actions: Value) -> Uuid {
        self.create_rule(rule_body(trigger, conditions, actions))
            .await
    }

    async fn create_rule(&self, body: Value) -> Uuid {
        let (status, rule) = self.admin_call(Method::POST, RULES, body).await;
        assert_eq!(status, StatusCode::CREATED, "{rule}");
        rule["id"].as_str().unwrap().parse().unwrap()
    }

    async fn ticket(&self, ticket_type: &str, extra: Value) -> Uuid {
        let id = Uuid::now_v7();
        let mut data = json!({
            "ticket_type": ticket_type, "title": "VPN is down",
            "requester_id": self.requester.id,
        });
        data.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        self.upload(json!({ "op": "PUT", "table": "tickets", "id": id, "data": data }))
            .await;
        id
    }

    async fn upload(&self, op: Value) {
        let (status, body) = upload(&self.app, &self.operator.auth, op).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    async fn patch(&self, id: Uuid, data: Value) {
        let version: i32 = self.field(id, "version").await;
        self.upload(json!({
            "op": "PATCH", "table": "tickets", "id": id,
            "expected_version": version, "data": data
        }))
        .await;
    }

    async fn comment(&self, ticket: Uuid, visibility: &str, body: &str) {
        self.upload(json!({
            "op": "PUT", "table": "ticket_comments", "id": Uuid::now_v7(),
            "data": { "ticket_id": ticket, "visibility": visibility, "body": body }
        }))
        .await;
    }

    async fn run(&self) -> usize {
        process_pending(&self.pool, &self.state.config)
            .await
            .unwrap()
    }

    async fn run_idle(&self) -> usize {
        run_idle_rules(&self.pool, &self.state.config)
            .await
            .unwrap()
    }

    async fn idle_rule(&self, hours: i32, conditions: Value, actions: Value) -> Uuid {
        let mut body = rule_body("status_idle", conditions, actions);
        body["idle_hours"] = json!(hours);
        self.create_rule(body).await
    }

    /// Pretends that everything about the ticket happened `hours` earlier.
    async fn age(&self, ticket: Uuid, hours: i32) {
        for (table, column, key) in [
            ("tickets", "created_at", "id"),
            ("ticket_audit_logs", "created_at", "ticket_id"),
            ("ticket_comments", "created_at", "ticket_id"),
            ("automation_idle_runs", "ran_at", "ticket_id"),
        ] {
            sqlx::query(&format!(
                "UPDATE {table} SET {column} = {column} - make_interval(hours => $2)
                 WHERE {key} = $1"
            ))
            .bind(ticket)
            .bind(hours)
            .execute(&self.pool)
            .await
            .unwrap();
        }
    }

    async fn portal_reply(&self, ticket: Uuid, body: &str) {
        let uri = format!("/api/v1/portal/tickets/{ticket}/comments");
        let body = Some(json!({ "body": body }));
        let (status, _) = call(&self.app, Method::POST, &uri, body, &self.requester.auth).await;
        assert_eq!(status, StatusCode::CREATED);
    }

    async fn link(&self, source: Uuid, target: Uuid, link_type: &str) {
        self.upload(json!({
            "op": "PUT", "table": "ticket_links", "id": Uuid::now_v7(),
            "data": {
                "source_ticket_id": source, "target_ticket_id": target, "link_type": link_type
            }
        }))
        .await;
    }

    async fn field<T>(&self, id: Uuid, column: &str) -> T
    where
        T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
    {
        sqlx::query_scalar(&format!("SELECT {column} FROM tickets WHERE id = $1"))
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    /// `(visibility, body, author name)` of the ticket's comments.
    async fn comments(&self, id: Uuid) -> Vec<(String, String, String)> {
        sqlx::query_as(
            "SELECT c.visibility, c.body, u.display_name
             FROM ticket_comments c JOIN users u ON u.id = c.author_id
             WHERE c.ticket_id = $1 ORDER BY c.created_at, c.id",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    /// `(rule, status, error)` of all executions, oldest first.
    async fn executions(&self) -> Vec<(Uuid, String, Option<String>)> {
        sqlx::query_as(
            "SELECT rule_id, status, error_message FROM automation_executions ORDER BY id",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    async fn statuses(&self) -> Vec<String> {
        let executions = self.executions().await;
        executions
            .into_iter()
            .map(|(_, status, _)| status)
            .collect()
    }

    async fn queued(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM automation_events")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

fn rule_body(trigger: &str, conditions: Value, actions: Value) -> Value {
    json!({
        "name": format!("On {trigger}"), "enabled": true, "trigger_type": trigger,
        "conditions": conditions, "actions": actions,
    })
}

fn when(field: &str, op: &str, values: Value) -> Value {
    json!({ "field": field, "op": op, "values": values })
}

fn set(field: &str, value: Value) -> Value {
    json!({ "type": "set_field", "field": field, "value": value })
}

fn note(body: &str) -> Value {
    json!({ "type": "add_comment", "visibility": "internal", "body": body })
}

#[sqlx::test(migrations = "./migrations")]
async fn a_new_ticket_is_assigned_and_commented_by_the_automation_account(pool: PgPool) {
    let w = World::new(pool).await;
    let rule = w
        .rule(
            "ticket_created",
            json!([
                when("ticket_type", "is", json!(["incident"])),
                when("title", "contains", json!(["vpn"])),
            ]),
            json!([
                set("assignee_id", json!(w.operator.id)),
                set("priority", json!("urgent")),
                set("details.severity", json!("sev1")),
                note("Routed to the network team."),
            ]),
        )
        .await;
    let vpn = w.ticket("incident", json!({})).await;
    let other = w.ticket("incident", json!({ "title": "Printer" })).await;
    assert_eq!(w.field::<Option<Uuid>>(vpn, "assignee_id").await, None);

    // Two new tickets. No rule reacts to the edit and the comment of the rule.
    assert_eq!(w.run().await, 2);

    assert_eq!(
        w.field::<Option<Uuid>>(vpn, "assignee_id").await,
        Some(w.operator.id)
    );
    assert_eq!(w.field::<String>(vpn, "priority").await, "urgent");
    let details: Value = w.field(vpn, "details").await;
    assert_eq!(details["severity"], "sev1");
    assert_eq!(
        w.field::<i32>(vpn, "version").await,
        2,
        "field changes of a rule are one edit"
    );
    assert_eq!(
        w.comments(vpn).await,
        [(
            "internal".to_string(),
            "Routed to the network team.".to_string(),
            "Automation".to_string()
        )]
    );
    assert_eq!(w.field::<i32>(other, "version").await, 1);
    // The rule that did not match leaves no trace.
    assert_eq!(w.executions().await, [(rule, "matched".to_string(), None)]);

    // The history names the rule.
    let uri = format!("/api/v1/tickets/{vpn}/audit-logs?s=created_at");
    let (_, history) = call(&w.app, Method::GET, &uri, None, &w.operator.auth).await;
    let entries = history["items"].as_array().unwrap();
    assert_eq!(entries.len(), 3, "{history}");
    assert_eq!(entries[0]["automation_rule_name"], Value::Null);
    for entry in &entries[1..] {
        assert_eq!(entry["automation_rule_id"], json!(rule));
        assert_eq!(entry["automation_rule_name"], "On ticket_created");
        assert_eq!(entry["actor_display_name"], "Automation");
    }

    // The name outlives the rule.
    let (status, _) = w
        .admin_call(Method::DELETE, &format!("{RULES}/{rule}"), Value::Null)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, history) = call(&w.app, Method::GET, &uri, None, &w.operator.auth).await;
    assert_eq!(history["items"][1]["automation_rule_id"], Value::Null);
    assert_eq!(
        history["items"][1]["automation_rule_name"],
        "On ticket_created"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comments_by_automation_are_recognizable(pool: PgPool) {
    let w = World::new(pool).await;
    w.rule("ticket_created", json!([]), json!([note("Hi")]))
        .await;
    let ticket = w.ticket("incident", json!({})).await;
    w.comment(ticket, "internal", "By hand").await;
    w.run().await;

    let uri = format!("/api/v1/tickets/{ticket}/comments?s=-created_at");
    let (_, comments) = call(&w.app, Method::GET, &uri, None, &w.operator.auth).await;
    assert_eq!(comments["items"][0]["author_is_automation"], true);
    assert_eq!(comments["items"][1]["author_is_automation"], false);
    let ids = json!({ "ids": [comments["items"][0]["author_id"], w.operator.id] });
    let uri = "/api/v1/users/resolve-names";
    let (_, users) = call(&w.app, Method::POST, uri, Some(ids), &w.operator.auth).await;
    for user in users.as_array().unwrap() {
        assert_eq!(
            user["is_automation"],
            json!(user["display_name"] == "Automation"),
            "{user}"
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn every_trigger_fires_for_its_own_changes_only(pool: PgPool) {
    let w = World::new(pool).await;
    for trigger in [
        "ticket_created",
        "ticket_updated",
        "status_changed",
        "comment_added",
        "link_added",
    ] {
        w.rule(
            trigger,
            json!([when("title", "contains", json!(["vpn"]))]),
            json!([set("details.affected_service", json!(trigger))]),
        )
        .await;
    }
    let fired = || async {
        w.run().await;
        let rows: Vec<String> = sqlx::query_scalar(
            "WITH gone AS (DELETE FROM automation_executions RETURNING *)
             SELECT trigger_event FROM gone WHERE status = 'matched' ORDER BY id",
        )
        .fetch_all(&w.pool)
        .await
        .unwrap();
        // Changes by the rules themselves are `ticket_updated` events, too.
        rows
    };
    let ticket = w.ticket("incident", json!({})).await;
    assert_eq!(fired().await, ["ticket_created", "ticket_updated"]);
    w.patch(ticket, json!({ "priority": "low" })).await;
    assert_eq!(
        fired().await,
        Vec::<String>::new(),
        "the value is set already"
    );
    w.patch(ticket, json!({ "status": "in_progress" })).await;
    assert_eq!(fired().await, ["status_changed", "ticket_updated"]);
    w.comment(ticket, "internal", "Looking").await;
    assert_eq!(fired().await, ["comment_added", "ticket_updated"]);
    let other = w.ticket("problem", json!({ "title": "Root cause" })).await;
    w.run().await;
    w.upload(json!({
        "op": "PUT", "table": "ticket_links", "id": Uuid::now_v7(),
        "data": { "source_ticket_id": ticket, "target_ticket_id": other, "link_type": "caused_by" }
    }))
    .await;
    assert_eq!(fired().await, ["link_added", "ticket_updated"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn requester_replies_in_the_portal_trigger_rules(pool: PgPool) {
    let w = World::new(pool).await;
    w.rule(
        "comment_added",
        json!([
            when("comment_author", "is", json!(["requester"])),
            when("comment_visibility", "is", json!(["public"])),
            when("status", "is", json!(["answered"])),
        ]),
        json!([set("status", json!("in_progress"))]),
    )
    .await;
    let ticket = w.ticket("inquiry", json!({ "status": "answered" })).await;
    w.comment(ticket, "public", "Does this help?").await;
    w.run().await;
    assert_eq!(w.field::<String>(ticket, "status").await, "answered");

    let uri = format!("/api/v1/portal/tickets/{ticket}/comments");
    let body = json!({ "body": "No, still broken" });
    let (status, _) = call(&w.app, Method::POST, &uri, Some(body), &w.requester.auth).await;
    assert_eq!(status, StatusCode::CREATED);
    w.run().await;
    assert_eq!(w.field::<String>(ticket, "status").await, "in_progress");
}

#[sqlx::test(migrations = "./migrations")]
async fn conditions_look_at_every_kind_of_field(pool: PgPool) {
    let w = World::new(pool).await;
    let ticket = w
        .ticket(
            "incident",
            json!({
                "title": "VPN is down", "description": "Error 809",
                "requester_id": null, "requester_email": "jo@Partner.example",
                "assignee_id": w.operator.id, "priority": "high",
                "details": { "severity": "sev2", "affected_service": "Remote access" },
            }),
        )
        .await;
    let key: String = w.field(ticket, "ticket_key").await;
    for (condition, expected) in [
        (
            when("ticket_type", "is", json!(["incident", "problem"])),
            true,
        ),
        (when("ticket_type", "is_not", json!(["incident"])), false),
        (when("status", "is", json!(["new"])), true),
        (when("priority", "is", json!(["low", "high"])), true),
        (when("priority", "is_not", json!(["low", "high"])), false),
        (when("assignee_id", "is", json!([w.operator.id])), true),
        (when("assignee_id", "is_empty", json!([])), false),
        (when("assignee_id", "is_not_empty", json!([])), true),
        (when("assignee_group_id", "is_empty", json!([])), true),
        (
            when("requester_email_domain", "is", json!(["partner.example"])),
            true,
        ),
        (
            when("requester_email_domain", "is", json!(["example"])),
            false,
        ),
        (when("title", "is", json!(["vpn is down"])), true),
        (when("title", "contains", json!(["wifi", "VPN"])), true),
        (when("description", "contains", json!(["810"])), false),
        (when("details.severity", "is", json!(["sev2"])), true),
        (when("details.severity", "is_not", json!(["sev2"])), false),
        (
            when("details.affected_service", "contains", json!(["remote"])),
            true,
        ),
        (when("details.detected_at", "is_empty", json!([])), true),
    ] {
        let body = json!({
            "ticket_key": key,
            "rule": rule_body("ticket_updated", json!([condition]), json!([note("x")])),
        });
        let (status, result) = w
            .admin_call(Method::POST, &format!("{RULES}/dry-run"), body)
            .await;
        assert_eq!(status, StatusCode::OK, "{condition} {result}");
        assert_eq!(result["status"].is_null(), !expected, "{condition}");
        assert_eq!(result["conditions"], json!([expected]), "{condition}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn rules_run_in_order_and_see_the_changes_of_the_ones_before(pool: PgPool) {
    let w = World::new(pool).await;
    let second = w
        .rule(
            "ticket_created",
            json!([when("priority", "is", json!(["urgent"]))]),
            json!([note("Escalated")]),
        )
        .await;
    let first = w
        .rule(
            "ticket_created",
            json!([]),
            json!([set("priority", json!("urgent"))]),
        )
        .await;
    w.ticket("incident", json!({})).await;
    w.run().await;
    assert_eq!(w.executions().await.len(), 1);

    let body = json!({ "ids": [first, second] });
    let (status, _) = w
        .admin_call(Method::POST, &format!("{RULES}/reorder"), body)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let ticket = w.ticket("incident", json!({})).await;
    w.run().await;
    assert_eq!(w.comments(ticket).await.len(), 1);

    for ids in [
        json!([first]),
        json!([first, first]),
        json!([first, Uuid::now_v7()]),
    ] {
        let (status, _) = w
            .admin_call(
                Method::POST,
                &format!("{RULES}/reorder"),
                json!({ "ids": ids }),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{ids}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn rules_that_set_each_other_off_stop(pool: PgPool) {
    let w = World::new(pool).await;
    for (from, to) in [("low", "high"), ("high", "low")] {
        w.rule(
            "ticket_updated",
            json!([when("priority", "is", json!([from]))]),
            json!([set("priority", json!(to))]),
        )
        .await;
    }
    let ticket = w.ticket("incident", json!({})).await;
    w.patch(ticket, json!({ "priority": "low" })).await;
    w.run().await;
    assert_eq!(w.queued().await, 0);
    // low -> high -> low, and the first rule does not run again.
    assert_eq!(w.field::<String>(ticket, "priority").await, "low");
    let statuses = w.statuses().await;
    assert_eq!(statuses[..2], ["matched", "matched"]);
    assert!(statuses[2..].iter().all(|status| status == "skipped"));

    // The next change by a person starts over.
    w.patch(ticket, json!({ "title": "VPN is down again" }))
        .await;
    w.run().await;
    let statuses = w.statuses().await;
    assert_eq!(statuses.iter().filter(|s| *s == "matched").count(), 4);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_chain_of_rules_is_at_most_five_long(pool: PgPool) {
    let w = World::new(pool).await;
    // In this order, every step takes another event.
    for step in (0..7).rev() {
        w.rule(
            "ticket_updated",
            json!([when(
                "details.affected_service",
                "is",
                json!([step.to_string()])
            )]),
            json!([set(
                "details.affected_service",
                json!((step + 1).to_string())
            )]),
        )
        .await;
    }
    let ticket = w.ticket("incident", json!({})).await;
    w.patch(ticket, json!({ "details": { "affected_service": "0" } }))
        .await;
    w.run().await;
    let details: Value = w.field(ticket, "details").await;
    assert_eq!(details["affected_service"], "5");
    assert_eq!(w.statuses().await.last().unwrap(), "skipped");
}

#[sqlx::test(migrations = "./migrations")]
async fn a_failing_rule_changes_nothing_and_does_not_stop_the_next(pool: PgPool) {
    let w = World::new(pool).await;
    let approver = json!({
        "name": "CAB", "ticket_type": "change_request", "criteria": {},
        "trigger_status": "submitted", "gated_statuses": ["scheduled"],
        "quorum_mode": "any", "approver_user_ids": [w.admin.id],
    });
    let (status, _) = w
        .admin_call(Method::POST, "/api/v1/approval-policies", approver)
        .await;
    assert_eq!(status, StatusCode::CREATED);
    // Approvals also hold for rules.
    w.rule(
        "status_changed",
        json!([when("status", "is", json!(["submitted"]))]),
        json!([set("status", json!("scheduled")), note("Scheduled")]),
    )
    .await;
    w.rule("status_changed", json!([]), json!([note("Still here")]))
        .await;
    let ticket = w.ticket("change_request", json!({})).await;
    w.patch(ticket, json!({ "status": "submitted" })).await;
    w.run().await;

    assert_eq!(w.field::<String>(ticket, "status").await, "submitted");
    let comments = w.comments(ticket).await;
    assert_eq!(comments.len(), 1, "{comments:?}");
    assert_eq!(comments[0].1, "Still here");
    let executions = w.executions().await;
    assert_eq!(executions[0].1, "failed");
    let message = executions[0].2.as_ref().unwrap();
    assert!(message.contains("CAB"), "{message}");
    assert_eq!(executions[1].1, "matched");
}

#[sqlx::test(migrations = "./migrations")]
async fn two_workers_apply_every_event_once(pool: PgPool) {
    let w = World::new(pool).await;
    w.rule("ticket_created", json!([]), json!([note("Once")]))
        .await;
    let mut tickets = Vec::new();
    for _ in 0..10 {
        tickets.push(w.ticket("incident", json!({})).await);
    }
    while w.queued().await > 0 {
        tokio::join!(w.run(), w.run(), w.run());
    }
    for ticket in tickets {
        assert_eq!(w.comments(ticket).await.len(), 1);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn workers_wait_while_another_instance_works(pool: PgPool) {
    let w = World::new(pool).await;
    w.rule("ticket_created", json!([]), json!([note("x")]))
        .await;
    w.ticket("incident", json!({})).await;
    let mut other = w.pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(kinet_api::automation::AUTOMATION_ADVISORY_LOCK_ID)
        .execute(&mut *other)
        .await
        .unwrap();
    assert_eq!(w.run().await, 0);
    other.rollback().await.unwrap();
    assert!(w.run().await > 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn changes_are_queued_only_if_an_enabled_rule_reacts_to_them(pool: PgPool) {
    let w = World::new(pool).await;
    w.ticket("incident", json!({})).await;
    assert_eq!(w.queued().await, 0);
    let rule = w
        .rule("ticket_created", json!([]), json!([note("x")]))
        .await;
    let ticket = w.ticket("incident", json!({})).await;
    assert_eq!(w.queued().await, 1);
    w.patch(ticket, json!({ "priority": "low" })).await;
    w.comment(ticket, "internal", "Looking").await;
    assert_eq!(w.queued().await, 1);
    w.run().await;
    let mut off = rule_body("ticket_created", json!([]), json!([note("x")]));
    off["enabled"] = json!(false);
    let uri = format!("{RULES}/{rule}");
    let (status, _) = w.admin_call(Method::PUT, &uri, off).await;
    assert_eq!(status, StatusCode::OK);
    w.ticket("incident", json!({})).await;
    assert_eq!(w.queued().await, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_dry_run_tells_the_outcome_and_changes_nothing(pool: PgPool) {
    let w = World::new(pool).await;
    let ticket = w.ticket("inquiry", json!({})).await;
    let key: String = w.field(ticket, "ticket_key").await;
    let dry_run = |actions: Value| {
        let w = &w;
        let key = key.clone();
        async move {
            let body = json!({
                "ticket_key": key.to_lowercase(),
                "rule": rule_body("ticket_updated", json!([]), actions),
            });
            w.admin_call(Method::POST, &format!("{RULES}/dry-run"), body)
                .await
        }
    };
    let (status, result) = dry_run(json!([set("status", json!("answered")), note("Hi")])).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["status"], "matched");
    assert_eq!(
        result["actions_applied"],
        json!([
            { "type": "set_field", "field": "status", "before": "new", "after": "answered" },
            { "type": "add_comment", "visibility": "internal", "body": "Hi" },
        ])
    );
    let (_, result) = dry_run(json!([set("status", json!("new"))])).await;
    assert_eq!(result["status"], "skipped");
    // `mitigated` exists for incidents only.
    let (_, result) = dry_run(json!([set("status", json!("mitigated"))])).await;
    assert_eq!(result["status"], "failed");
    assert!(result["error_message"]
        .as_str()
        .unwrap()
        .contains("mitigated"));

    assert_eq!(w.field::<i32>(ticket, "version").await, 1);
    assert!(w.comments(ticket).await.is_empty());
    assert!(w.executions().await.is_empty());
    let body = json!({
        "ticket_key": "INC-99999",
        "rule": rule_body("ticket_updated", json!([]), json!([note("x")])),
    });
    let (status, _) = w
        .admin_call(Method::POST, &format!("{RULES}/dry-run"), body)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn rules_are_validated_and_admin_only(pool: PgPool) {
    let w = World::new(pool).await;
    let ok = json!([note("x")]);
    for (conditions, actions) in [
        (json!([]), json!([])),
        (json!([when("color", "is", json!(["red"]))]), ok.clone()),
        (json!([when("status", "is", json!(["nope"]))]), ok.clone()),
        (
            json!([when("status", "contains", json!(["new"]))]),
            ok.clone(),
        ),
        (json!([when("status", "is", json!([]))]), ok.clone()),
        (
            json!([when("status", "is_empty", json!(["new"]))]),
            ok.clone(),
        ),
        (json!([when("priority", "is", json!(["nope"]))]), ok.clone()),
        (
            json!([when("assignee_id", "is", json!([Uuid::now_v7()]))]),
            ok.clone(),
        ),
        (
            json!([when("details.nope", "is", json!(["x"]))]),
            ok.clone(),
        ),
        // Comments are known only when one triggers the rule.
        (
            json!([when("comment_author", "is", json!(["requester"]))]),
            ok,
        ),
        (json!([]), json!([set("status", json!("nope"))])),
        (json!([]), json!([set("priority", json!(null))])),
        (json!([]), json!([set("title", json!("x"))])),
        (
            json!([]),
            json!([set("assignee_id", json!(Uuid::now_v7()))]),
        ),
        (json!([]), json!([set("details.nope", json!("x"))])),
        (json!([]), json!([set("details.severity", json!("nope"))])),
        (
            json!([]),
            json!([
                set("priority", json!("low")),
                set("priority", json!("high"))
            ]),
        ),
        (json!([]), json!([note(" ")])),
        (
            json!([when("ticket_type", "is", json!(["inquiry"]))]),
            json!([set("status", json!("mitigated"))]),
        ),
    ] {
        let body = rule_body("ticket_created", conditions, actions);
        let (status, _) = w.admin_call(Method::POST, RULES, body.clone()).await;
        assert!(status.is_client_error(), "{status} {body}");
    }

    let body = rule_body("ticket_created", json!([]), json!([note(" x ")]));
    let rule = w
        .rule("ticket_created", json!([]), json!([note("x")]))
        .await;
    for (method, uri) in [
        (Method::GET, RULES.to_string()),
        (Method::POST, RULES.to_string()),
        (Method::PUT, format!("{RULES}/{rule}")),
        (Method::DELETE, format!("{RULES}/{rule}")),
        (Method::GET, format!("{RULES}/executions")),
    ] {
        let payload = (method != Method::GET && method != Method::DELETE).then(|| body.clone());
        let (status, _) = call(&w.app, method, &uri, payload, &w.operator.auth).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }
    let (_, page) = w.admin_call(Method::GET, RULES, Value::Null).await;
    assert_eq!(page["total"], 1);
    assert_eq!(page["items"][0]["actions"], json!([note("x")]));
}

#[sqlx::test(migrations = "./migrations")]
async fn an_outdated_rule_can_be_switched_off_but_not_on(pool: PgPool) {
    let w = World::new(pool).await;
    let conditions = json!([when("assignee_id", "is", json!([w.operator.id]))]);
    let actions = json!([set("details.severity", json!("sev1"))]);
    let rule = w
        .rule("ticket_created", conditions.clone(), actions.clone())
        .await;
    sqlx::query(
        "UPDATE ticket_field_definitions SET is_active = FALSE
         WHERE field_key = 'severity' AND tenant_id = $1",
    )
    .bind(DEFAULT_TENANT_ID)
    .execute(&w.pool)
    .await
    .unwrap();
    let uri = format!("{RULES}/{rule}");
    let mut body = rule_body("ticket_created", conditions, actions);
    let (status, _) = w.admin_call(Method::PUT, &uri, body.clone()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    body["enabled"] = json!(false);
    let (status, rule) = w.admin_call(Method::PUT, &uri, body).await;
    assert_eq!(status, StatusCode::OK, "{rule}");
    assert_eq!(rule["enabled"], false);
}

#[sqlx::test(migrations = "./migrations")]
async fn executions_are_listed_and_deleted_after_90_days(pool: PgPool) {
    let w = World::new(pool).await;
    let rule = w
        .rule("ticket_created", json!([]), json!([note("x")]))
        .await;
    let ticket = w.ticket("incident", json!({})).await;
    w.ticket("incident", json!({})).await;
    w.run().await;
    let uri = format!("{RULES}/executions?q=rule_id:eq:{rule}&q=ticket_id:eq:{ticket}");
    let (status, page) = w.admin_call(Method::GET, &uri, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["total"], 1);
    let entry = &page["items"][0];
    assert_eq!(entry["rule_name"], "On ticket_created");
    assert_eq!(entry["trigger_event"], "ticket_created");
    assert_eq!(
        entry["ticket_key"],
        json!(w.field::<String>(ticket, "ticket_key").await)
    );
    assert_eq!(entry["actions_applied"].as_array().unwrap().len(), 1);

    sqlx::query(
        "UPDATE automation_executions SET created_at = NOW() - INTERVAL '91 days'
         WHERE ticket_id = $1",
    )
    .bind(ticket)
    .execute(&w.pool)
    .await
    .unwrap();
    let stats = run_retention_sweep(&w.pool, 90).await.unwrap();
    assert_eq!(stats.deleted_automation_executions, 1);
    assert_eq!(w.executions().await.len(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn unexpected_errors_are_retried_and_then_fail_only_their_rule(pool: PgPool) {
    let w = World::new(pool).await;
    w.rule("ticket_created", json!([]), json!([note("boom")]))
        .await;
    w.rule(
        "ticket_created",
        json!([]),
        json!([set("priority", json!("low"))]),
    )
    .await;
    sqlx::raw_sql(
        "CREATE FUNCTION boom() RETURNS trigger LANGUAGE plpgsql AS
             $$ BEGIN RAISE EXCEPTION 'disk full'; END $$;
         CREATE TRIGGER boom BEFORE INSERT ON ticket_comments FOR EACH ROW
             WHEN (NEW.body = 'boom') EXECUTE FUNCTION boom();",
    )
    .execute(&w.pool)
    .await
    .unwrap();
    let ticket = w.ticket("incident", json!({})).await;
    for _ in 0..4 {
        assert!(process_pending(&w.pool, &w.state.config).await.is_err());
        assert_eq!(w.queued().await, 1);
        assert!(w.executions().await.is_empty());
    }
    w.run().await;
    assert_eq!(w.queued().await, 0);
    let executions = w.executions().await;
    assert_eq!(executions[0].1, "failed");
    assert_eq!(executions[0].2.as_deref(), Some("internal error"));
    assert_eq!(executions[1].1, "matched");
    assert_eq!(w.field::<String>(ticket, "priority").await, "low");
}

#[sqlx::test(migrations = "./migrations")]
async fn nobody_can_take_the_address_of_the_automation_account(pool: PgPool) {
    let w = World::new(pool).await;
    let email = " Automation@Service.invalid";
    let user = json!({
        "display_name": "Mallory", "email": email, "role": "operator",
        "password": "Password123!Password",
    });
    let (status, body) = w.admin_call(Method::POST, "/api/v1/users", user).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let uri = format!("/api/v1/users/{}", w.operator.id);
    let (status, body) = w
        .admin_call(Method::PATCH, &uri, json!({ "email": email }))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[sqlx::test(migrations = "./migrations")]
async fn rules_do_not_assign_tickets_to_deactivated_users(pool: PgPool) {
    let w = World::new(pool).await;
    let actions = json!([set("assignee_id", json!(w.operator.id))]);
    let rule = w.rule("ticket_created", json!([]), actions.clone()).await;
    let ticket = w.ticket("incident", json!({})).await;
    sqlx::query("UPDATE users SET is_active = FALSE WHERE id = $1")
        .bind(w.operator.id)
        .execute(&w.pool)
        .await
        .unwrap();
    w.run().await;
    assert_eq!(w.field::<Option<Uuid>>(ticket, "assignee_id").await, None);
    let executions = w.executions().await;
    assert_eq!(executions[0].1, "failed");
    let message = executions[0].2.as_ref().unwrap();
    assert!(message.contains("inactive"), "{message}");

    // Such a rule can be switched off, but not saved as it is.
    let uri = format!("{RULES}/{rule}");
    for conditions in [
        json!([]),
        json!([when("assignee_id", "is", json!([w.operator.id]))]),
    ] {
        let mut body = rule_body("ticket_created", conditions, actions.clone());
        let (status, _) = w.admin_call(Method::PUT, &uri, body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        body["enabled"] = json!(false);
        let (status, _) = w.admin_call(Method::PUT, &uri, body).await;
        assert_eq!(status, StatusCode::OK);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn a_status_changed_by_approvals_is_reported(pool: PgPool) {
    let w = World::new(pool).await;
    let policy = json!({
        "name": "CAB", "ticket_type": "change_request", "criteria": { "risk_level": "high" },
        "trigger_status": "submitted", "gated_statuses": ["scheduled"],
        "quorum_mode": "any", "approver_user_ids": [w.admin.id],
    });
    let (status, body) = w
        .admin_call(Method::POST, "/api/v1/approval-policies", policy)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let ticket = w
        .ticket("change_request", json!({ "status": "scheduled" }))
        .await;
    let key: String = w.field(ticket, "ticket_key").await;

    // The policy now applies, so the ticket goes back for approval.
    let actions = json!([set("details.risk_level", json!("high")), note("Risky")]);
    let expected = json!([
        { "type": "set_field", "field": "details.risk_level", "before": null, "after": "high" },
        { "type": "set_field", "field": "status", "before": "scheduled", "after": "submitted" },
        { "type": "add_comment", "visibility": "internal", "body": "Risky" },
    ]);
    let body = json!({
        "ticket_key": key, "rule": rule_body("ticket_updated", json!([]), actions.clone()),
    });
    let (_, result) = w
        .admin_call(Method::POST, &format!("{RULES}/dry-run"), body)
        .await;
    assert_eq!(result["actions_applied"], expected, "{result}");

    w.rule("ticket_updated", json!([]), actions).await;
    w.patch(ticket, json!({ "priority": "low" })).await;
    w.run().await;
    assert_eq!(w.field::<String>(ticket, "status").await, "submitted");
    let uri = format!("{RULES}/executions?q=status:eq:matched");
    let (_, page) = w.admin_call(Method::GET, &uri, Value::Null).await;
    assert_eq!(page["items"][0]["actions_applied"], expected, "{page}");
}

#[sqlx::test(migrations = "./migrations")]
async fn an_outdated_copy_of_a_rule_does_not_overwrite_newer_changes(pool: PgPool) {
    let w = World::new(pool).await;
    let rule = w
        .rule("ticket_created", json!([]), json!([note("old")]))
        .await;
    let uri = format!("{RULES}/{rule}");
    let (_, page) = w.admin_call(Method::GET, RULES, Value::Null).await;
    let loaded = page["items"][0]["updated_at"].clone();

    let mut newer = rule_body("ticket_created", json!([]), json!([note("new")]));
    newer["updated_at"] = loaded.clone();
    let (status, saved) = w.admin_call(Method::PUT, &uri, newer.clone()).await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    let mut outdated = rule_body("ticket_created", json!([]), json!([note("old")]));
    outdated["updated_at"] = loaded;
    let (status, body) = w.admin_call(Method::PUT, &uri, outdated).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (_, page) = w.admin_call(Method::GET, RULES, Value::Null).await;
    assert_eq!(page["items"][0]["actions"], json!([note("new")]));

    newer["updated_at"] = saved["updated_at"].clone();
    let (status, _) = w.admin_call(Method::PUT, &uri, newer.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let missing = format!("{RULES}/{}", Uuid::now_v7());
    let (status, _) = w.admin_call(Method::PUT, &missing, newer).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn answered_inquiries_without_a_reply_are_closed(pool: PgPool) {
    let w = World::new(pool).await;
    let answered = json!({ "status": "answered" });
    let stale = w.ticket("inquiry", answered.clone()).await;
    let replied = w.ticket("inquiry", answered.clone()).await;
    let edited = w.ticket("inquiry", answered.clone()).await;
    let recent = w.ticket("inquiry", answered).await;
    let open = w.ticket("inquiry", json!({})).await;
    for ticket in [stale, replied, edited, open] {
        w.age(ticket, 49).await;
    }
    w.age(recent, 47).await;
    w.portal_reply(replied, "Not solved").await;
    // Neither edits nor comments by staff count as a reply.
    w.patch(edited, json!({ "priority": "low" })).await;
    w.comment(edited, "public", "Any news?").await;

    // Tickets that were due before the rule existed are closed, too.
    w.idle_rule(
        48,
        json!([when("status", "is", json!(["answered"]))]),
        json!([
            set("status", json!("closed")),
            { "type": "add_comment", "visibility": "public", "body": "Closed without a reply." },
        ]),
    )
    .await;
    assert_eq!(w.run_idle().await, 2);
    for (ticket, status) in [
        (stale, "closed"),
        (edited, "closed"),
        (replied, "answered"),
        (recent, "answered"),
        (open, "new"),
    ] {
        assert_eq!(w.field::<String>(ticket, "status").await, status);
    }
    assert_eq!(w.statuses().await, ["matched", "matched"]);

    w.age(replied, 48).await;
    assert_eq!(w.run_idle().await, 1);
    assert_eq!(w.field::<String>(replied, "status").await, "closed");
}

#[sqlx::test(migrations = "./migrations")]
async fn an_idle_rule_runs_once_until_the_ticket_moves_again(pool: PgPool) {
    let w = World::new(pool).await;
    w.idle_rule(
        24,
        json!([when("status", "is", json!(["in_progress"]))]),
        json!([note("Still working on it?")]),
    )
    .await;
    let ticket = w
        .ticket("incident", json!({ "status": "in_progress" }))
        .await;
    w.age(ticket, 30).await;
    assert_eq!(w.run_idle().await, 1);
    assert_eq!(w.run_idle().await, 0);
    // Deleting old log entries does not make it run again.
    sqlx::query("DELETE FROM automation_executions")
        .execute(&w.pool)
        .await
        .unwrap();
    w.age(ticket, 3000).await;
    assert_eq!(w.run_idle().await, 0);

    w.patch(ticket, json!({ "status": "mitigated" })).await;
    w.patch(ticket, json!({ "status": "in_progress" })).await;
    assert_eq!(w.run_idle().await, 0);
    w.age(ticket, 25).await;
    assert_eq!(w.run_idle().await, 1);
    assert_eq!(w.comments(ticket).await.len(), 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_failed_idle_rule_waits_for_the_ticket_or_an_edit_of_the_rule(pool: PgPool) {
    let w = World::new(pool).await;
    let conditions = json!([when("status", "is", json!(["new"]))]);
    // `mitigated` exists for incidents only.
    let actions = json!([set("status", json!("mitigated"))]);
    let rule = w.idle_rule(1, conditions.clone(), actions).await;
    let inquiry = w.ticket("inquiry", json!({})).await;
    w.age(inquiry, 2).await;
    assert_eq!(w.run_idle().await, 1);
    assert_eq!(w.run_idle().await, 0);
    assert_eq!(w.statuses().await, ["failed"]);

    let mut body = rule_body(
        "status_idle",
        conditions,
        json!([set("status", json!("in_progress"))]),
    );
    body["idle_hours"] = json!(1);
    // Counting tells that saving the rule will make it try again, but does not do that itself.
    let (_, count) = w
        .admin_call(
            Method::POST,
            &format!("{RULES}/count-idle"),
            json!({ "rule": body, "rule_id": rule }),
        )
        .await;
    assert_eq!(count["tickets"], 1);
    assert_eq!(w.run_idle().await, 0);
    let uri = format!("{RULES}/{rule}");
    let (status, _) = w.admin_call(Method::PUT, &uri, body).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(w.run_idle().await, 1);
    assert_eq!(w.field::<String>(inquiry, "status").await, "in_progress");
}

#[sqlx::test(migrations = "./migrations")]
async fn an_idle_rule_that_did_nothing_tries_again_after_an_edit(pool: PgPool) {
    let w = World::new(pool).await;
    let (_, group) = w
        .admin_call(
            Method::POST,
            "/api/v1/user-groups",
            json!({ "name": "Infra", "slug": "infra" }),
        )
        .await;
    let group = group["id"].as_str().unwrap();
    let conditions = json!([when("status", "is", json!(["new"]))]);
    let actions = json!([{
        "type": "notify", "user_ids": [], "group_ids": [group], "message": "Waiting",
    }]);
    let rule = w.idle_rule(1, conditions.clone(), actions.clone()).await;
    let ticket = w.ticket("incident", json!({})).await;
    w.age(ticket, 2).await;
    // Nobody is in the group yet.
    assert_eq!(w.run_idle().await, 1);
    assert_eq!(w.run_idle().await, 0);

    let uri = format!("/api/v1/user-groups/{group}/members/{}", w.operator.id);
    let (status, _) = w.admin_call(Method::PUT, &uri, Value::Null).await;
    assert!(status.is_success(), "{status}");
    let mut body = rule_body("status_idle", conditions, actions);
    body["idle_hours"] = json!(1);
    let uri = format!("{RULES}/{rule}");
    for runs in [1, 0] {
        let (status, _) = w.admin_call(Method::PUT, &uri, body.clone()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(w.run_idle().await, runs);
    }
    assert_eq!(w.statuses().await, ["skipped", "matched"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn an_idle_rule_whose_search_fails_does_not_stop_the_others(pool: PgPool) {
    let w = World::new(pool).await;
    let conditions = json!([when("status", "is", json!(["new"]))]);
    let broken = w
        .idle_rule(1, conditions.clone(), json!([note("Never")]))
        .await;
    w.idle_rule(1, conditions, json!([note("Still here?")]))
        .await;
    let ticket = w.ticket("incident", json!({})).await;
    w.age(ticket, 2).await;
    // So long ago that PostgreSQL has no timestamp for it.
    sqlx::query("UPDATE automation_rules SET idle_hours = 2147483647 WHERE id = $1")
        .bind(broken)
        .execute(&w.pool)
        .await
        .unwrap();
    assert_eq!(w.run_idle().await, 1);
    assert_eq!(w.comments(ticket).await[0].1, "Still here?");
}

#[sqlx::test(migrations = "./migrations")]
async fn several_instances_run_an_idle_rule_once_per_ticket(pool: PgPool) {
    let w = World::new(pool).await;
    w.idle_rule(
        1,
        json!([when("status", "is", json!(["new"]))]),
        json!([note("Once")]),
    )
    .await;
    let mut tickets = Vec::new();
    for _ in 0..10 {
        let ticket = w.ticket("incident", json!({})).await;
        w.age(ticket, 2).await;
        tickets.push(ticket);
    }
    let (a, b, c) = tokio::join!(w.run_idle(), w.run_idle(), w.run_idle());
    assert_eq!(a + b + c, 10);
    for ticket in tickets {
        assert_eq!(w.comments(ticket).await.len(), 1);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn the_number_of_overdue_tickets_is_known_before_saving(pool: PgPool) {
    let w = World::new(pool).await;
    for (title, hours) in [("VPN", 30), ("VPN", 30), ("VPN", 1), ("Printer", 30)] {
        let ticket = w.ticket("incident", json!({ "title": title })).await;
        w.age(ticket, hours).await;
    }
    let conditions = json!([
        when("status", "is", json!(["new"])),
        when("title", "contains", json!(["vpn"])),
    ]);
    let mut rule = rule_body("status_idle", conditions.clone(), json!([note("x")]));
    rule["idle_hours"] = json!(24);
    let uri = format!("{RULES}/count-idle");
    let (status, count) = w
        .admin_call(Method::POST, &uri, json!({ "rule": rule }))
        .await;
    assert_eq!(status, StatusCode::OK, "{count}");
    assert_eq!(count["tickets"], 2);

    // A rule does not run again on the tickets it has handled.
    let id = w.idle_rule(24, conditions, json!([note("x")])).await;
    w.run_idle().await;
    let body = json!({ "rule": rule, "rule_id": id });
    let (_, count) = w.admin_call(Method::POST, &uri, body).await;
    assert_eq!(count["tickets"], 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_resolved_problem_updates_its_open_incidents(pool: PgPool) {
    let w = World::new(pool).await;
    w.rule(
        "status_changed",
        json!([
            when("ticket_type", "is", json!(["problem"])),
            when("status", "is", json!(["resolved"])),
        ]),
        json!([{
            "type": "update_linked_tickets",
            "ticket_types": ["incident"],
            "link_types": ["caused_by"],
            "status": "resolved",
            "comment": { "visibility": "internal", "body": "{{ticket_key}} ({{title}}) is resolved." },
        }]),
    )
    .await;
    let problem = w.ticket("problem", json!({ "title": "Bad router" })).await;
    let incident = w.ticket("incident", json!({})).await;
    let reverse = w.ticket("incident", json!({})).await;
    let related = w.ticket("incident", json!({})).await;
    let closed = w.ticket("incident", json!({ "status": "closed" })).await;
    let change = w.ticket("change_request", json!({})).await;
    w.link(incident, problem, "caused_by").await;
    w.link(problem, reverse, "caused_by").await;
    w.link(related, problem, "related_to").await;
    w.link(closed, problem, "caused_by").await;
    w.link(change, problem, "caused_by").await;
    w.run().await;
    w.patch(problem, json!({ "status": "resolved" })).await;
    w.run().await;

    let key: String = w.field(problem, "ticket_key").await;
    for ticket in [incident, reverse] {
        assert_eq!(w.field::<String>(ticket, "status").await, "resolved");
        let comments = w.comments(ticket).await;
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].1, format!("{key} (Bad router) is resolved."));
    }
    for ticket in [related, closed, change, problem] {
        assert!(w.comments(ticket).await.is_empty());
    }
    let applied: Value = sqlx::query_scalar("SELECT actions_applied FROM automation_executions")
        .fetch_one(&w.pool)
        .await
        .unwrap();
    assert_eq!(applied.as_array().unwrap().len(), 2, "{applied}");
    assert_eq!(applied[0]["type"], "update_linked_ticket");
    assert_eq!(
        applied[0]["status"],
        json!({ "before": "new", "after": "resolved" })
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn a_linked_ticket_that_refuses_the_update_does_not_stop_the_others(pool: PgPool) {
    let w = World::new(pool).await;
    w.rule(
        "ticket_updated",
        json!([when("ticket_type", "is", json!(["problem"]))]),
        json!([{ "type": "update_linked_tickets", "status": "mitigated" }]),
    )
    .await;
    let problem = w.ticket("problem", json!({})).await;
    let incident = w.ticket("incident", json!({})).await;
    let inquiry = w.ticket("inquiry", json!({})).await;
    w.link(problem, incident, "related_to").await;
    w.link(problem, inquiry, "related_to").await;
    w.patch(problem, json!({ "priority": "low" })).await;
    w.run().await;
    assert_eq!(w.field::<String>(incident, "status").await, "mitigated");
    assert_eq!(w.field::<String>(inquiry, "status").await, "new");
    assert_eq!(w.statuses().await, ["matched"]);
    let applied: Value = sqlx::query_scalar("SELECT actions_applied FROM automation_executions")
        .fetch_one(&w.pool)
        .await
        .unwrap();
    assert_eq!(applied[0]["error"], Value::Null);
    assert!(applied[1]["error"].as_str().unwrap().contains("mitigated"));

    // With nothing but refusals, the rule failed.
    w.patch(incident, json!({ "status": "closed" })).await;
    w.run().await;
    w.patch(problem, json!({ "priority": "high" })).await;
    w.run().await;
    assert_eq!(w.statuses().await, ["matched", "failed"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn rules_that_update_each_others_tickets_stop(pool: PgPool) {
    let w = World::new(pool).await;
    w.rule(
        "comment_added",
        json!([]),
        json!([{
            "type": "update_linked_tickets",
            "comment": { "visibility": "internal", "body": "From {{ticket_key}}" },
        }]),
    )
    .await;
    let a = w.ticket("incident", json!({})).await;
    let b = w.ticket("incident", json!({})).await;
    w.link(a, b, "related_to").await;
    w.run().await;
    w.comment(a, "internal", "Start").await;
    w.run().await;
    assert_eq!(w.queued().await, 0);
    // The comment on b sets the rule off again, but it has already run on a.
    assert_eq!(w.comments(a).await.len(), 1);
    assert_eq!(w.comments(b).await.len(), 1);
    assert_eq!(w.statuses().await, ["matched", "skipped"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_comment_passed_on_to_many_tickets_comes_back_at_most_once(pool: PgPool) {
    let w = World::new(pool).await;
    for (from, to) in [("problem", "incident"), ("incident", "problem")] {
        w.rule(
            "comment_added",
            json!([when("ticket_type", "is", json!([from]))]),
            json!([{
                "type": "update_linked_tickets", "ticket_types": [to],
                "comment": { "visibility": "internal", "body": "From {{ticket_key}}" },
            }]),
        )
        .await;
    }
    let problem = w.ticket("problem", json!({})).await;
    let mut incidents = Vec::new();
    for _ in 0..3 {
        let incident = w.ticket("incident", json!({})).await;
        w.link(incident, problem, "caused_by").await;
        incidents.push(incident);
    }
    w.comment(problem, "internal", "Start").await;
    w.run().await;
    assert_eq!(w.queued().await, 0);
    assert_eq!(w.comments(problem).await.len(), 2);
    for incident in &incidents {
        assert_eq!(w.comments(*incident).await.len(), 1);
    }

    // The next comment by a person is passed on again.
    w.comment(problem, "internal", "More").await;
    w.run().await;
    assert_eq!(w.comments(incidents[0]).await.len(), 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn linked_tickets_are_locked_before_anything_is_changed(pool: PgPool) {
    let w = World::new(pool).await;
    common::enable_smtp(&w.pool).await;
    // The first rule queues an email, for which it locks the email quota until the end.
    w.rule(
        "ticket_updated",
        json!([when("ticket_type", "is", json!(["problem"]))]),
        json!([{
            "type": "notify", "user_ids": [w.admin.id], "group_ids": [], "message": "Changed",
        }]),
    )
    .await;
    w.rule(
        "ticket_updated",
        json!([when("ticket_type", "is", json!(["problem"]))]),
        json!([{ "type": "update_linked_tickets", "status": "resolved" }]),
    )
    .await;
    let problem = w.ticket("problem", json!({})).await;
    let incident = w.ticket("incident", json!({})).await;
    w.link(problem, incident, "related_to").await;
    w.patch(problem, json!({ "priority": "low" })).await;

    // Someone saves the incident at the same time, and needs the quota for an email, too.
    let mut save = w.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM tickets WHERE id = $1 FOR NO KEY UPDATE")
        .bind(incident)
        .execute(&mut *save)
        .await
        .unwrap();
    let save = async {
        loop {
            let blocked: bool = sqlx::query_scalar(
                "SELECT EXISTS (
                     SELECT 1 FROM pg_stat_activity
                     WHERE datname = current_database() AND pg_backend_pid() = ANY(pg_blocking_pids(pid)))",
            )
            .fetch_one(&mut *save)
            .await
            .unwrap();
            if blocked {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let free: bool = sqlx::query_scalar(
            "SELECT pg_try_advisory_xact_lock(hashtextextended('outbox_quota:' || $1, 0))",
        )
        .bind(DEFAULT_TENANT_ID.to_string())
        .fetch_one(&mut *save)
        .await
        .unwrap();
        save.commit().await.unwrap();
        free
    };
    let both = async { tokio::join!(w.run(), save) };
    let (_, free) = tokio::time::timeout(std::time::Duration::from_secs(30), both)
        .await
        .expect("the rule waits for the incident");
    assert!(free, "the rule holds the quota while it waits for a ticket");
    assert_eq!(w.field::<String>(incident, "status").await, "resolved");
}

#[sqlx::test(migrations = "./migrations")]
async fn comments_that_get_too_long_by_their_placeholders_are_cut(pool: PgPool) {
    let w = World::new(pool).await;
    let body = format!("{}{{{{title}}}}", "x".repeat(19_990));
    w.rule(
        "ticket_updated",
        json!([when("ticket_type", "is", json!(["problem"]))]),
        json!([
            note(&body),
            {
                "type": "update_linked_tickets",
                "comment": { "visibility": "internal", "body": body },
            },
        ]),
    )
    .await;
    let problem = w
        .ticket("problem", json!({ "title": "t".repeat(500) }))
        .await;
    let incident = w.ticket("incident", json!({})).await;
    w.link(problem, incident, "related_to").await;
    w.patch(problem, json!({ "priority": "low" })).await;
    w.run().await;
    for ticket in [problem, incident] {
        let comments = w.comments(ticket).await;
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].1.chars().count(), 20_000);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn rules_notify_users_and_groups(pool: PgPool) {
    let w = World::new(pool).await;
    common::enable_smtp(&w.pool).await;
    let (_, group) = w
        .admin_call(
            Method::POST,
            "/api/v1/user-groups",
            json!({ "name": "Infra", "slug": "infra" }),
        )
        .await;
    let group = group["id"].as_str().unwrap();
    let uri = format!("/api/v1/user-groups/{group}/members/{}", w.operator.id);
    let (status, _) = w.admin_call(Method::PUT, &uri, Value::Null).await;
    assert!(status.is_success(), "{status}");
    let notify = |users: Value, groups: Value| {
        json!([{
            "type": "notify", "user_ids": users, "group_ids": groups,
            "message": "Please check {{ticket_key}}",
        }])
    };
    w.rule(
        "ticket_created",
        json!([when("priority", "is", json!(["urgent"]))]),
        notify(json!([w.admin.id, w.operator.id]), json!([group])),
    )
    .await;
    let ticket = w.ticket("incident", json!({ "priority": "urgent" })).await;
    w.run().await;

    let key: String = w.field(ticket, "ticket_key").await;
    let sent: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT user_id, title, body FROM notifications
         WHERE notification_type = 'automation_alert' ORDER BY user_id",
    )
    .fetch_all(&w.pool)
    .await
    .unwrap();
    let message = format!("Please check {key}");
    let title = format!("Automation alert on {key}");
    let mut expected = [w.admin.id, w.operator.id].map(|id| (id, title.clone(), message.clone()));
    expected.sort();
    assert_eq!(sent, expected);
    let emails: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM notification_outbox WHERE notification_type = 'automation_alert'",
    )
    .fetch_one(&w.pool)
    .await
    .unwrap();
    assert_eq!(emails, 2);
    assert_eq!(w.statuses().await, ["matched"]);

    // Requesters cannot be notified, and somebody has to be.
    for actions in [
        notify(json!([w.requester.id]), json!([])),
        notify(json!([]), json!([])),
    ] {
        let body = rule_body("ticket_created", json!([]), actions);
        let (status, _) = w.admin_call(Method::POST, RULES, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn idle_rules_and_linked_updates_are_validated(pool: PgPool) {
    let w = World::new(pool).await;
    let in_status = json!([when("status", "is", json!(["new"]))]);
    for (trigger, hours, conditions, actions) in [
        (
            "status_idle",
            json!(null),
            in_status.clone(),
            json!([note("x")]),
        ),
        (
            "status_idle",
            json!(0),
            in_status.clone(),
            json!([note("x")]),
        ),
        (
            "status_idle",
            json!(9000),
            in_status.clone(),
            json!([note("x")]),
        ),
        // The rule has to name the status.
        ("status_idle", json!(1), json!([]), json!([note("x")])),
        (
            "status_idle",
            json!(1),
            json!([when("status", "is_not", json!(["new"]))]),
            json!([note("x")]),
        ),
        ("ticket_created", json!(1), json!([]), json!([note("x")])),
        (
            "link_added",
            json!(null),
            json!([]),
            json!([{ "type": "update_linked_tickets" }]),
        ),
        (
            "link_added",
            json!(null),
            json!([]),
            json!([{ "type": "update_linked_tickets", "status": "nope" }]),
        ),
        (
            "link_added",
            json!(null),
            json!([]),
            json!([{
                "type": "update_linked_tickets", "ticket_types": ["inquiry"], "status": "mitigated"
            }]),
        ),
    ] {
        let mut body = rule_body(trigger, conditions, actions);
        body["idle_hours"] = hours;
        let (status, _) = w.admin_call(Method::POST, RULES, body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
}
