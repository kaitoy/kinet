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

use axum::http::{Method, StatusCode};

async fn insert_test_ticket(
    pool: &PgPool,
    ticket_key: &str,
    ticket_type: &str,
    status: &str,
    priority: &str,
    requester_id: Uuid,
    details: Value,
    is_archived: bool,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tickets (
             id, ticket_key, ticket_type, title, description, status, priority,
             requester_id, details, version, is_archived, closed_at
         )
         VALUES ($1, $2, $3, 'Test Ticket', '', $4, $5, $6, $7, 1, $8,
                 CASE WHEN $8 THEN NOW() ELSE NULL END)",
    )
    .bind(id)
    .bind(ticket_key)
    .bind(ticket_type)
    .bind(status)
    .bind(priority)
    .bind(requester_id)
    .bind(details)
    .bind(is_archived)
    .execute(pool)
    .await
    .expect("insert test ticket");
    id
}

#[sqlx::test(migrations = "./migrations")]
async fn schema_rbac_and_portal_filtering(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin-rbac@kinet.local",
        "Admin User",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    let op_id = common::create_local_user(
        &pool,
        "op-rbac@kinet.local",
        "Operator User",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req-rbac@kinet.local",
        "Requester User",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;

    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);
    let op_auth = common::bearer_for(&state, op_id, Role::Operator);
    let req_auth = common::bearer_for(&state, req_id, Role::Requester);

    // Operator can read full schema, but cannot mutate or read audit logs or portal schema.
    let (st, _, body) = common::read_response_json(
        common::send_request(&app, Method::GET, "/api/v1/schema", None, Some(&op_auth), None).await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "operator GET /api/v1/schema: {body}");
    assert_eq!(body["fields"].as_array().unwrap().len(), 31);

    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "blocked_op_field",
                "label": "Blocked",
                "scope": "global",
                "field_kind": "text"
            })),
            Some(&op_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/schema/audit-logs",
            None,
            Some(&op_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Requester is forbidden from /api/v1/schema and admin mutations, allowed on /api/v1/portal/schema.
    let (st, _, _) = common::read_response_json(
        common::send_request(&app, Method::GET, "/api/v1/schema", None, Some(&req_auth), None)
            .await,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Admin adds a hidden inquiry field to prove portal schema excludes requester_visible=false fields.
    let (st, _, hidden_created) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "internal_triage_code",
                "label": "Internal Triage Code",
                "scope": "inquiry",
                "field_kind": "text",
                "requester_visible": false
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create hidden field: {hidden_created}");

    let (st, _, portal_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/portal/schema",
            None,
            Some(&req_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "GET /api/v1/portal/schema: {portal_body}");
    let portal_fields = portal_body["fields"].as_array().unwrap();
    // 1 priority + 2 statuses (inquiry, request) + 5 seeded requester_visible details = 8
    assert_eq!(portal_fields.len(), 8);
    assert!(!portal_fields
        .iter()
        .any(|f| f["field_key"] == "internal_triage_code"));
    assert!(!portal_fields.iter().any(|f| f["scope"] == "incident"));
}

#[sqlx::test(migrations = "./migrations")]
async fn schema_field_crud_reorder_safe_delete_and_audit(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin-field@kinet.local",
        "Schema Admin",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    // Create global select field with initial options
    let (st, _, tier_field) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "customer_tier",
                "label": "Customer Tier",
                "scope": "global",
                "field_kind": "select",
                "is_required": false,
                "default_value": "silver",
                "requester_visible": true,
                "options": [
                    { "option_key": "gold", "label": "Gold", "description": "Enterprise tier" },
                    { "option_key": "silver", "label": "Silver", "description": "Standard tier" }
                ]
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create customer_tier: {tier_field}");
    let tier_id = tier_field["id"].as_str().unwrap().to_string();
    assert_eq!(tier_field["options"].as_array().unwrap().len(), 2);

    // Reject per-type field colliding with existing global key -> 409
    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "customer_tier",
                "label": "Duplicate",
                "scope": "incident",
                "field_kind": "text"
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // Reject reserved column key -> 400
    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "status",
                "label": "Bad",
                "scope": "global",
                "field_kind": "text"
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Create unused per-type number field on incident
    let (st, _, sla_field) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "sla_hours",
                "label": "SLA Hours",
                "scope": "incident",
                "field_kind": "number",
                "default_value": 4
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create sla_hours: {sla_field}");
    let sla_id = sla_field["id"].as_str().unwrap().to_string();

    // Update label and required flag
    let (st, _, updated_sla) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/fields/{sla_id}"),
            Some(json!({
                "label": "Target SLA Hours",
                "is_required": true
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "patch sla_hours: {updated_sla}");
    assert_eq!(updated_sla["label"], "Target SLA Hours");
    assert_eq!(updated_sla["is_required"], true);

    // Reorder incident fields: move sla_hours to the front
    let (st, _, full_schema) = common::read_response_json(
        common::send_request(&app, Method::GET, "/api/v1/schema", None, Some(&admin_auth), None)
            .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let mut incident_ids: Vec<String> = full_schema["fields"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["scope"] == "incident")
        .map(|f| f["id"].as_str().unwrap().to_string())
        .collect();
    let pos = incident_ids.iter().position(|id| id == &sla_id).unwrap();
    incident_ids.remove(pos);
    incident_ids.insert(0, sla_id.clone());

    let (st, _, reordered) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields/reorder",
            Some(json!({ "scope": "incident", "field_ids": incident_ids })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "reorder fields: {reordered}");
    let first_inc = reordered["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["scope"] == "incident")
        .unwrap();
    assert_eq!(first_inc["id"], sla_id);

    // System priority field cannot be deactivated or deleted
    let prio_id = full_schema["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["storage_kind"] == "priority")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/fields/{prio_id}"),
            Some(json!({ "is_active": false })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::DELETE,
            &format!("/api/v1/schema/fields/{prio_id}"),
            None,
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Unused custom field hard-deletes -> 204
    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::DELETE,
            &format!("/api/v1/schema/fields/{sla_id}"),
            None,
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);

    // Custom field used ONLY by an archived ticket -> DELETE returns 409 Conflict, deactivate returns 200
    insert_test_ticket(
        &pool,
        "INC-9001",
        "incident",
        "closed",
        "medium",
        admin_id,
        json!({ "customer_tier": "gold" }),
        true,
    )
    .await;

    let (st, _, del_conflict) = common::read_response_json(
        common::send_request(
            &app,
            Method::DELETE,
            &format!("/api/v1/schema/fields/{tier_id}"),
            None,
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "archived ref delete: {del_conflict}");

    let (st, _, deactivated) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/fields/{tier_id}"),
            Some(json!({ "is_active": false })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "deactivate field: {deactivated}");
    assert_eq!(deactivated["is_active"], false);

    // Audit logs recorded all actions
    let (st, _, audit_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/schema/audit-logs?limit=50&offset=0",
            None,
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "audit logs: {audit_body}");
    let actions: Vec<&str> = audit_body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["action"].as_str().unwrap())
        .collect();
    assert!(actions.contains(&"field_created"));
    assert!(actions.contains(&"field_updated"));
    assert!(actions.contains(&"field_reordered"));
    assert!(actions.contains(&"field_deleted"));
    assert!(actions.contains(&"field_deactivated"));
    assert_eq!(audit_body["items"][0]["actor_display_name"], "Schema Admin");
}

#[sqlx::test(migrations = "./migrations")]
async fn schema_option_crud_workflow_invariants_and_archived_guards(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin-opt@kinet.local",
        "Option Admin",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    let (_, _, schema) = common::read_response_json(
        common::send_request(&app, Method::GET, "/api/v1/schema", None, Some(&admin_auth), None)
            .await,
    )
    .await;
    let fields = schema["fields"].as_array().unwrap();
    let prio_field = fields.iter().find(|f| f["storage_kind"] == "priority").unwrap();
    let prio_id = prio_field["id"].as_str().unwrap();
    let medium_id = prio_field["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["option_key"] == "medium")
        .unwrap()["id"]
        .as_str()
        .unwrap();

    // Deactivating default priority `medium` auto-updates priority.default_value to first active (`urgent`)
    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/options/{medium_id}"),
            Some(json!({ "is_active": false })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (_, _, after_prio) = common::read_response_json(
        common::send_request(&app, Method::GET, "/api/v1/schema", None, Some(&admin_auth), None)
            .await,
    )
    .await;
    let updated_prio = after_prio["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == prio_id)
        .unwrap();
    assert_eq!(updated_prio["default_value"], "urgent");

    // Incident status workflow invariants & atomic flag transfer
    let inc_status = fields
        .iter()
        .find(|f| f["storage_kind"] == "status" && f["scope"] == "incident")
        .unwrap();
    let inc_status_id = inc_status["id"].as_str().unwrap();
    let inc_opts = inc_status["options"].as_array().unwrap();
    let triaged_id = inc_opts
        .iter()
        .find(|o| o["option_key"] == "triaged")
        .unwrap()["id"]
        .as_str()
        .unwrap();

    // Atomic initial flag transfer on POST new status
    let (st, _, intake_opt) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/schema/fields/{inc_status_id}/options"),
            Some(json!({
                "option_key": "intake",
                "label": "Intake",
                "is_closed": false,
                "is_initial": true
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "atomic initial transfer: {intake_opt}");
    assert_eq!(intake_opt["is_initial"], true);
    let intake_id = intake_opt["id"].as_str().unwrap();

    // Atomic reopen_target transfer on PATCH existing open status
    let (st, _, patched_triaged) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/options/{triaged_id}"),
            Some(json!({ "is_reopen_target": true })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "atomic reopen transfer: {patched_triaged}");
    assert_eq!(patched_triaged["is_reopen_target"], true);

    // Reject directly unsetting is_initial -> 400
    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/options/{intake_id}"),
            Some(json!({ "is_initial": false })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Reject deactivating current initial status -> 400
    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/options/{intake_id}"),
            Some(json!({ "is_active": false })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Create custom closed status `archived_done`, attach an ARCHIVED ticket to it ->
    // DELETE returns 409 AND flipping is_closed -> false returns 409!
    let (st, _, archived_done) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/schema/fields/{inc_status_id}/options"),
            Some(json!({
                "option_key": "archived_done",
                "label": "Archived Done",
                "is_closed": true
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let archived_done_id = archived_done["id"].as_str().unwrap();

    insert_test_ticket(
        &pool,
        "INC-9002",
        "incident",
        "archived_done",
        "urgent",
        admin_id,
        json!({}),
        true,
    )
    .await;

    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::DELETE,
            &format!("/api/v1/schema/options/{archived_done_id}"),
            None,
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/options/{archived_done_id}"),
            Some(json!({ "is_closed": false })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // Unused closed status can flip is_closed and be hard-deleted -> 204
    let (st, _, unused_closed) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/schema/fields/{inc_status_id}/options"),
            Some(json!({
                "option_key": "temp_closed",
                "label": "Temp Closed",
                "is_closed": true
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let unused_closed_id = unused_closed["id"].as_str().unwrap();

    let (st, _, flipped) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/options/{unused_closed_id}"),
            Some(json!({ "is_closed": false })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "flip unused is_closed: {flipped}");
    assert_eq!(flipped["is_closed"], false);

    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::DELETE,
            &format!("/api/v1/schema/options/{unused_closed_id}"),
            None,
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
}
