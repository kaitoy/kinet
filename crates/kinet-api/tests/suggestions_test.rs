mod common;

use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::routing::post;
use axum::Router;
use kinet_api::auth::Role;
use kinet_api::config::{Config, DecisionApiConfig, DecisionApiProvider, DecisionContextField};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use uuid::Uuid;

#[derive(Clone, Debug)]
struct CapturedDecisionCall {
    path: String,
    headers: Vec<(String, String)>,
    body: Value,
}

#[derive(Clone)]
struct MockDecisionState {
    captured: Arc<Mutex<Vec<CapturedDecisionCall>>>,
    response_status: StatusCode,
    response_body: Vec<u8>,
    delay_ms: u64,
}

async fn mock_decision_handler(
    State(state): State<MockDecisionState>,
    _method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> (
    StatusCode,
    [(axum::http::header::HeaderName, &'static str); 1],
    Vec<u8>,
) {
    if state.delay_ms > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(state.delay_ms)).await;
    }

    let header_pairs = headers
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|val| (name.as_str().to_ascii_lowercase(), val.to_string()))
        })
        .collect();
    let parsed_body = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);

    state
        .captured
        .lock()
        .expect("lock captured calls")
        .push(CapturedDecisionCall {
            path: uri.path().to_string(),
            headers: header_pairs,
            body: parsed_body,
        });

    (
        state.response_status,
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        state.response_body.clone(),
    )
}

async fn spawn_mock_decision_server(
    path: &str,
    response_status: StatusCode,
    response_body: Vec<u8>,
    delay_ms: u64,
) -> (
    String,
    Arc<Mutex<Vec<CapturedDecisionCall>>>,
    tokio::task::JoinHandle<()>,
) {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let state = MockDecisionState {
        captured: Arc::clone(&captured),
        response_status,
        response_body,
        delay_ms,
    };
    let app = Router::new()
        .route(path, post(mock_decision_handler))
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock decision server");
    let addr = listener.local_addr().expect("mock server local addr");
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    (format!("http://{addr}{path}"), captured, handle)
}

fn header_value<'a>(call: &'a CapturedDecisionCall, name: &str) -> Option<&'a str> {
    let needle = name.to_ascii_lowercase();
    call.headers
        .iter()
        .find(|(k, _)| k == &needle)
        .map(|(_, v)| v.as_str())
}

#[allow(clippy::too_many_arguments)]
async fn insert_ticket(
    pool: &sqlx::PgPool,
    ticket_key: &str,
    ticket_type: &str,
    title: &str,
    description: &str,
    status: &str,
    priority: &str,
    requester_id: Uuid,
    details: Value,
    is_archived: bool,
    minutes_ago: i32,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tickets (
             id, ticket_key, ticket_type, title, description, status, priority,
             requester_id, details, version, is_archived, created_at, updated_at, tenant_id
         )
         VALUES (
             $1, $2, $3, $4, $5, $6, $7,
             $8, $9, 1, $10,
             NOW() - make_interval(mins => $11 + 10),
             NOW() - make_interval(mins => $11)
         , '01950000-0000-7000-8000-000000000001')",
    )
    .bind(id)
    .bind(ticket_key)
    .bind(ticket_type)
    .bind(title)
    .bind(description)
    .bind(status)
    .bind(priority)
    .bind(requester_id)
    .bind(details)
    .bind(is_archived)
    .bind(minutes_ago)
    .execute(pool)
    .await
    .expect("insert test ticket");

    id
}

async fn insert_link(
    pool: &sqlx::PgPool,
    source_ticket_id: Uuid,
    target_ticket_id: Uuid,
    link_type: &str,
    created_by: Uuid,
) {
    sqlx::query(
        "INSERT INTO ticket_links (
             id, source_ticket_id, target_ticket_id, link_type, created_by, is_archived, tenant_id
         )
         VALUES ($1, $2, $3, $4, $5, FALSE, '01950000-0000-7000-8000-000000000001')",
    )
    .bind(Uuid::now_v7())
    .bind(source_ticket_id)
    .bind(target_ticket_id)
    .bind(link_type)
    .bind(created_by)
    .execute(pool)
    .await
    .expect("insert test link");
}

#[sqlx::test(migrations = "./migrations")]
async fn enforces_operator_auth_and_returns_disabled_when_unconfigured(pool: sqlx::PgPool) {
    let (app, state) = common::test_app(pool.clone());

    let admin_id = common::create_local_user(
        &pool,
        "admin-sug@example.com",
        "Admin User",
        "AdminPass123!",
        Role::Admin,
        true,
    )
    .await;
    let ops_id = common::create_local_user(
        &pool,
        "ops-sug@example.com",
        "Ops User",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req-sug@example.com",
        "Req User",
        "ReqPassword123!",
        Role::Requester,
        true,
    )
    .await;

    let admin_auth = common::bearer_for(&state, admin_id, Role::Admin);
    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);
    let req_auth = common::bearer_for(&state, req_id, Role::Requester);

    let ticket_id = insert_ticket(
        &pool,
        "INC-000001",
        "incident",
        "Checkout API returning 503 errors",
        "Payments failing since 14:00 UTC",
        "new",
        "medium",
        req_id,
        json!({ "affected_service": "payments" }),
        false,
        5,
    )
    .await;
    let path = format!("/api/v1/tickets/{ticket_id}/suggestions");
    let payload = json!({
        "ticket_type": "incident",
        "title": "Checkout API returning 503 errors",
        "description": "Payments failing since 14:00 UTC",
        "priority": "medium",
        "details": { "affected_service": "payments" },
        "existing_linked_ticket_ids": []
    });

    // Unauthenticated -> 401
    let unauth =
        common::send_request(&app, Method::POST, &path, Some(payload.clone()), None, None).await;
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // Requester -> 403
    let req_resp = common::send_request(
        &app,
        Method::POST,
        &path,
        Some(payload.clone()),
        Some(&req_auth),
        None,
    )
    .await;
    assert_eq!(req_resp.status(), StatusCode::FORBIDDEN);

    // Operator & Admin with decision_api = None -> 200 disabled payload
    for auth in [&ops_auth, &admin_auth] {
        let resp = common::send_request(
            &app,
            Method::POST,
            &path,
            Some(payload.clone()),
            Some(auth),
            None,
        )
        .await;
        let (status, _, body) = common::read_response_json(resp).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body,
            json!({
                "enabled": false,
                "priority": null,
                "detail_fields": [],
                "linked_tickets": []
            })
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn returns_priority_detail_and_link_suggestions_for_jev_microsoft_and_gemini(
    pool: sqlx::PgPool,
) {
    let ops_id = common::create_local_user(
        &pool,
        "ops-provider@example.com",
        "Ops Provider",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req-provider@example.com",
        "Req Provider",
        "ReqPassword123!",
        Role::Requester,
        true,
    )
    .await;

    let current_id = insert_ticket(
        &pool,
        "INC-000010",
        "incident",
        "Checkout API returning 503 timeouts",
        "Customers report failed payments since 14:00 UTC",
        "new",
        "medium",
        req_id,
        json!({ "affected_service": "payments" }),
        false,
        5,
    )
    .await;

    // Candidate 0: different wording, but matching affected_service="payments" boosts it to [C0].
    let service_match_id = insert_ticket(
        &pool,
        "INC-000041",
        "incident",
        "Upstream stripe connector saturation",
        "Worker socket pool exhausted under burst traffic",
        "in_progress",
        "urgent",
        req_id,
        json!({ "affected_service": "payments" }),
        false,
        30,
    )
    .await;

    // Candidate 1: text-similar without matching affected_service -> [C1].
    let text_match_id = insert_ticket(
        &pool,
        "CHG-000018",
        "change_request",
        "Checkout API proxy TLS library upgrade",
        "Deployed updated checkout payments proxy to production nodes",
        "completed",
        "high",
        req_id,
        json!({}),
        false,
        15,
    )
    .await;

    // Excluded 1: archived ticket (even with matching service and identical title).
    let _archived_id = insert_ticket(
        &pool,
        "INC-000099",
        "incident",
        "Checkout API returning 503 timeouts",
        "Archived previous outage",
        "closed",
        "urgent",
        req_id,
        json!({ "affected_service": "payments" }),
        true,
        2,
    )
    .await;

    // Excluded 2: already linked incoming (source = incoming_id -> target = current_id).
    let incoming_id = insert_ticket(
        &pool,
        "PRB-000001",
        "problem",
        "Checkout API recurring timeout problem",
        "Root cause investigation for payments",
        "investigating",
        "high",
        req_id,
        json!({ "affected_service": "payments" }),
        false,
        3,
    )
    .await;
    insert_link(&pool, incoming_id, current_id, "related_to", ops_id).await;

    // Excluded 3: already linked outgoing (source = current_id -> target = outgoing_id).
    let outgoing_id = insert_ticket(
        &pool,
        "REL-000001",
        "release",
        "Checkout API hotfix release",
        "Release bundle for payments service",
        "planned",
        "high",
        req_id,
        json!({}),
        false,
        4,
    )
    .await;
    insert_link(&pool, current_id, outgoing_id, "included_in", ops_id).await;

    // Excluded 4: active candidate passed in request.existing_linked_ticket_ids.
    let client_linked_id = insert_ticket(
        &pool,
        "INC-000055",
        "incident",
        "Checkout API outage report",
        "Duplicate customer report on payments",
        "triaged",
        "high",
        req_id,
        json!({ "affected_service": "payments" }),
        false,
        1,
    )
    .await;

    let path = format!("/api/v1/tickets/{current_id}/suggestions");
    let payload = json!({
        "ticket_type": "incident",
        "title": "Checkout API returning 503 timeouts",
        "description": "Customers report failed payments since 14:00 UTC",
        "priority": "medium",
        "details": { "affected_service": "Payments" },
        "existing_linked_ticket_ids": [client_linked_id]
    });

    // 1. Jev provider (Authorization: Bearer + "state" + choice & probabilities)
    let jev_body = serde_json::to_vec(&json!({
        "answers": {
            "priority": {
                "type": "choice",
                "choice": "urgent",
                "probabilities": { "urgent": 0.91, "high": 0.09 }
            },
            "detail__severity": {
                "type": "choice",
                "choice": "sev1",
                "probabilities": { "sev1": 0.87, "sev2": 0.13 }
            },
            "link__0": {
                "type": "choice",
                "choice": "duplicates",
                "probabilities": { "duplicates": 0.78, "none": 0.22 }
            },
            "link__1": {
                "type": "choice",
                "choice": "caused_by",
                "probabilities": { "caused_by": 0.84, "none": 0.16 }
            }
        }
    }))
    .expect("serialize jev body");
    let (jev_url, jev_cap, jev_handle) =
        spawn_mock_decision_server("/v1/systemone", StatusCode::OK, jev_body, 0).await;

    let mut jev_cfg = Config::for_test("postgres://kinet:kinet@127.0.0.1:5432/kinet");
    jev_cfg.decision_api = Some(DecisionApiConfig {
        provider: DecisionApiProvider::Jev,
        endpoint_url: jev_url,
        api_key: Some("jev-secret-key".to_string()),
        model: "jev-latest".to_string(),
        timeout_ms: 2000,
        auth_header: "Authorization".to_string(),
        context_field: DecisionContextField::State,
    });
    let (jev_app, jev_state) = common::test_app_with_config(pool.clone(), jev_cfg);
    let jev_auth = common::bearer_for(&jev_state, ops_id, Role::Operator);

    let jev_resp = common::send_request(
        &jev_app,
        Method::POST,
        &path,
        Some(payload.clone()),
        Some(&jev_auth),
        None,
    )
    .await;
    let (status, _, body) = common::read_response_json(jev_resp).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["enabled"], true);
    assert_eq!(
        body["priority"],
        json!({ "value": "urgent", "confidence": 0.91 })
    );
    assert_eq!(
        body["detail_fields"],
        json!([{ "field": "severity", "value": "sev1", "confidence": 0.87 }])
    );
    assert_eq!(
        body["linked_tickets"],
        json!([
            {
                "ticket_id": text_match_id,
                "ticket_key": "CHG-000018",
                "title": "Checkout API proxy TLS library upgrade",
                "ticket_type": "change_request",
                "status": "completed",
                "link_type": "caused_by",
                "confidence": 0.84
            },
            {
                "ticket_id": service_match_id,
                "ticket_key": "INC-000041",
                "title": "Upstream stripe connector saturation",
                "ticket_type": "incident",
                "status": "in_progress",
                "link_type": "duplicates",
                "confidence": 0.78
            }
        ])
    );

    {
        let calls = jev_cap.lock().expect("lock jev calls");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].path, "/v1/systemone");
        assert_eq!(
            header_value(&calls[0], "authorization"),
            Some("Bearer jev-secret-key")
        );
        assert!(calls[0].body.get("input").is_none());
        let ctx = calls[0].body["state"].as_str().expect("state string");
        assert!(
            !ctx.contains("INC-000010"),
            "context must exclude self: {ctx}"
        );
        assert!(
            !ctx.contains("INC-000099"),
            "context must exclude archived ticket: {ctx}"
        );
        assert!(
            !ctx.contains("PRB-000001"),
            "context must exclude incoming DB link: {ctx}"
        );
        assert!(
            !ctx.contains("REL-000001"),
            "context must exclude outgoing DB link: {ctx}"
        );
        assert!(
            !ctx.contains("INC-000055"),
            "context must exclude existing_linked_ticket_ids: {ctx}"
        );
        let c0_pos = ctx
            .find("[C0] INC-000041")
            .expect("matching affected_service candidate must be [C0]");
        let c1_pos = ctx
            .find("[C1] CHG-000018")
            .expect("second candidate must be [C1]");
        assert!(c0_pos < c1_pos, "expected [C0] before [C1] in:\n{ctx}");
    }
    jev_handle.abort();

    // 2. Microsoft Decision 1.1 provider (api-key + "state" + label confidence)
    let ms_body = serde_json::to_vec(&json!({
        "answers": {
            "priority": { "choice": "high", "confidence": "high" },
            "detail__severity": { "choice": "sev2", "confidence": "medium" },
            "link__0": { "choice": "related_to", "probabilities": { "related_to": 0.73, "none": 0.27 } },
            "link__1": { "choice": "none", "probabilities": { "none": 0.90 } }
        }
    }))
    .expect("serialize ms body");
    let (ms_url, ms_cap, ms_handle) = spawn_mock_decision_server(
        "/providers/microsoft/v1/systemone",
        StatusCode::OK,
        ms_body,
        0,
    )
    .await;

    let mut ms_cfg = Config::for_test("postgres://kinet:kinet@127.0.0.1:5432/kinet");
    ms_cfg.decision_api = Some(DecisionApiConfig {
        provider: DecisionApiProvider::Microsoft,
        endpoint_url: ms_url,
        api_key: Some("ms-secret-key".to_string()),
        model: "Decision-1.1".to_string(),
        timeout_ms: 2000,
        auth_header: "api-key".to_string(),
        context_field: DecisionContextField::State,
    });
    let (ms_app, ms_state) = common::test_app_with_config(pool.clone(), ms_cfg);
    let ms_auth = common::bearer_for(&ms_state, ops_id, Role::Operator);

    let ms_resp = common::send_request(
        &ms_app,
        Method::POST,
        &path,
        Some(payload.clone()),
        Some(&ms_auth),
        None,
    )
    .await;
    let (ms_status, _, ms_json) = common::read_response_json(ms_resp).await;
    assert_eq!(ms_status, StatusCode::OK);
    assert_eq!(ms_json["enabled"], true);
    assert_eq!(
        ms_json["priority"],
        json!({ "value": "high", "confidence": 0.85 })
    );
    assert_eq!(
        ms_json["detail_fields"],
        json!([{ "field": "severity", "value": "sev2", "confidence": 0.65 }])
    );
    assert_eq!(ms_json["linked_tickets"].as_array().unwrap().len(), 1);
    assert_eq!(ms_json["linked_tickets"][0]["ticket_key"], "INC-000041");
    assert_eq!(ms_json["linked_tickets"][0]["link_type"], "related_to");

    {
        let calls = ms_cap.lock().expect("lock ms calls");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].path, "/providers/microsoft/v1/systemone");
        assert_eq!(header_value(&calls[0], "api-key"), Some("ms-secret-key"));
        assert!(header_value(&calls[0], "authorization").is_none());
        assert!(calls[0].body["state"].is_string());
        assert!(calls[0].body.get("input").is_none());
    }
    ms_handle.abort();

    // 3. Gemini Decision 1 provider (x-goog-api-key + "input" + probabilities-only answers)
    let gem_body = serde_json::to_vec(&json!({
        "answers": {
            "priority": { "probabilities": { "urgent": 0.89, "high": 0.11 } },
            "detail__severity": { "probabilities": { "sev1": 0.81, "sev2": 0.19 } },
            "link__0": { "probabilities": { "none": 0.82, "duplicates": 0.18 } },
            "link__1": { "probabilities": { "caused_by": 0.77, "none": 0.23 } }
        }
    }))
    .expect("serialize gemini body");
    let (gem_url, gem_cap, gem_handle) =
        spawn_mock_decision_server("/v1beta/decisions", StatusCode::OK, gem_body, 0).await;

    let mut gem_cfg = Config::for_test("postgres://kinet:kinet@127.0.0.1:5432/kinet");
    gem_cfg.decision_api = Some(DecisionApiConfig {
        provider: DecisionApiProvider::Gemini,
        endpoint_url: gem_url,
        api_key: Some("gem-secret-key".to_string()),
        model: "gemini-decision-1".to_string(),
        timeout_ms: 2000,
        auth_header: "x-goog-api-key".to_string(),
        context_field: DecisionContextField::Input,
    });
    let (gem_app, gem_state) = common::test_app_with_config(pool.clone(), gem_cfg);
    let gem_auth = common::bearer_for(&gem_state, ops_id, Role::Operator);

    let gem_resp = common::send_request(
        &gem_app,
        Method::POST,
        &path,
        Some(payload),
        Some(&gem_auth),
        None,
    )
    .await;
    let (gem_status, _, gem_json) = common::read_response_json(gem_resp).await;
    assert_eq!(gem_status, StatusCode::OK);
    assert_eq!(gem_json["enabled"], true);
    assert_eq!(
        gem_json["priority"],
        json!({ "value": "urgent", "confidence": 0.89 })
    );
    assert_eq!(
        gem_json["detail_fields"],
        json!([{ "field": "severity", "value": "sev1", "confidence": 0.81 }])
    );
    assert_eq!(gem_json["linked_tickets"].as_array().unwrap().len(), 1);
    assert_eq!(gem_json["linked_tickets"][0]["ticket_key"], "CHG-000018");
    assert_eq!(gem_json["linked_tickets"][0]["link_type"], "caused_by");

    {
        let calls = gem_cap.lock().expect("lock gemini calls");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].path, "/v1beta/decisions");
        assert_eq!(
            header_value(&calls[0], "x-goog-api-key"),
            Some("gem-secret-key")
        );
        assert!(header_value(&calls[0], "authorization").is_none());
        assert!(calls[0].body["input"].is_string());
        assert!(calls[0].body.get("state").is_none());
    }
    gem_handle.abort();
}

#[sqlx::test(migrations = "./migrations")]
async fn handles_empty_context_invalid_details_and_upstream_failures(pool: sqlx::PgPool) {
    let ops_id = common::create_local_user(
        &pool,
        "ops-edge@example.com",
        "Ops Edge",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req-edge@example.com",
        "Req Edge",
        "ReqPassword123!",
        Role::Requester,
        true,
    )
    .await;

    let ticket_id = insert_ticket(
        &pool,
        "INC-000002",
        "incident",
        "Checkout API outage",
        "Requests failing with 500",
        "new",
        "medium",
        req_id,
        json!({}),
        false,
        5,
    )
    .await;
    let path = format!("/api/v1/tickets/{ticket_id}/suggestions");

    // 1. Mock upstream returning 500 with sensitive text -> 400 / blank early exits make 0 calls,
    //    and real upstream failure returns 502 without leaking API key or raw body.
    let (err_url, err_cap, err_handle) = spawn_mock_decision_server(
        "/v1/systemone",
        StatusCode::INTERNAL_SERVER_ERROR,
        b"raw upstream secret-leak-marker".to_vec(),
        0,
    )
    .await;

    let mut err_cfg = Config::for_test("postgres://kinet:kinet@127.0.0.1:5432/kinet");
    err_cfg.decision_api = Some(DecisionApiConfig {
        provider: DecisionApiProvider::Jev,
        endpoint_url: err_url,
        api_key: Some("super-secret-api-key".to_string()),
        model: "jev-latest".to_string(),
        timeout_ms: 2000,
        auth_header: "Authorization".to_string(),
        context_field: DecisionContextField::State,
    });
    let (err_app, err_state) = common::test_app_with_config(pool.clone(), err_cfg);
    let ops_auth = common::bearer_for(&err_state, ops_id, Role::Operator);

    // Non-object details -> 400 Bad Request, 0 upstream calls
    let bad_details = common::send_request(
        &err_app,
        Method::POST,
        &path,
        Some(json!({
            "ticket_type": "incident",
            "title": "Database slow",
            "description": "High latency",
            "details": ["bad"]
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    let (bad_status, _, bad_json) = common::read_response_json(bad_details).await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_json["code"], "validation_error");

    // Blank title and description -> 200 enabled=true empty suggestions, 0 upstream calls
    let blank_resp = common::send_request(
        &err_app,
        Method::POST,
        &path,
        Some(json!({
            "ticket_type": "incident",
            "title": "   ",
            "description": "\n\t  ",
            "details": {}
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    let (blank_status, _, blank_json) = common::read_response_json(blank_resp).await;
    assert_eq!(blank_status, StatusCode::OK);
    assert_eq!(
        blank_json,
        json!({
            "enabled": true,
            "priority": null,
            "detail_fields": [],
            "linked_tickets": []
        })
    );
    assert_eq!(
        err_cap.lock().expect("lock").len(),
        0,
        "invalid details and blank context must not invoke upstream Decision API"
    );

    // Upstream 500 -> 502 ErrorResponse without leaking API key or raw body
    let upstream_err = common::send_request(
        &err_app,
        Method::POST,
        &path,
        Some(json!({
            "ticket_type": "incident",
            "title": "Checkout API outage",
            "description": "Requests failing with 500"
        })),
        Some(&ops_auth),
        None,
    )
    .await;
    let (err_status, _, err_json) = common::read_response_json(upstream_err).await;
    assert_eq!(err_status, StatusCode::BAD_GATEWAY);
    assert_eq!(err_json["code"], "bad_gateway");
    let err_serialized = err_json.to_string();
    assert!(!err_serialized.contains("super-secret-api-key"));
    assert!(!err_serialized.contains("secret-leak-marker"));
    err_handle.abort();

    // 2. Slow mock upstream exceeding timeout_ms -> 504 Gateway Timeout
    let ok_body = serde_json::to_vec(&json!({ "answers": {} })).expect("serialize empty answers");
    let (slow_url, _, slow_handle) =
        spawn_mock_decision_server("/v1/systemone", StatusCode::OK, ok_body, 400).await;

    let mut slow_cfg = Config::for_test("postgres://kinet:kinet@127.0.0.1:5432/kinet");
    slow_cfg.decision_api = Some(DecisionApiConfig {
        provider: DecisionApiProvider::Jev,
        endpoint_url: slow_url,
        api_key: Some("super-secret-timeout-key".to_string()),
        model: "jev-latest".to_string(),
        timeout_ms: 100,
        auth_header: "Authorization".to_string(),
        context_field: DecisionContextField::State,
    });
    let (slow_app, slow_state) = common::test_app_with_config(pool, slow_cfg);
    let slow_auth = common::bearer_for(&slow_state, ops_id, Role::Operator);

    let timeout_resp = common::send_request(
        &slow_app,
        Method::POST,
        &path,
        Some(json!({
            "ticket_type": "incident",
            "title": "Checkout API timeout",
            "description": "Upstream gateway unresponsive"
        })),
        Some(&slow_auth),
        None,
    )
    .await;
    let (timeout_status, _, timeout_json) = common::read_response_json(timeout_resp).await;
    assert_eq!(timeout_status, StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(timeout_json["code"], "gateway_timeout");
    assert!(!timeout_json
        .to_string()
        .contains("super-secret-timeout-key"));
    slow_handle.abort();
}

#[sqlx::test(migrations = "./migrations")]
async fn rejects_missing_ticket_filters_unknown_details_and_enforces_per_tenant_rate_limit(
    pool: sqlx::PgPool,
) {
    let ops_id = common::create_local_user(
        &pool,
        "ops-sec@example.com",
        "Ops Sec",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let req_id = common::create_local_user(
        &pool,
        "req-sec@example.com",
        "Req Sec",
        "ReqPassword123!",
        Role::Requester,
        true,
    )
    .await;

    let ticket_id = insert_ticket(
        &pool,
        "INC-000101",
        "incident",
        "Payment gateway latency spike",
        "Elevated p99 latency on checkout",
        "new",
        "medium",
        req_id,
        json!({ "affected_service": "payments" }),
        false,
        5,
    )
    .await;

    // Create a second tenant with its own operator and ticket to verify per-tenant rate isolation
    let other_tenant_id = Uuid::now_v7();
    sqlx::query("INSERT INTO tenants (id, slug, display_name) VALUES ($1, 'other-sug', 'Other')")
        .bind(other_tenant_id)
        .execute(&pool)
        .await
        .expect("insert second tenant");
    sqlx::query("SELECT seed_tenant_ticket_fields($1)")
        .bind(other_tenant_id)
        .execute(&pool)
        .await
        .expect("seed second tenant fields");
    let other_ops_id = common::create_tenant_user(
        &pool,
        other_tenant_id,
        "ops-other@example.com",
        "Other Ops",
        "OpsPassword123!",
        Role::Operator,
        true,
    )
    .await;
    let other_ticket_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tickets (
             id, ticket_key, ticket_type, title, description, status, priority,
             requester_id, details, version, is_archived, tenant_id
         )
         VALUES ($1, 'INC-1', 'incident', 'Other outage', 'Details', 'new', 'medium', $2, '{}', 1, FALSE, $3)",
    )
    .bind(other_ticket_id)
    .bind(other_ops_id)
    .bind(other_tenant_id)
    .execute(&pool)
    .await
    .expect("insert other tenant ticket");

    let ok_body = serde_json::to_vec(&json!({
        "answers": {
            "priority": { "choice": "high", "probabilities": { "high": 0.90 } }
        }
    }))
    .expect("serialize ok response");
    let (mock_url, captured, handle) =
        spawn_mock_decision_server("/v1/systemone", StatusCode::OK, ok_body, 0).await;

    let mut cfg = Config::for_test("postgres://kinet:kinet@127.0.0.1:5432/kinet");
    cfg.suggestions_max_per_tenant_per_minute = 2;
    cfg.decision_api = Some(DecisionApiConfig {
        provider: DecisionApiProvider::Jev,
        endpoint_url: mock_url,
        api_key: None,
        model: "jev-latest".to_string(),
        timeout_ms: 2000,
        auth_header: "Authorization".to_string(),
        context_field: DecisionContextField::State,
    });
    let (app, state) = common::test_app_with_config(pool.clone(), cfg);
    let ops_auth = common::bearer_for(&state, ops_id, Role::Operator);
    let other_token = state
        .jwt
        .issue_access_token(other_ops_id, Role::Operator, other_tenant_id)
        .expect("issue other tenant token");
    let other_ops_auth = format!("Bearer {other_token}");

    let payload = json!({
        "ticket_type": "incident",
        "title": "Payment gateway latency spike",
        "description": "Elevated p99 latency on checkout",
        "priority": "medium",
        "details": {
            "affected_service": "payments",
            "attacker_injected_key": "SUPER_SECRET_INJECTED_VALUE",
            "channel": "wrong_scope_field_value"
        }
    });

    // 1. Nonexistent ticket ID returns 404 Not Found and does not call Decision API
    let missing_resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/tickets/{}/suggestions", Uuid::now_v7()),
        Some(payload.clone()),
        Some(&ops_auth),
        None,
    )
    .await;
    assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);
    assert_eq!(captured.lock().expect("lock").len(), 0);

    // 2. First two requests for default tenant succeed and strip unknown / wrong-scope detail keys
    let path = format!("/api/v1/tickets/{ticket_id}/suggestions");
    for _ in 0..2 {
        let resp = common::send_request(
            &app,
            Method::POST,
            &path,
            Some(payload.clone()),
            Some(&ops_auth),
            None,
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
    }
    {
        let calls = captured.lock().expect("lock");
        assert_eq!(calls.len(), 2);
        let ctx = calls[0].body["state"].as_str().expect("state string");
        assert!(ctx.contains("affected_service=payments"), "ctx: {ctx}");
        assert!(
            !ctx.contains("attacker_injected_key") && !ctx.contains("SUPER_SECRET_INJECTED_VALUE"),
            "unknown detail keys must not be forwarded to Decision API: {ctx}"
        );
        assert!(
            !ctx.contains("wrong_scope_field_value"),
            "wrong-scope detail keys must not be forwarded to Decision API: {ctx}"
        );
    }

    // 3. Third request within the 60s window returns 429 Too Many Requests with Retry-After header
    let limited_resp = common::send_request(
        &app,
        Method::POST,
        &path,
        Some(payload.clone()),
        Some(&ops_auth),
        None,
    )
    .await;
    let (limited_status, limited_headers, limited_body) =
        common::read_response_json(limited_resp).await;
    assert_eq!(limited_status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited_body["code"], "too_many_requests");
    let retry_after: u64 = limited_headers
        .get(axum::http::header::RETRY_AFTER)
        .expect("429 response must include Retry-After header")
        .to_str()
        .expect("valid header string")
        .parse()
        .expect("numeric Retry-After");
    assert!((1..=60).contains(&retry_after));
    assert_eq!(
        captured.lock().expect("lock").len(),
        2,
        "rate-limited request must not invoke upstream Decision API"
    );

    // 4. Other tenant is unaffected by default tenant's rate limit
    let other_resp = common::send_request(
        &app,
        Method::POST,
        &format!("/api/v1/tickets/{other_ticket_id}/suggestions"),
        Some(payload),
        Some(&other_ops_auth),
        None,
    )
    .await;
    assert_eq!(other_resp.status(), StatusCode::OK);
    assert_eq!(captured.lock().expect("lock").len(), 3);

    handle.abort();
}
