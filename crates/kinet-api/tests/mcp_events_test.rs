//! MCP Events: agents that are told about the notifications of their user.

mod common;

use std::time::Duration;

use axum::http::{Method, StatusCode};
use axum::Router;
use common::{call, mcp_event_rpc as rpc, mcp_tool as tool, upload, McpEventStream};
use kinet_api::auth::Role;
use kinet_api::notifications::hub::MAX_STREAMS_PER_USER;
use kinet_api::notifications::reset_restored_positions;
use kinet_api::AppState;
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use uuid::Uuid;

const EVENT: &str = "notification.created";
const ALICE: &str = "alice-token";
const REQUESTER: &str = "requester-token";

/// Alice and a requester, each with an agent, and Bob, who keeps them busy.
struct World {
    app: Router,
    state: AppState,
    pool: PgPool,
    alice: Uuid,
    alice_auth: String,
    bob_auth: String,
    requester: Uuid,
}

fn replica(pool: &PgPool) -> (Router, AppState) {
    let (app, state) = common::test_app_with_public_url(pool.clone());
    state.notification_hub.spawn_listener(pool.clone());
    (app, state)
}

impl World {
    async fn new(pool: PgPool) -> Self {
        let (app, state) = replica(&pool);
        let user = |name: &'static str, role| {
            let pool = pool.clone();
            async move {
                let email = format!("{name}@example.com");
                common::create_local_user(&pool, &email, name, "SamePassword123!", role, true).await
            }
        };
        let alice = user("alice", Role::Operator).await;
        let bob = user("bob", Role::Operator).await;
        let requester = user("requester", Role::Requester).await;
        common::connect_mcp_app(&pool, alice, ALICE).await;
        common::connect_mcp_app(&pool, requester, REQUESTER).await;
        Self {
            alice_auth: common::bearer_for(&state, alice, Role::Operator),
            bob_auth: common::bearer_for(&state, bob, Role::Operator),
            app,
            state,
            pool,
            alice,
            requester,
        }
    }

    /// Bob creates a ticket for the requester and assigns it to Alice.
    async fn ticket(&self, ticket_type: &str, title: &str) -> Uuid {
        let id = Uuid::now_v7();
        let op = json!({ "op": "PUT", "table": "tickets", "id": id, "data": {
            "ticket_type": ticket_type, "title": title,
            "requester_id": self.requester, "assignee_id": self.alice,
        }});
        let (status, body) = upload(&self.app, &self.bob_auth, op).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        id
    }

    async fn comment(&self, auth: &str, ticket: Uuid, visibility: &str, text: &str) {
        let op = json!({
            "op": "PUT", "table": "ticket_comments", "id": Uuid::now_v7(),
            "data": { "ticket_id": ticket, "body": text, "visibility": visibility },
        });
        let (status, body) = upload(&self.app, auth, op).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    async fn poll(&self, token: &str, params: Value) -> Result<Value, Value> {
        common::mcp_poll(&self.app, token, params).await
    }

    /// Cursor of the present.
    async fn now(&self, token: &str) -> Value {
        let page = self.poll(token, json!({})).await.unwrap();
        assert_eq!(page["events"], json!([]));
        assert_eq!(page["truncated"], false);
        page["cursor"].clone()
    }

    async fn events(&self, token: &str, cursor: &Value, arguments: Value, count: usize) -> Value {
        common::mcp_events(&self.app, token, cursor, arguments, count).await
    }
}

fn types(page: &Value) -> Vec<&str> {
    let events = page["events"].as_array().unwrap().iter();
    events
        .map(|event| event["data"]["notification_type"].as_str().unwrap())
        .collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn streams_on_every_replica_get_what_others_do(pool: PgPool) {
    let w = World::new(pool).await;
    let (other_app, _) = replica(&w.pool);
    let (mut here, active) = McpEventStream::open(&w.app, ALICE, json!({})).await;
    let (mut there, _) = McpEventStream::open(&other_app, ALICE, json!({})).await;
    assert_eq!(active["truncated"], false);
    assert_eq!(active["heartbeatMs"], 30_000);
    assert_eq!(active["_meta"]["io.modelcontextprotocol/subscriptionId"], 7);

    let ticket = w.ticket("inquiry", "Printer on fire").await;
    let event = here.event().await;
    let data = &event["data"];
    assert_eq!(event["name"], EVENT);
    assert_eq!(event["eventId"], data["notification_id"]);
    assert_eq!(event["timestamp"], data["created_at"]);
    assert_eq!(data["notification_type"], "ticket_assigned");
    assert_eq!(data["ticket_id"], json!(ticket));
    assert_eq!(data["ticket_key"], "INQ-1");
    assert_eq!(data["title"], "INQ-1 assigned to you");
    assert_eq!(data["body"], "Printer on fire");
    assert_eq!(data["payload"]["ticket_type"], "inquiry");
    assert!(data["actor_id"].is_string());
    let url = format!("https://kinet.example.com/ops/tickets/{ticket}");
    assert_eq!(data["url"], url);
    assert_eq!(there.event().await["eventId"], event["eventId"]);

    // What Alice does herself, be it through her agent, does not come back to her.
    let own = json!({ "ticket": ticket, "body": "On it", "visibility": "public" });
    tool(&w.app, ALICE, "add_comment", own).await.unwrap();
    w.comment(&w.bob_auth, ticket, "internal", "Use the blue one")
        .await;
    for stream in [&mut here, &mut there] {
        let event = stream.event().await;
        let data = &event["data"];
        assert_eq!(data["notification_type"], "internal_comment_added");
        assert_eq!(data["body"], "Use the blue one");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn agents_resume_from_their_cursor(pool: PgPool) {
    let w = World::new(pool).await;
    let start = w.now(ALICE).await;
    let ticket = w.ticket("incident", "One").await;
    w.comment(&w.bob_auth, ticket, "internal", "Two").await;
    w.comment(&w.bob_auth, ticket, "internal", "Three").await;
    let all = w.events(ALICE, &start, json!({}), 3).await;
    assert_eq!(all["hasMore"], false);

    // In small pages.
    let first = json!({ "cursor": start, "maxEvents": 2 });
    let first = w.poll(ALICE, first).await.unwrap();
    assert_eq!(first["hasMore"], true);
    let second = json!({ "cursor": first["cursor"], "maxEvents": 2 });
    let second = w.poll(ALICE, second).await.unwrap();
    assert_eq!(second["hasMore"], false);
    let pages = [first["events"].as_array(), second["events"].as_array()];
    let pages: Vec<_> = pages.into_iter().flatten().flatten().cloned().collect();
    assert_eq!(json!(pages), all["events"]);
    w.events(ALICE, &all["cursor"], json!({}), 0).await;

    // By a stream that broke off after the first event, here or on another replica.
    let params = json!({ "cursor": start });
    let (mut stream, _) = McpEventStream::open(&w.app, ALICE, params).await;
    let event = stream.event().await;
    assert_eq!(event["eventId"], all["events"][0]["eventId"]);
    drop(stream);
    let params = json!({ "cursor": event["cursor"] });
    let (mut stream, active) = McpEventStream::open(&replica(&w.pool).0, ALICE, params).await;
    assert_eq!(active["truncated"], false);
    for expected in &all["events"].as_array().unwrap()[1..] {
        assert_eq!(stream.event().await["eventId"], expected["eventId"]);
    }

    // Only as far back as the client wants.
    sqlx::query("UPDATE notifications SET created_at = NOW() - INTERVAL '1 hour' WHERE id = $1")
        .bind(Uuid::parse_str(event["eventId"].as_str().unwrap()).unwrap())
        .execute(&w.pool)
        .await
        .unwrap();
    let recent = json!({ "cursor": start, "maxAgeMs": 60_000 });
    let recent = w.poll(ALICE, recent).await.unwrap();
    assert_eq!(recent["events"].as_array().unwrap().len(), 2);

    let refused = w.poll(ALICE, json!({ "cursor": "nonsense" })).await;
    assert_eq!(refused.unwrap_err()["code"], -32602);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_transaction_that_commits_late_is_not_skipped(pool: PgPool) {
    let w = World::new(pool).await;
    let ticket = w.ticket("incident", "One").await;
    let start = w.now(ALICE).await;
    let (mut stream, _) = McpEventStream::open(&w.app, ALICE, json!({ "cursor": start })).await;

    let mut late = w.pool.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO notifications
             (id, user_id, ticket_id, notification_type, title, payload, tenant_id)
         SELECT $1, $2, id, 'ticket_created', 'Late', '{}', tenant_id FROM tickets WHERE id = $3",
    )
    .bind(Uuid::now_v7())
    .bind(w.alice)
    .bind(ticket)
    .execute(&mut *late)
    .await
    .unwrap();
    w.comment(&w.bob_auth, ticket, "internal", "Early").await;

    // Delivering the comment now would move the cursor past the other notification.
    let params = json!({ "cursor": start });
    let waiting = w.poll(ALICE, params).await.unwrap();
    let assigned = |event: &Value| event["data"]["notification_type"] == "ticket_assigned";
    let events = waiting["events"].as_array().unwrap();
    assert!(events.iter().all(assigned), "{waiting}");
    assert_eq!(waiting["nextPollMs"], 1_000);

    late.commit().await.unwrap();
    let mut titles = Vec::new();
    while titles.len() < 2 {
        let event = stream.event().await;
        if !assigned(&event) {
            titles.push(event["data"]["title"].as_str().unwrap().to_string());
        }
    }
    assert_eq!(titles, ["Late", "New internal note on INC-1"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn subscriptions_are_filtered(pool: PgPool) {
    let w = World::new(pool).await;
    let start = w.now(ALICE).await;
    let one = w.ticket("incident", "One").await;
    let two = w.ticket("incident", "Two").await;
    w.comment(&w.bob_auth, one, "internal", "Note").await;
    let all = w.events(ALICE, &start, json!({}), 3).await;

    let comments = json!({ "notification_types": ["internal_comment_added"] });
    let page = w.events(ALICE, &start, comments.clone(), 1).await;
    assert_eq!(types(&page), ["internal_comment_added"]);
    for ticket in [json!(two), json!("inc-2")] {
        let page = w
            .events(ALICE, &start, json!({ "ticket": ticket }), 1)
            .await;
        assert_eq!(page["events"][0]["data"]["ticket_id"], json!(two));
    }

    // An agent that acknowledged the first event does not get it again.
    let ids = json!({ "notification_ids": [all["events"][0]["eventId"]] });
    tool(&w.app, ALICE, "mark_notifications_read", ids)
        .await
        .unwrap();
    let page = w
        .events(ALICE, &start, json!({ "unread_only": true }), 2)
        .await;
    assert_eq!(page["events"][0]["eventId"], all["events"][1]["eventId"]);

    let params = json!({ "arguments": comments });
    let (mut stream, _) = McpEventStream::open(&w.app, ALICE, params).await;
    w.ticket("incident", "Three").await;
    w.comment(&w.bob_auth, two, "internal", "Wake up").await;
    assert_eq!(stream.event().await["data"]["body"], "Wake up");

    for arguments in [
        json!({ "notification_types": ["nonsense"] }),
        json!({ "queue": "mine" }),
        json!({ "ticket": "INC-99" }),
        json!({ "ticket": Uuid::now_v7() }),
    ] {
        let params = json!({ "arguments": arguments });
        let refused = w.poll(ALICE, params).await.unwrap_err();
        assert_eq!(refused["code"], -32602, "{refused}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn a_ticket_that_cannot_be_looked_up_is_not_reported_as_missing(pool: PgPool) {
    let w = World::new(pool).await;
    let ticket = w.ticket("incident", "One").await;
    let options = (*w.pool.connect_options()).clone();
    let impatient = PgPoolOptions::new()
        .connect_with(options.options([("statement_timeout", "300")]))
        .await
        .unwrap();
    let (app, _) = common::test_app_with_public_url(impatient);

    let mut lock = w.pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE tickets IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    for ticket in [json!("INC-1"), json!(ticket)] {
        let params = json!({ "arguments": { "ticket": ticket } });
        let failed = common::mcp_poll(&app, ALICE, params).await.unwrap_err();
        assert_eq!(failed["code"], -32603, "{failed}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn notifications_restored_into_a_new_cluster_are_not_sent_again(pool: PgPool) {
    let w = World::new(pool).await;
    let start = w.now(ALICE).await;
    w.ticket("incident", "Restored").await;
    w.ticket("incident", "Recent").await;
    // As in a dump from a cluster that had counted further than this one.
    sqlx::query(
        "UPDATE notifications
         SET xact_id = (pg_current_xact_id()::text::bigint + 1000000)::text::xid8
         WHERE user_id = $1 AND body = 'Restored'",
    )
    .bind(w.alice)
    .execute(&w.pool)
    .await
    .unwrap();

    let mut conn = w.pool.acquire().await.unwrap();
    assert_eq!(reset_restored_positions(&mut conn).await.unwrap(), 1);
    assert_eq!(reset_restored_positions(&mut conn).await.unwrap(), 0);
    let page = w.events(ALICE, &start, json!({}), 1).await;
    assert_eq!(page["events"][0]["data"]["body"], "Recent");
    let position: String = sqlx::query_scalar(
        "SELECT xact_id::text FROM notifications WHERE body = 'Restored' AND user_id = $1",
    )
    .bind(w.alice)
    .fetch_one(&w.pool)
    .await
    .unwrap();
    assert_eq!(position, "0");
}

#[sqlx::test(migrations = "./migrations")]
async fn streams_end_when_the_connection_has_expired(pool: PgPool) {
    let w = World::new(pool).await;
    let (mut stream, _) = McpEventStream::open(&w.app, ALICE, json!({})).await;
    let expire = |kind: &'static str| {
        sqlx::query("UPDATE oauth_tokens SET expires_at = NOW() WHERE kind = $1")
            .bind(kind)
            .execute(&w.pool)
    };
    // The app gets a new access token when it needs one.
    expire("access").await.unwrap();
    w.ticket("incident", "One").await;
    assert_eq!(stream.event().await["data"]["body"], "One");

    expire("refresh").await.unwrap();
    w.ticket("incident", "Secret").await;
    let terminated = stream.next().await;
    assert_eq!(terminated["method"], "notifications/events/terminated");
    assert_eq!(terminated["params"]["error"]["code"], -32024);
}

#[sqlx::test(migrations = "./migrations")]
async fn requesters_get_their_own_side_and_approval_requests(pool: PgPool) {
    let w = World::new(pool).await;
    let start = w.now(REQUESTER).await;
    let inquiry = w.ticket("inquiry", "Mine").await;
    let incident = w.ticket("incident", "Not in the portal").await;
    for (ticket, visibility) in [
        (inquiry, "internal"),
        (incident, "public"),
        (inquiry, "public"),
    ] {
        w.comment(&w.bob_auth, ticket, visibility, visibility).await;
    }
    let change = w.ticket("change_request", "New router").await;
    let uri = format!("/api/v1/tickets/{change}/approvals");
    let step = json!({
        "title": "Sign-off", "approver_user_ids": [w.requester],
        "quorum_mode": "any", "gated_statuses": ["in_progress"],
    });
    let (status, step) = call(&w.app, Method::POST, &uri, Some(step), &w.alice_auth).await;
    assert_eq!(status, StatusCode::CREATED, "{step}");

    let page = w.events(REQUESTER, &start, json!({}), 3).await;
    assert_eq!(
        types(&page),
        [
            "ticket_created",
            "public_comment_added",
            "approval_requested"
        ]
    );
    let urls = page["events"].as_array().unwrap().iter();
    let urls: Vec<_> = urls.map(|event| event["data"]["url"].clone()).collect();
    let portal = "https://kinet.example.com/portal";
    assert_eq!(urls[0], format!("{portal}/tickets/{inquiry}"));
    assert_eq!(urls[2], format!("{portal}/approvals"));

    // Alice, who asked for the approval, learns of the decision.
    let (mut stream, _) = McpEventStream::open(&w.app, ALICE, json!({})).await;
    let requester = common::bearer_for(&w.state, w.requester, Role::Requester);
    let uri = format!(
        "/api/v1/portal/approvals/{}/decide",
        step["id"].as_str().unwrap()
    );
    let decision = json!({ "decision": "approve" });
    let (status, body) = call(&w.app, Method::POST, &uri, Some(decision), &requester).await;
    assert!(status.is_success(), "{status} {body}");
    let decided = stream.event().await;
    assert_eq!(decided["data"]["notification_type"], "approval_decided");

    let params = json!({ "arguments": { "notification_types": ["internal_comment_added"] } });
    let refused = w.poll(REQUESTER, params).await.unwrap_err();
    assert_eq!(refused["code"], -32024);
}

#[sqlx::test(migrations = "./migrations")]
async fn streams_end_with_access_and_with_the_server(pool: PgPool) {
    let w = World::new(pool).await;
    let params = json!({ "heartbeatMs": 1 });
    let (mut stream, active) = McpEventStream::open(&w.app, ALICE, params).await;
    assert_eq!(active["heartbeatMs"], 5_000);
    let heartbeat = stream.next().await;
    assert_eq!(heartbeat["method"], "notifications/events/heartbeat");
    assert!(heartbeat["params"]["cursor"].is_string());

    sqlx::query("DELETE FROM oauth_connections WHERE user_id = $1")
        .bind(w.alice)
        .execute(&w.pool)
        .await
        .unwrap();
    w.ticket("incident", "Secret").await;
    let terminated = stream.next().await;
    assert_eq!(terminated["method"], "notifications/events/terminated");
    assert_eq!(terminated["params"]["error"]["code"], -32024);
    let result = stream.next().await;
    assert_eq!(result["id"], 7);
    assert_eq!(result["result"]["resultType"], "complete");

    let mut streams = Vec::new();
    for _ in 0..MAX_STREAMS_PER_USER {
        streams.push(McpEventStream::open(&w.app, REQUESTER, json!({})).await.0);
    }
    let params = json!({ "name": EVENT });
    let refused = rpc(&w.app, REQUESTER, "events/stream", params).await;
    let refused = refused.unwrap_err();
    assert_eq!(refused["code"], -32025, "{refused}");
    assert_eq!(refused["data"]["max"], MAX_STREAMS_PER_USER);
    // A client that hangs up makes room.
    streams.pop();
    tokio::time::sleep(Duration::from_millis(500)).await;
    streams.push(McpEventStream::open(&w.app, REQUESTER, json!({})).await.0);

    w.state.notification_hub.close();
    for stream in &mut streams {
        assert_eq!(stream.next().await["result"]["resultType"], "complete");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn clients_discover_the_event(pool: PgPool) {
    let w = World::new(pool).await;
    let server = rpc(&w.app, ALICE, "server/discover", json!({})).await;
    let server = server.unwrap();
    let extensions = &server["capabilities"]["extensions"];
    assert!(extensions["io.modelcontextprotocol/events"].is_object());

    let list = rpc(&w.app, ALICE, "events/list", json!({})).await.unwrap();
    assert_eq!(list["events"][0]["name"], EVENT);
    assert_eq!(list["events"][0]["delivery"], json!(["push", "poll"]));

    let unknown = json!({ "name": "ticket.deleted" });
    let refused = rpc(&w.app, ALICE, "events/poll", unknown).await;
    assert_eq!(refused.unwrap_err()["code"], -32023);
    for method in ["events/subscribe", "events/nonsense"] {
        let refused = rpc(&w.app, ALICE, method, json!({ "name": EVENT })).await;
        assert_eq!(refused.unwrap_err()["code"], -32601, "{method}");
    }

    // Proxies route by the header, so it must not lie.
    let params = json!({ "name": EVENT });
    let other = "something.else";
    let response =
        common::mcp_event_request_named(&w.app, ALICE, "events/poll", other, params).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    // Older protocol versions have no events.
    let (_, _, body) = common::mcp_rpc(&w.app, Some(ALICE), "events/list", json!({})).await;
    assert_eq!(body["error"]["code"], -32601, "{body}");
}

#[sqlx::test(migrations = "./migrations")]
async fn agents_list_and_acknowledge_notifications(pool: PgPool) {
    let w = World::new(pool).await;
    let ticket = w.ticket("incident", "One").await;
    w.comment(&w.bob_auth, ticket, "internal", "Two").await;

    let list = |arguments| tool(&w.app, ALICE, "list_notifications", arguments);
    let unread = list(json!({})).await.unwrap();
    assert_eq!(unread["total"], 2, "{unread}");
    let newest = &unread["items"][0];
    assert_eq!(newest["notification_type"], "internal_comment_added");
    let url = format!("https://kinet.example.com/ops/tickets/{ticket}");
    assert_eq!(newest["url"], url);
    assert!(newest.get("path").is_none());

    let unknown = Uuid::now_v7();
    let ids = json!({ "notification_ids": [newest["id"], unknown] });
    let marked = tool(&w.app, ALICE, "mark_notifications_read", ids).await;
    assert_eq!(
        marked.unwrap(),
        json!({ "marked_read": [newest["id"]], "not_found": [unknown] })
    );
    let unread = list(json!({ "ticket": "INC-1" })).await.unwrap();
    assert_eq!(unread["items"][0]["notification_type"], "ticket_assigned");
    assert_eq!(unread["total"], 1);
    let filter = json!({ "include_read": true, "notification_types": ["internal_comment_added"] });
    let read = list(filter).await.unwrap();
    assert_eq!(read["items"][0]["read"], true);

    // The user's own inbox shows the same.
    let uri = "/api/v1/notifications";
    let (_, inbox) = call(&w.app, Method::GET, uri, None, &w.alice_auth).await;
    assert_eq!(inbox["unread_count"], 1);

    let too_many: Vec<_> = (0..51).map(|_| Uuid::now_v7()).collect();
    for ids in [json!([]), json!(too_many)] {
        let arguments = json!({ "notification_ids": ids });
        let refused = tool(&w.app, ALICE, "mark_notifications_read", arguments).await;
        assert_eq!(refused.unwrap_err()["code"], "validation_error");
    }
}
