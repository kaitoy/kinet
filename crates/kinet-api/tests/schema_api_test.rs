mod common;

use kinet_api::auth::Role;
use kinet_api::domain::TicketType;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrations = "./migrations")]
async fn migration_seeds_builtin_fields_options_and_drops_priority_check(pool: PgPool) {
    // 1. Static tickets_priority_check constraint must be removed.
    let has_priority_check: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1
             FROM pg_constraint c
             JOIN pg_class t ON t.oid = c.conrelid
             WHERE t.relname = 'tickets'
               AND c.conname = 'tickets_priority_check'
         )",
    )
    .fetch_one(&pool)
    .await
    .expect("query pg_constraint");
    assert!(
        !has_priority_check,
        "tickets_priority_check should be dropped by 0005 migration"
    );

    // 2. Verify seeded ticket_field_definitions counts and metadata.
    let (priority_count, status_count, detail_count): (i64, i64, i64) = sqlx::query_as(
        "SELECT
             COUNT(*) FILTER (WHERE storage_kind = 'priority'),
             COUNT(*) FILTER (WHERE storage_kind = 'status'),
             COUNT(*) FILTER (WHERE storage_kind = 'detail')
         FROM ticket_field_definitions",
    )
    .fetch_one(&pool)
    .await
    .expect("count field definitions");
    assert_eq!(priority_count, 1);
    assert_eq!(status_count, 6);
    assert_eq!(detail_count, 24);

    // Priority definition defaults & flags
    let (prio_scope, prio_system, prio_required, prio_req_vis, prio_default): (
        String,
        bool,
        bool,
        bool,
        Option<Value>,
    ) = sqlx::query_as(
        "SELECT scope, is_system, is_required, requester_visible, default_value
         FROM ticket_field_definitions
         WHERE storage_kind = 'priority'",
    )
    .fetch_one(&pool)
    .await
    .expect("fetch priority definition");
    assert_eq!(prio_scope, "global");
    assert!(prio_system);
    assert!(prio_required);
    assert!(prio_req_vis);
    assert_eq!(prio_default, Some(json!("medium")));

    // All detail definitions are non-system with NULL default_value
    let bad_detail_defaults: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)
         FROM ticket_field_definitions
         WHERE storage_kind = 'detail'
           AND (is_system = TRUE OR default_value IS NOT NULL)",
    )
    .fetch_one(&pool)
    .await
    .expect("check detail defaults");
    assert_eq!(bad_detail_defaults, 0);

    // Requester-visible detail fields match exact seeded set
    let mut visible_details: Vec<(String, String)> = sqlx::query_as(
        "SELECT scope, field_key
         FROM ticket_field_definitions
         WHERE storage_kind = 'detail' AND requester_visible = TRUE
         ORDER BY scope, field_key",
    )
    .fetch_all(&pool)
    .await
    .expect("fetch requester_visible details");
    visible_details.sort();
    assert_eq!(
        visible_details,
        vec![
            ("inquiry".to_string(), "category".to_string()),
            ("inquiry".to_string(), "channel".to_string()),
            ("request".to_string(), "request_category".to_string()),
            ("request".to_string(), "requested_due_at".to_string()),
            ("request".to_string(), "target_system".to_string()),
        ]
    );

    // 3. Verify priority options
    let prio_options: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT o.option_key, o.description
         FROM ticket_field_options o
         JOIN ticket_field_definitions f ON f.id = o.field_definition_id
         WHERE f.storage_kind = 'priority'
         ORDER BY o.display_order ASC",
    )
    .fetch_all(&pool)
    .await
    .expect("fetch priority options");
    assert_eq!(
        prio_options
            .iter()
            .map(|(k, _)| k.as_str())
            .collect::<Vec<_>>(),
        vec!["urgent", "high", "medium", "low"]
    );
    assert!(prio_options
        .iter()
        .all(|(_, desc)| desc.as_deref().is_some_and(|d| !d.trim().is_empty())));

    // 4. Verify status options match TicketType open/closed/initial/reopen definitions
    for tt in [
        TicketType::Incident,
        TicketType::ChangeRequest,
        TicketType::Inquiry,
        TicketType::Problem,
        TicketType::Release,
        TicketType::Request,
    ] {
        let rows: Vec<(String, bool, bool, bool)> = sqlx::query_as(
            "SELECT o.option_key, o.is_closed, o.is_initial, o.is_reopen_target
             FROM ticket_field_options o
             JOIN ticket_field_definitions f ON f.id = o.field_definition_id
             WHERE f.storage_kind = 'status' AND f.scope = $1
             ORDER BY o.display_order ASC",
        )
        .bind(tt.as_str())
        .fetch_all(&pool)
        .await
        .expect("fetch status options");

        let open: Vec<&str> = rows
            .iter()
            .filter(|(_, closed, _, _)| !closed)
            .map(|(k, _, _, _)| k.as_str())
            .collect();
        let closed: Vec<&str> = rows
            .iter()
            .filter(|(_, closed, _, _)| *closed)
            .map(|(k, _, _, _)| k.as_str())
            .collect();
        let initial: Vec<&str> = rows
            .iter()
            .filter(|(_, _, init, _)| *init)
            .map(|(k, _, _, _)| k.as_str())
            .collect();
        let reopen: Vec<&str> = rows
            .iter()
            .filter(|(_, _, _, rep)| *rep)
            .map(|(k, _, _, _)| k.as_str())
            .collect();

        assert_eq!(open, tt.open_statuses(), "open statuses for {tt}");
        assert_eq!(closed, tt.closed_statuses(), "closed statuses for {tt}");
        assert_eq!(
            initial,
            vec![tt.default_initial_status()],
            "initial status for {tt}"
        );
        assert_eq!(
            reopen,
            vec![tt.reopen_target_status()],
            "reopen status for {tt}"
        );
    }

    // 5. Verify seeded select detail field options and descriptions
    for (scope, field_key, expected_opts) in [
        ("incident", "severity", vec!["sev1", "sev2", "sev3", "sev4"]),
        (
            "change_request",
            "change_type",
            vec!["standard", "normal", "emergency"],
        ),
        ("change_request", "risk_level", vec!["low", "medium", "high"]),
        (
            "inquiry",
            "channel",
            vec!["portal", "email", "chat", "phone"],
        ),
    ] {
        let rows: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT o.option_key, o.description
             FROM ticket_field_options o
             JOIN ticket_field_definitions f ON f.id = o.field_definition_id
             WHERE f.scope = $1 AND f.field_key = $2
             ORDER BY o.display_order ASC",
        )
        .bind(scope)
        .bind(field_key)
        .fetch_all(&pool)
        .await
        .expect("fetch detail field options");
        assert_eq!(
            rows.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            expected_opts,
            "options for {scope}.{field_key}"
        );
        assert!(rows
            .iter()
            .all(|(_, desc)| desc.as_deref().is_some_and(|d| !d.trim().is_empty())));
    }

    // 6. Verify schema_audit_logs table accepts inserts
    let admin_id = common::create_local_user(
        &pool,
        "schema-seed-admin@kinet.local",
        "Schema Admin",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    sqlx::query(
        "INSERT INTO schema_audit_logs (id, actor_id, entity_type, entity_id, action, diffs)
         VALUES ($1, $2, 'field_definition', $3, 'field_created', $4)",
    )
    .bind(Uuid::now_v7())
    .bind(admin_id)
    .bind(Uuid::now_v7())
    .bind(json!({"field_key": {"before": null, "after": "test"}}))
    .execute(&pool)
    .await
    .expect("insert into schema_audit_logs");
}
