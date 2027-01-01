//! Alert ingestion: opening, deduplicating and resolving Incidents, and managing integrations.

mod common;

use axum::http::{Method, StatusCode};
use axum::Router;
use common::{bearer_for, call, create_local_user};
use kinet_api::auth::Role;
use kinet_api::retention::run_retention_sweep;
use kinet_api::tickets::run_archive_sweep;
use serde_json::{json, Value};
use sqlx::PgPool;

const INTEGRATIONS: &str = "/api/v1/alert-integrations";
const INGEST: &str = "/api/v1/integrations/alerts";

struct Setup {
    app: Router,
    pool: PgPool,
    admin: String,
    integration: Value,
    /// `Authorization` header of the integration's key.
    key: String,
}

impl Setup {
    async fn new(pool: PgPool, source: &str) -> Self {
        let (app, state) = common::test_app(pool.clone());
        let id = create_local_user(
            &pool,
            "admin@example.com",
            "Ada Admin",
            "AdminPassword123!",
            Role::Admin,
            true,
        )
        .await;
        let admin = bearer_for(&state, id, Role::Admin);
        let body = json!({ "name": "prod alerts", "source": source });
        let (status, created) = call(&app, Method::POST, INTEGRATIONS, Some(body), &admin).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        Self {
            app,
            pool,
            admin,
            key: format!("Bearer {}", created["secret"].as_str().unwrap()),
            integration: created["integration"].clone(),
        }
    }

    async fn configure(&self, settings: Value) -> (StatusCode, Value) {
        let uri = format!(
            "{INTEGRATIONS}/{}",
            self.integration["id"].as_str().unwrap()
        );
        call(&self.app, Method::PATCH, &uri, Some(settings), &self.admin).await
    }

    /// Sends a payload and returns the results.
    async fn send(&self, payload: Value) -> Vec<Value> {
        let (status, body) = call(&self.app, Method::POST, INGEST, Some(payload), &self.key).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["results"].as_array().unwrap().clone()
    }

    /// Sends one alert in kinet's own format and returns `(outcome, ticket_key)`.
    async fn alert(&self, status: &str, severity: &str) -> (String, Value) {
        let alert = json!({
            "fingerprint": "disk", "status": status, "title": "Disk full", "severity": severity,
        });
        let result = self.send(alert).await.remove(0);
        let outcome = result["outcome"].as_str().unwrap().to_string();
        (outcome, result["ticket_key"].clone())
    }

    async fn get(&self, uri: &str) -> Value {
        let (status, body) = call(&self.app, Method::GET, uri, None, &self.admin).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn ticket(&self, key: &str) -> Value {
        let uri = format!("/api/v1/tickets/search?q=ticket_key:eq:{key}");
        self.get(&uri).await["items"][0].clone()
    }

    async fn set_status(&self, key: &str, status: &str) {
        let uri = format!(
            "/api/v1/tickets/{}",
            self.ticket(key).await["id"].as_str().unwrap()
        );
        let body = json!({ "status": status });
        let (code, body) = call(&self.app, Method::PATCH, &uri, Some(body), &self.admin).await;
        assert_eq!(code, StatusCode::OK, "{body}");
    }

    async fn comments(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT visibility || ': ' || body FROM ticket_comments ORDER BY id")
            .fetch_all(&self.pool)
            .await
            .unwrap()
    }

    async fn ticket_count(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM tickets")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

fn outcome(name: &str, key: &str) -> (String, Value) {
    (name.to_string(), json!(key))
}

fn alertmanager_alert(fingerprint: &str, status: &str) -> Value {
    json!({
        "status": status,
        "labels": { "alertname": "HighLatency", "severity": "critical", "service": "checkout" },
        "annotations": { "summary": "p99 is high", "description": "Over 2 s" },
        "startsAt": "2027-01-01T00:00:00Z",
        "endsAt": "0001-01-01T00:00:00Z",
        "generatorURL": "http://prometheus/graph",
        "fingerprint": fingerprint,
    })
}

#[sqlx::test(migrations = "./migrations")]
async fn alertmanager_alerts_open_one_incident_each(pool: PgPool) {
    let setup = Setup::new(pool, "alertmanager").await;
    let payload = json!({
        "version": "4", "status": "firing", "receiver": "kinet",
        "alerts": [alertmanager_alert("a", "firing"), alertmanager_alert("b", "firing")],
    });
    let results = setup.send(payload.clone()).await;
    let keys: Vec<&Value> = results.iter().map(|r| &r["ticket_key"]).collect();
    assert_eq!(keys, ["INC-1", "INC-2"]);

    let ticket = setup.ticket("INC-1").await;
    assert_eq!(ticket["title"], "p99 is high");
    assert_eq!(ticket["priority"], "urgent");
    assert_eq!(ticket["status"], "new");
    assert_eq!(ticket["requester_name"], "prod alerts");
    assert_eq!(
        ticket["details"],
        json!({
            "severity": "sev1", "affected_service": "checkout",
            "detected_at": "2027-01-01T00:00:00Z",
        })
    );
    // Recorded and announced like any other new ticket.
    let id = ticket["id"].as_str().unwrap();
    let logs = setup.get(&format!("/api/v1/tickets/{id}/audit-logs")).await;
    assert_eq!(logs["items"][0]["action"], "created");
    assert_eq!(logs["items"][0]["actor_display_name"], "prod alerts");
    let notified: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notifications")
        .fetch_one(&setup.pool)
        .await
        .unwrap();
    assert_eq!(notified, 2);

    for _ in 0..2 {
        for result in setup.send(payload.clone()).await {
            assert_eq!(result["outcome"], "repeated");
        }
    }
    assert_eq!(setup.ticket_count().await, 2);
    assert!(setup.comments().await.is_empty());
    let uri = format!("/api/v1/tickets/{id}/external-ref");
    let external = setup.get(&uri).await;
    assert_eq!(external["integration_name"], "prod alerts");
    assert_eq!(external["source"], "alertmanager");
    assert_eq!(external["fingerprint"], "a");
    assert_eq!(external["occurrence_count"], 3);
    assert_eq!(external["url"], "http://prometheus/graph");
    assert!(external["resolved_at"].is_null());
}

#[sqlx::test(migrations = "./migrations")]
async fn simultaneous_notifications_open_one_ticket(pool: PgPool) {
    let setup = Setup::new(pool, "generic").await;
    let (a, b, c, d) = tokio::join!(
        setup.alert("firing", "error"),
        setup.alert("firing", "error"),
        setup.alert("firing", "error"),
        setup.alert("firing", "error"),
    );
    let outcomes = [a, b, c, d];
    assert!(outcomes.iter().all(|(_, key)| key == "INC-1"));
    let created = outcomes.iter().filter(|(name, _)| name == "created");
    assert_eq!(created.count(), 1);
    assert_eq!(setup.ticket_count().await, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn news_about_an_open_ticket_becomes_internal_comments(pool: PgPool) {
    let setup = Setup::new(pool, "generic").await;
    assert_eq!(
        setup.alert("firing", "warning").await,
        outcome("created", "INC-1")
    );
    // An operator's judgement stays, whatever the tool reports later.
    let id = setup.ticket("INC-1").await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let uri = format!("/api/v1/tickets/{id}");
    let body = json!({ "priority": "low" });
    call(&setup.app, Method::PATCH, &uri, Some(body), &setup.admin).await;

    assert_eq!(
        setup.alert("firing", "critical").await,
        outcome("updated", "INC-1")
    );
    assert_eq!(
        setup.alert("firing", "critical").await,
        outcome("repeated", "INC-1")
    );
    assert_eq!(
        setup.alert("resolved", "critical").await,
        outcome("resolved", "INC-1")
    );
    assert_eq!(
        setup.alert("resolved", "critical").await,
        outcome("ignored", "INC-1")
    );
    assert_eq!(
        setup.alert("firing", "critical").await,
        outcome("updated", "INC-1")
    );
    assert_eq!(
        setup.comments().await,
        [
            "internal: The severity of the alert changed from warning to critical.",
            "internal: The alert is resolved.",
            "internal: The alert is firing again.",
        ]
    );
    let ticket = setup.ticket("INC-1").await;
    assert_eq!(
        (&ticket["priority"], &ticket["status"]),
        (&json!("low"), &json!("new"))
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn an_alert_that_fires_after_closing_gets_a_new_ticket(pool: PgPool) {
    let setup = Setup::new(pool, "generic").await;
    assert_eq!(
        setup.alert("firing", "error").await,
        outcome("created", "INC-1")
    );
    setup.set_status("INC-1", "closed").await;
    assert_eq!(
        setup.alert("firing", "error").await,
        outcome("created", "INC-2")
    );
    assert_eq!(
        setup.alert("firing", "error").await,
        outcome("repeated", "INC-2")
    );
    assert_eq!(setup.ticket("INC-1").await["status"], "closed");

    // Resolving leaves a closed ticket alone too.
    setup.set_status("INC-2", "closed").await;
    assert_eq!(
        setup.alert("resolved", "error").await,
        outcome("ignored", "INC-2")
    );
    assert!(setup.comments().await.is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn the_integration_decides_what_resolving_does(pool: PgPool) {
    let setup = Setup::new(pool, "generic").await;
    let (status, _) = setup.configure(json!({ "on_resolve": "none" })).await;
    assert_eq!(status, StatusCode::OK);
    setup.alert("firing", "error").await;
    assert_eq!(
        setup.alert("resolved", "error").await,
        outcome("resolved", "INC-1")
    );
    assert!(setup.comments().await.is_empty());
    assert_eq!(setup.ticket("INC-1").await["status"], "new");

    let settings = json!({ "on_resolve": "transition", "resolve_status": "closed" });
    let (status, updated) = setup.configure(settings).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    setup.set_status("INC-1", "in_progress").await;
    setup.alert("firing", "error").await;
    assert_eq!(
        setup.alert("resolved", "error").await,
        outcome("resolved", "INC-1")
    );
    let ticket = setup.ticket("INC-1").await;
    assert_eq!(ticket["status"], "closed");
    assert!(ticket["closed_at"].is_string());
    let uri = format!(
        "/api/v1/tickets/{}/audit-logs",
        ticket["id"].as_str().unwrap()
    );
    let log = setup.get(&uri).await["items"][0].clone();
    assert_eq!(log["action"], "status_changed");
    assert_eq!(log["actor_display_name"], "prod alerts");

    // A status that was deactivated since falls back to a comment, and the log says so.
    sqlx::query("UPDATE ticket_field_options SET is_active = FALSE WHERE option_key = 'closed'")
        .execute(&setup.pool)
        .await
        .unwrap();
    setup.alert("firing", "error").await;
    assert_eq!(
        setup.alert("resolved", "error").await,
        outcome("resolved", "INC-2")
    );
    assert_eq!(setup.ticket("INC-2").await["status"], "new");
    assert_eq!(
        setup.comments().await.last().unwrap(),
        "internal: The alert is resolved."
    );
    let logs = setup.get(&format!("{INTEGRATIONS}/logs")).await;
    assert_eq!(logs["items"][0]["outcome"], "resolved");
    assert!(logs["items"][0]["error"]
        .as_str()
        .unwrap()
        .contains("closed"));
}

#[sqlx::test(migrations = "./migrations")]
async fn alerts_that_cannot_be_processed_are_logged(pool: PgPool) {
    let setup = Setup::new(pool, "generic").await;
    let payload = json!({ "alerts": [
        { "fingerprint": "a", "title": "A", "status": "broken" },
        { "fingerprint": "b", "title": "B\u{0}", "severity": "unheard of" },
    ]});
    let results = setup.send(payload).await;
    assert_eq!(results[0]["outcome"], "failed");
    assert_eq!(results[1]["outcome"], "created");

    let (status, _) = call(
        &setup.app,
        Method::POST,
        INGEST,
        Some(json!([])),
        &setup.key,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // A field the alert cannot fill in.
    let field = json!({
        "field_key": "region", "label": "Region", "scope": "incident", "field_kind": "text",
        "is_required": true,
    });
    let uri = "/api/v1/schema/fields";
    let (status, body) = call(&setup.app, Method::POST, uri, Some(field), &setup.admin).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(
        setup.alert("firing", "error").await,
        ("failed".to_string(), Value::Null)
    );

    let logs = setup
        .get(&format!("{INTEGRATIONS}/logs?s=created_at"))
        .await;
    let errors: Vec<&str> = logs["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|log| log["error"].as_str().unwrap_or("-"))
        .collect();
    assert_eq!(errors.len(), 4);
    assert!(errors[0].contains("broken"), "{errors:?}");
    assert_eq!(errors[1], "-");
    assert!(errors[2].contains("JSON object"), "{errors:?}");
    assert!(errors[3].contains("region"), "{errors:?}");
    let failed = setup
        .get(&format!("{INTEGRATIONS}/logs?q=outcome:eq:failed"))
        .await;
    assert_eq!(failed["total"], 3);

    sqlx::query(
        "UPDATE alert_ingest_logs SET created_at = NOW() - INTERVAL '31 days'
         WHERE outcome = 'failed'",
    )
    .execute(&setup.pool)
    .await
    .unwrap();
    let stats = run_retention_sweep(&setup.pool, 90).await.unwrap();
    assert_eq!(stats.deleted_alert_logs, 3);
}

#[sqlx::test(migrations = "./migrations")]
async fn only_the_key_of_an_integration_sends_alerts(pool: PgPool) {
    let setup = Setup::new(pool, "generic").await;
    let alert = json!({ "fingerprint": "a", "title": "A" });
    // Not even an admin: nothing would say how to read the alert.
    let (status, _) = call(
        &setup.app,
        Method::POST,
        INGEST,
        Some(alert.clone()),
        &setup.admin,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let keys = "/api/v1/api-keys";
    let body = json!({ "name": "x", "scopes": ["alerts:ingest"] });
    let (status, _) = call(&setup.app, Method::POST, keys, Some(body), &setup.admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let body = json!({ "name": "x", "scopes": ["tickets:read", "tickets:write"] });
    let (_, other) = call(&setup.app, Method::POST, keys, Some(body), &setup.admin).await;
    let other = format!("Bearer {}", other["secret"].as_str().unwrap());
    let (status, _) = call(
        &setup.app,
        Method::POST,
        INGEST,
        Some(alert.clone()),
        &other,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let search = "/api/v1/tickets/search";
    let (status, _) = call(&setup.app, Method::GET, search, None, &setup.key).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Revoking the key ends the integration.
    let id = setup.integration["api_key_id"].as_str().unwrap();
    let uri = format!("{keys}/{id}/revoke");
    let (status, _) = call(&setup.app, Method::POST, &uri, None, &setup.admin).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(&setup.app, Method::POST, INGEST, Some(alert), &setup.key).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let list = setup.get(INTEGRATIONS).await;
    assert!(list["items"][0]["revoked_at"].is_string());
}

/// The key cannot read tickets, so what people wrote into one must not come back.
#[sqlx::test(migrations = "./migrations")]
async fn senders_learn_only_the_key_of_a_ticket(pool: PgPool) {
    let setup = Setup::new(pool, "generic").await;
    setup.alert("firing", "warning").await;
    let id = setup.ticket("INC-1").await["id"].clone();
    let uri = format!("/api/v1/tickets/{}", id.as_str().unwrap());
    let body = json!({
        "title": "Hush title", "description": "Hush description",
        "details": { "affected_service": "hush service" },
    });
    let (status, body) = call(&setup.app, Method::PATCH, &uri, Some(body), &setup.admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    for (status, severity, outcome) in [
        ("firing", "warning", "repeated"),
        ("firing", "critical", "updated"),
        ("resolved", "critical", "resolved"),
        ("resolved", "critical", "ignored"),
    ] {
        let alert = json!({
            "fingerprint": "disk", "status": status, "title": "Disk full", "severity": severity,
        });
        let expected = json!([{
            "fingerprint": "disk", "outcome": outcome, "ticket_id": id, "ticket_key": "INC-1",
            "error": null,
        }]);
        assert_eq!(json!(setup.send(alert).await), expected);
    }
}

/// The workbench syncs the alerts of the tickets it syncs.
#[sqlx::test(migrations = "./migrations")]
async fn the_alert_is_archived_and_reopened_with_its_ticket(pool: PgPool) {
    let setup = Setup::new(pool, "generic").await;
    setup.alert("firing", "error").await;
    setup.set_status("INC-1", "closed").await;
    sqlx::query("UPDATE tickets SET closed_at = NOW() - INTERVAL '91 days'")
        .execute(&setup.pool)
        .await
        .unwrap();
    let is_archived = || async {
        sqlx::query_scalar::<_, bool>("SELECT is_archived FROM ticket_external_refs")
            .fetch_one(&setup.pool)
            .await
            .unwrap()
    };
    assert!(!is_archived().await);
    run_archive_sweep(&setup.pool, 90).await.unwrap();
    assert!(is_archived().await);

    let id = setup.ticket("INC-1").await["id"].clone();
    let uri = format!("/api/v1/tickets/{}", id.as_str().unwrap());
    let external = setup.get(&format!("{uri}/external-ref")).await;
    assert_eq!(external["fingerprint"], "disk");
    let reopen = format!("{uri}/reopen");
    let (status, _) = call(&setup.app, Method::POST, &reopen, None, &setup.admin).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!is_archived().await);
}

#[sqlx::test(migrations = "./migrations")]
async fn settings_are_validated_and_logged(pool: PgPool) {
    let setup = Setup::new(pool, "generic").await;
    let map = &setup.integration["severity_map"];
    assert_eq!(
        map["critical"],
        json!({ "priority": "urgent", "severity": "sev1" })
    );
    assert_eq!(setup.integration["on_resolve"], "comment");

    for bad in [
        json!({ "on_resolve": "transition" }),
        json!({ "on_resolve": "transition", "resolve_status": "deployed" }),
        json!({ "on_resolve": "comment", "resolve_status": "closed" }),
        json!({ "severity_map": { "x": { "priority": "nope" } } }),
        json!({ "severity_map": { "x": { "severity": "sev9" } } }),
        json!({ "severity_map": { " ": {} } }),
    ] {
        assert_eq!(
            setup.configure(bad.clone()).await.0,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }

    let settings = json!({ "severity_map": { " Page ": { "priority": "high" } } });
    let (status, updated) = setup.configure(settings).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(
        updated["severity_map"],
        json!({ "page": { "priority": "high", "severity": null } })
    );
    setup.alert("firing", "PAGE").await;
    assert_eq!(setup.ticket("INC-1").await["priority"], "high");

    let history = setup.get("/api/v1/api-keys/audit-logs").await;
    assert_eq!(history["items"][0]["action"], "updated");
    assert_eq!(history["items"][0]["api_key_name"], "prod alerts");
}
