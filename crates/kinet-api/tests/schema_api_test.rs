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
        (
            "change_request",
            "risk_level",
            vec!["low", "medium", "high"],
        ),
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
        "INSERT INTO schema_audit_logs (id, actor_id, entity_type, entity_id, action, diffs, tenant_id)
         VALUES ($1, $2, 'field_definition', $3, 'field_created', $4, '01950000-0000-7000-8000-000000000001')",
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

#[allow(clippy::too_many_arguments)]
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
             requester_id, details, version, is_archived, closed_at, tenant_id
         )
         VALUES ($1, $2, $3, 'Test Ticket', '', $4, $5, $6, $7, 1, $8,
                 CASE WHEN $8 THEN NOW() ELSE NULL END, '01950000-0000-7000-8000-000000000001')",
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
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/schema",
            None,
            Some(&op_auth),
            None,
        )
        .await,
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
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/schema",
            None,
            Some(&req_auth),
            None,
        )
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
    assert_eq!(
        st,
        StatusCode::CREATED,
        "create hidden field: {hidden_created}"
    );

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
    assert_eq!(
        st,
        StatusCode::OK,
        "GET /api/v1/portal/schema: {portal_body}"
    );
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
    assert_eq!(
        st,
        StatusCode::CREATED,
        "create customer_tier: {tier_field}"
    );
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
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/schema",
            None,
            Some(&admin_auth),
            None,
        )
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
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "archived ref delete: {del_conflict}"
    );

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
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/schema",
            None,
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    let fields = schema["fields"].as_array().unwrap();
    let prio_field = fields
        .iter()
        .find(|f| f["storage_kind"] == "priority")
        .unwrap();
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
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/schema",
            None,
            Some(&admin_auth),
            None,
        )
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
    assert_eq!(
        st,
        StatusCode::CREATED,
        "atomic initial transfer: {intake_opt}"
    );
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
    assert_eq!(
        st,
        StatusCode::OK,
        "atomic reopen transfer: {patched_triaged}"
    );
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

#[sqlx::test(migrations = "./migrations")]
async fn dynamic_sync_upload_put_patch_grandfathering_and_reopen(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin-dyn@kinet.local",
        "Dyn Admin",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    let op_id = common::create_local_user(
        &pool,
        "op-dyn@kinet.local",
        "Dyn Op",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);
    let op_auth = common::bearer_for(&state, op_id, Role::Operator);

    let (_, _, schema) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/schema",
            None,
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    let fields = schema["fields"].as_array().unwrap();
    let prio_id = fields
        .iter()
        .find(|f| f["storage_kind"] == "priority")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let inc_status_id = fields
        .iter()
        .find(|f| f["storage_kind"] == "status" && f["scope"] == "incident")
        .unwrap()["id"]
        .as_str()
        .unwrap();

    // Add custom priority `p0_blocker`, custom statuses `triage_hold` & `awaiting_vendor` (reopen target)
    let (st, _, p0_opt) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/schema/fields/{prio_id}/options"),
            Some(json!({ "option_key": "p0_blocker", "label": "P0 Blocker" })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let p0_id = p0_opt["id"].as_str().unwrap();

    let (st, _, hold_opt) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/schema/fields/{inc_status_id}/options"),
            Some(
                json!({ "option_key": "triage_hold", "label": "Triage Hold", "is_closed": false }),
            ),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let hold_id = hold_opt["id"].as_str().unwrap();

    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/schema/fields/{inc_status_id}/options"),
            Some(json!({
                "option_key": "awaiting_vendor",
                "label": "Awaiting Vendor",
                "is_closed": false,
                "is_reopen_target": true
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    // Add custom global number, boolean, multi_select, and incident text field with default
    let (st, _, sla_field) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "sla_hours",
                "label": "SLA Hours",
                "scope": "global",
                "field_kind": "number"
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sla_id = sla_field["id"].as_str().unwrap();

    for payload in [
        json!({
            "field_key": "escalated",
            "label": "Escalated",
            "scope": "global",
            "field_kind": "boolean"
        }),
        json!({
            "field_key": "tags",
            "label": "Tags",
            "scope": "global",
            "field_kind": "multi_select",
            "options": [
                { "option_key": "billing", "label": "Billing" },
                { "option_key": "security", "label": "Security" }
            ]
        }),
        json!({
            "field_key": "runbook_url",
            "label": "Runbook URL",
            "scope": "incident",
            "field_kind": "text",
            "default_value": "https://runbooks.local/default"
        }),
    ] {
        let (st, _, body) = common::read_response_json(
            common::send_request(
                &app,
                Method::POST,
                "/api/v1/schema/fields",
                Some(payload),
                Some(&admin_auth),
                None,
            )
            .await,
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create custom field: {body}");
    }

    // Operator creates incident via sync/upload PUT using custom priority, status, and typed fields
    let ticket_id = Uuid::now_v7();
    let (st, _, put_body) = common::read_response_json(
        common::send_request(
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
                        "title": "Checkout 503 storm",
                        "status": "triage_hold",
                        "priority": "p0_blocker",
                        "requester_id": op_id,
                        "details": {
                            "sla_hours": 2.5,
                            "escalated": true,
                            "tags": ["billing"]
                        }
                    }
                }]
            })),
            Some(&op_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "PUT custom incident: {put_body}");

    let stored_details: Value = sqlx::query_scalar("SELECT details FROM tickets WHERE id = $1")
        .bind(ticket_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored_details["sla_hours"], json!(2.5));
    assert_eq!(stored_details["escalated"], json!(true));
    assert_eq!(stored_details["tags"], json!(["billing"]));
    assert_eq!(
        stored_details["runbook_url"],
        json!("https://runbooks.local/default")
    );

    // Admin deactivates p0_blocker and triage_hold, marks sla_hours required, and adds a new required field
    assert_eq!(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/options/{p0_id}"),
            Some(json!({ "is_active": false })),
            Some(&admin_auth),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/options/{hold_id}"),
            Some(json!({ "is_active": false })),
            Some(&admin_auth),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/fields/{sla_id}"),
            Some(json!({ "is_required": true })),
            Some(&admin_auth),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "incident_commander",
                "label": "Incident Commander",
                "scope": "incident",
                "field_kind": "text",
                "is_required": true
            })),
            Some(&admin_auth),
            None,
        )
        .await
        .status(),
        StatusCode::CREATED
    );

    // New ticket missing required incident_commander -> 400
    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(json!({
                "ops": [{
                    "op": "PUT",
                    "table": "tickets",
                    "id": Uuid::now_v7(),
                    "data": {
                        "ticket_type": "incident",
                        "title": "Missing required field",
                        "requester_id": op_id,
                        "details": { "sla_hours": 1 }
                    }
                }]
            })),
            Some(&op_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // PATCH title on existing ticket with grandfathered inactive priority/status & missing new required field -> 200
    let (st, _, patch_ok) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(json!({
                "ops": [{
                    "op": "PATCH",
                    "table": "tickets",
                    "id": ticket_id,
                    "expected_version": 1,
                    "data": { "title": "Checkout 503 storm (updated)" }
                }]
            })),
            Some(&op_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "PATCH grandfathered ticket: {patch_ok}");

    // Clearing an already-populated required field (`sla_hours: null`) -> 400
    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(json!({
                "ops": [{
                    "op": "PATCH",
                    "table": "tickets",
                    "id": ticket_id,
                    "expected_version": 2,
                    "data": { "details": { "sla_hours": null } }
                }]
            })),
            Some(&op_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Close ticket and reopen -> transitions to custom reopen target `awaiting_vendor`
    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(json!({
                "ops": [{
                    "op": "PATCH",
                    "table": "tickets",
                    "id": ticket_id,
                    "expected_version": 2,
                    "data": { "status": "closed" }
                }]
            })),
            Some(&op_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _, reopened) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/tickets/{ticket_id}/reopen"),
            None,
            Some(&op_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "reopen custom target: {reopened}");
    assert_eq!(reopened["status"], "awaiting_vendor");
}

#[sqlx::test(migrations = "./migrations")]
async fn dynamic_portal_privacy_workflow_and_search(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin-portal-dyn@kinet.local",
        "Portal Admin",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    let op_id = common::create_local_user(
        &pool,
        "op-portal-dyn@kinet.local",
        "Portal Op",
        "Password123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req-portal-dyn@kinet.local",
        "Portal Req",
        "Password123!",
        Role::Requester,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);
    let op_auth = common::bearer_for(&state, op_id, Role::Operator);
    let req_auth = common::bearer_for(&state, req_id, Role::Requester);

    let (_, _, schema) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/schema",
            None,
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    let fields = schema["fields"].as_array().unwrap();
    let prio_id = fields
        .iter()
        .find(|f| f["storage_kind"] == "priority")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let inq_status_id = fields
        .iter()
        .find(|f| f["storage_kind"] == "status" && f["scope"] == "inquiry")
        .unwrap()["id"]
        .as_str()
        .unwrap();

    // Add custom priority `vip`, custom initial status `intake`, hidden field `internal_cost`, visible required field `department`
    let (_, _, vip_opt) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/schema/fields/{prio_id}/options"),
            Some(json!({ "option_key": "vip", "label": "VIP" })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    let vip_id = vip_opt["id"].as_str().unwrap();

    assert_eq!(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/schema/fields/{inq_status_id}/options"),
            Some(json!({
                "option_key": "intake",
                "label": "Intake",
                "is_closed": false,
                "is_initial": true
            })),
            Some(&admin_auth),
            None,
        )
        .await
        .status(),
        StatusCode::CREATED
    );
    assert_eq!(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "internal_cost",
                "label": "Internal Cost",
                "scope": "inquiry",
                "field_kind": "text",
                "requester_visible": false
            })),
            Some(&admin_auth),
            None,
        )
        .await
        .status(),
        StatusCode::CREATED
    );
    assert_eq!(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "department",
                "label": "Department",
                "scope": "inquiry",
                "field_kind": "text",
                "is_required": true,
                "requester_visible": true
            })),
            Some(&admin_auth),
            None,
        )
        .await
        .status(),
        StatusCode::CREATED
    );

    // Submitting hidden operator-only field -> 400
    assert_eq!(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/portal/tickets",
            Some(json!({
                "ticket_type": "inquiry",
                "title": "Hidden inject",
                "details": { "department": "finance", "internal_cost": "500" }
            })),
            Some(&req_auth),
            None,
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );

    // Missing required visible field -> 400
    assert_eq!(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/portal/tickets",
            Some(json!({
                "ticket_type": "inquiry",
                "title": "Missing dept",
                "details": {}
            })),
            Some(&req_auth),
            None,
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );

    // Valid portal create uses custom initial status `intake` and custom priority `vip`
    let (st, _, created) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/portal/tickets",
            Some(json!({
                "ticket_type": "inquiry",
                "title": "Billing question",
                "priority": "vip",
                "details": { "department": "finance" }
            })),
            Some(&req_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "portal create: {created}");
    assert_eq!(created["status"], "intake");
    assert_eq!(created["priority"], "vip");
    assert_eq!(
        created["details"],
        json!({ "department": "finance", "channel": "portal" })
    );
    let ticket_id = created["id"].as_str().unwrap();

    // Operator sets internal_cost via sync/upload PATCH
    let (st, _, op_patch) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/sync/upload",
            Some(json!({
                "ops": [{
                    "op": "PATCH",
                    "table": "tickets",
                    "id": ticket_id,
                    "expected_version": 1,
                    "data": { "details": { "internal_cost": "999" } }
                }]
            })),
            Some(&op_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "op set internal_cost: {op_patch}");

    // Portal list, detail, and cancel NEVER leak `internal_cost`
    let (st, _, list_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/portal/tickets",
            None,
            Some(&req_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(list_body["items"][0]["details"]
        .get("internal_cost")
        .is_none());
    assert_eq!(list_body["items"][0]["details"]["department"], "finance");

    let (st, _, detail_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            &format!("/api/v1/portal/tickets/{ticket_id}"),
            None,
            Some(&req_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(detail_body["ticket"]["details"]
        .get("internal_cost")
        .is_none());

    // Cancel from custom initial status `intake` succeeds and strips `internal_cost`
    let (st, _, cancelled) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/portal/tickets/{ticket_id}/cancel"),
            None,
            Some(&req_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "cancel custom initial: {cancelled}");
    assert_eq!(cancelled["status"], "cancelled");
    assert!(cancelled["details"].get("internal_cost").is_none());

    // Deactivate `vip` priority and verify archive search still finds tickets with `?priority=vip`
    assert_eq!(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/options/{vip_id}"),
            Some(json!({ "is_active": false })),
            Some(&admin_auth),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );

    let (st, _, search_ok) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/tickets/search?q=priority:eq:vip",
            None,
            Some(&op_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "search custom/deactivated priority: {search_ok}"
    );
    assert_eq!(search_ok["total"], 1);

    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/tickets/search?q=priority:eq:no_such_priority",
            None,
            Some(&op_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = "./migrations")]
async fn dynamic_decision_api_suggestions_uses_custom_options(pool: PgPool) {
    use axum::routing::post as axum_post;
    use axum::{Json as AxumJson, Router as AxumRouter};
    use kinet_api::config::{Config, DecisionApiConfig, DecisionApiProvider, DecisionContextField};
    use std::sync::{Arc, Mutex};

    let captured_body: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
    let captured_clone = Arc::clone(&captured_body);

    let mock_router = AxumRouter::new().route(
        "/v1/systemone",
        axum_post(move |AxumJson(payload): AxumJson<Value>| {
            let captured = Arc::clone(&captured_clone);
            async move {
                *captured.lock().unwrap() = Some(payload);
                AxumJson(json!({
                    "answers": {
                        "priority": { "choice": "p0_blocker", "probabilities": { "p0_blocker": 0.91 } },
                        "detail__component": { "choice": "api", "probabilities": { "api": 0.87 } }
                    }
                }))
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let mut cfg = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    cfg.decision_api = Some(DecisionApiConfig {
        provider: DecisionApiProvider::Jev,
        endpoint_url: format!("http://{addr}/v1/systemone"),
        api_key: None,
        model: "jev-latest".to_string(),
        timeout_ms: 5000,
        auth_header: "Authorization".to_string(),
        context_field: DecisionContextField::State,
    });
    let (app, state) = common::test_app_with_config(pool.clone(), cfg);

    let admin_id = common::create_local_user(
        &pool,
        "admin-sug@kinet.local",
        "Sug Admin",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    let (_, _, schema) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/schema",
            None,
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    let prio_id = schema["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["storage_kind"] == "priority")
        .unwrap()["id"]
        .as_str()
        .unwrap();

    assert_eq!(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/schema/fields/{prio_id}/options"),
            Some(json!({
                "option_key": "p0_blocker",
                "label": "P0 Blocker",
                "description": "Total production blackout."
            })),
            Some(&admin_auth),
            None,
        )
        .await
        .status(),
        StatusCode::CREATED
    );
    assert_eq!(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "component",
                "label": "Component",
                "scope": "incident",
                "field_kind": "select",
                "options": [
                    { "option_key": "api", "label": "API", "description": "Backend REST API" },
                    { "option_key": "web", "label": "Web", "description": "Frontend SPA" }
                ]
            })),
            Some(&admin_auth),
            None,
        )
        .await
        .status(),
        StatusCode::CREATED
    );

    let ticket_id = insert_test_ticket(
        &pool,
        "INC-9010",
        "incident",
        "new",
        "medium",
        admin_id,
        json!({}),
        false,
    )
    .await;
    let (st, _, resp) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/tickets/{ticket_id}/suggestions"),
            Some(json!({
                "ticket_type": "incident",
                "title": "API gateway total blackout",
                "description": "All REST endpoints returning 503",
                "priority": "medium",
                "details": {}
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "dynamic suggestions: {resp}");
    assert_eq!(resp["enabled"], true);
    assert_eq!(resp["priority"]["value"], "p0_blocker");
    assert!(resp["detail_fields"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["field"] == "component" && d["value"] == "api"));

    let sent = captured_body.lock().unwrap().clone().expect("mock called");
    assert_eq!(
        sent["questions"]["priority"]["criteria"]["p0_blocker"],
        "Total production blackout."
    );
    assert_eq!(
        sent["questions"]["detail__component"]["criteria"]["api"],
        "Backend REST API"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn update_field_rejects_ineffective_system_field_mutations(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin-sys-guard@kinet.local",
        "Admin Guard",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    let (_, _, schema_body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/schema",
            None,
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    let fields = schema_body["fields"].as_array().unwrap();
    let prio_id = fields
        .iter()
        .find(|f| f["storage_kind"] == "priority")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let incident_status_id = fields
        .iter()
        .find(|f| f["storage_kind"] == "status" && f["scope"] == "incident")
        .unwrap()["id"]
        .as_str()
        .unwrap();

    // Reject toggling requester_visible on system status field -> 400
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/fields/{incident_status_id}"),
            Some(json!({ "requester_visible": true })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "mutating status requester_visible should fail: {body}"
    );

    // Reject setting non-null default_value on system status field -> 400
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/fields/{incident_status_id}"),
            Some(json!({ "default_value": "new" })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "setting status default_value should fail: {body}"
    );

    // Reject toggling requester_visible on system priority field -> 400
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/fields/{prio_id}"),
            Some(json!({ "requester_visible": false })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "mutating priority requester_visible should fail: {body}"
    );

    // Setting valid default_value on priority still succeeds -> 200
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/fields/{prio_id}"),
            Some(json!({ "default_value": "high" })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "setting priority default_value should succeed: {body}"
    );
    assert_eq!(body["default_value"], "high");
}

#[sqlx::test(migrations = "./migrations")]
async fn schema_audit_logs_supports_filtering_sorting_and_validation(pool: PgPool) {
    let (app, state) = common::test_app(pool.clone());
    let admin_a = common::create_local_user(
        &pool,
        "alice-schema@kinet.local",
        "Alice Schema",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_z = common::create_local_user(
        &pool,
        "zara-schema@kinet.local",
        "Zara Schema",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;

    let auth_a = common::bearer_for(&state, admin_a, Role::Admin);
    let auth_z = common::bearer_for(&state, admin_z, Role::Admin);

    // Create a field as Alice -> entity_type = field_definition, action = field_created
    let (st, _, created_field) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "audit_test_select",
                "label": "Audit Test Select",
                "scope": "global",
                "field_kind": "select",
                "options": [{ "option_key": "one", "label": "One" }]
            })),
            Some(&auth_a),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_field}");
    let field_id = created_field["id"].as_str().unwrap();

    // Add an option as Zara -> entity_type = field_option, action = option_created
    let (st, _, created_opt) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/schema/fields/{field_id}/options"),
            Some(json!({ "option_key": "two", "label": "Two" })),
            Some(&auth_z),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_opt}");

    // Filter by entity_type=field_option
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/schema/audit-logs?q=entity_type:eq:field_option",
            None,
            Some(&auth_a),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["action"], "option_created");

    // Filter by actor=Alice
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/schema/audit-logs?q=actor:like:Alice",
            None,
            Some(&auth_a),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["action"], "field_created");

    // Sort by actor ascending: Alice Schema before Zara Schema
    let (st, _, body) = common::read_response_json(
        common::send_request(
            &app,
            Method::GET,
            "/api/v1/schema/audit-logs?s=actor",
            None,
            Some(&auth_a),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let actors: Vec<&str> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["actor_display_name"].as_str().unwrap())
        .collect();
    assert_eq!(actors, vec!["Alice Schema", "Zara Schema"]);

    // Reject invalid values and fields, and the former parameters -> 400
    for bad_url in [
        "/api/v1/schema/audit-logs?q=entity_type:eq:ticket",
        "/api/v1/schema/audit-logs?s=diffs",
        "/api/v1/schema/audit-logs?actor=x",
    ] {
        let resp =
            common::send_request(&app, Method::GET, bad_url, None, Some(&auth_a), None).await;
        assert_eq!(
            resp.status(),
            StatusCode::BAD_REQUEST,
            "expected 400 for {bad_url}"
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn schema_enforces_field_option_default_value_and_body_limits(pool: PgPool) {
    use kinet_api::schema::{
        MAX_SCHEMA_FIELDS_PER_TENANT, MAX_SCHEMA_OPTIONS_PER_FIELD,
        MAX_TEXTAREA_DEFAULT_VALUE_CHARS, MAX_TEXT_DEFAULT_VALUE_CHARS,
    };

    let (app, state) = common::test_app(pool.clone());
    let admin_id = common::create_local_user(
        &pool,
        "admin-limits@kinet.local",
        "Limits Admin",
        "Password123!",
        Role::Admin,
        true,
    )
    .await;
    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);

    // 1. Oversized default_value on text and textarea fields rejected with 400
    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "too_long_text_default",
                "label": "Too Long Text",
                "scope": "global",
                "field_kind": "text",
                "default_value": "a".repeat(MAX_TEXT_DEFAULT_VALUE_CHARS + 1)
            })),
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
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "too_long_textarea_default",
                "label": "Too Long Textarea",
                "scope": "global",
                "field_kind": "textarea",
                "default_value": "a".repeat(MAX_TEXTAREA_DEFAULT_VALUE_CHARS + 1)
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 2. Oversized schema request body (> 256 KiB) rejected with 413 Payload Too Large
    let huge_resp = common::send_request(
        &app,
        Method::POST,
        "/api/v1/schema/fields",
        Some(json!({
            "field_key": "oversized_body",
            "label": "Oversized",
            "scope": "global",
            "field_kind": "textarea",
            "default_value": "z".repeat(260 * 1024)
        })),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(huge_resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // 3. Initial options list exceeding MAX_SCHEMA_OPTIONS_PER_FIELD rejected BEFORE any INSERT
    let too_many_initial_opts: Vec<Value> = (0..=MAX_SCHEMA_OPTIONS_PER_FIELD)
        .map(|i| json!({ "option_key": format!("opt_{i}"), "label": format!("Opt {i}") }))
        .collect();
    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "too_many_opts",
                "label": "Too Many Opts",
                "scope": "global",
                "field_kind": "select",
                "options": too_many_initial_opts
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let inserted_bad_field: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM ticket_field_definitions WHERE field_key = 'too_many_opts')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!inserted_bad_field);

    // 4. Option cap on a single field: 200 initial options succeed, 201st option via POST fails with 400
    let max_initial_opts: Vec<Value> = (0..MAX_SCHEMA_OPTIONS_PER_FIELD)
        .map(|i| json!({ "option_key": format!("opt_{i}"), "label": format!("Opt {i}") }))
        .collect();
    let (st, _, maxed_field) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "maxed_select",
                "label": "Maxed Select",
                "scope": "global",
                "field_kind": "select",
                "options": max_initial_opts
            })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "create 200-option field: {maxed_field}"
    );
    let maxed_field_id = maxed_field["id"].as_str().unwrap();

    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            &format!("/api/v1/schema/fields/{maxed_field_id}/options"),
            Some(json!({ "option_key": "opt_overflow", "label": "Overflow" })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 5. Reactivating an inactive option when 200 active options already exist is rejected with 400
    let legacy_inactive_opt_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO ticket_field_options (
             id, field_definition_id, option_key, label, display_order, is_active,
             is_closed, is_initial, is_reopen_target, tenant_id
         )
         VALUES ($1, $2, 'legacy_extra', 'Legacy Extra', 999, FALSE, FALSE, FALSE, FALSE,
                 '01950000-0000-7000-8000-000000000001')",
    )
    .bind(legacy_inactive_opt_id)
    .bind(Uuid::parse_str(maxed_field_id).unwrap())
    .execute(&pool)
    .await
    .unwrap();

    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/options/{legacy_inactive_opt_id}"),
            Some(json!({ "is_active": true })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 6. Field count cap per tenant: fill up to MAX_SCHEMA_FIELDS_PER_TENANT, then 101st fails with 400
    let current_fields: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticket_field_definitions
         WHERE tenant_id = '01950000-0000-7000-8000-000000000001'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    for i in 0..(MAX_SCHEMA_FIELDS_PER_TENANT - current_fields) {
        let (st, _, body) = common::read_response_json(
            common::send_request(
                &app,
                Method::POST,
                "/api/v1/schema/fields",
                Some(json!({
                    "field_key": format!("filler_field_{i}"),
                    "label": format!("Filler {i}"),
                    "scope": "global",
                    "field_kind": "text"
                })),
                Some(&admin_auth),
                None,
            )
            .await,
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "filler {i}: {body}");
    }

    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::POST,
            "/api/v1/schema/fields",
            Some(json!({
                "field_key": "overflow_field",
                "label": "Overflow Field",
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

    // 7. Reactivating an inactive field when 100 active fields already exist is rejected with 400
    let legacy_inactive_field_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO ticket_field_definitions (
             id, field_key, label, scope, field_kind, storage_kind, is_system,
             is_required, display_order, requester_visible, is_active, tenant_id
         )
         VALUES ($1, 'legacy_inactive_field', 'Legacy Inactive', 'global', 'text', 'detail',
                 FALSE, FALSE, 999, FALSE, FALSE, '01950000-0000-7000-8000-000000000001')",
    )
    .bind(legacy_inactive_field_id)
    .execute(&pool)
    .await
    .unwrap();

    let (st, _, _) = common::read_response_json(
        common::send_request(
            &app,
            Method::PATCH,
            &format!("/api/v1/schema/fields/{legacy_inactive_field_id}"),
            Some(json!({ "is_active": true })),
            Some(&admin_auth),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}
