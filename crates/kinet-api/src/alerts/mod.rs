//! Monitoring alerts that open and update Incident tickets.
//!
//! Monitoring tools post to [`ingest_alerts`] with an API key whose only scope is `alerts:ingest`.
//! The key tells the integration, and so the payload format and what to do with the alerts. An alert
//! is recognized by its fingerprint: while its ticket is open, it does not open another one.

/// Admin management of alert integrations and their ingestion log.
pub mod routes;

mod payload;

use std::collections::BTreeMap;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::types::Json as SqlJson;
use sqlx::{PgPool, Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use self::payload::Alert;
use crate::approvals::plan_move;
use crate::auth::{OperatorUser, TenantUser};
use crate::domain::{
    TicketType, MAX_DETAIL_TEXT_CHARS, MAX_TICKET_DESCRIPTION_CHARS, MAX_TICKET_TITLE_CHARS,
};
use crate::error::{ApiError, ErrorResponse};
use crate::response::{request_id, ApiOk, ApiResponse};
use crate::schema::TicketSchemaSnapshot;
use crate::sync::upload::apply_ops;
use crate::tickets::change::{ChangeContext, LockedTicket};
use crate::tickets::search::ensure_ticket_exists;
use crate::tickets::status::transition_status;
use crate::tickets::write::put_op;
use crate::AppState;

pub use routes::router;

/// Days that entries of the ingestion log are kept.
pub(crate) const LOG_RETENTION_DAYS: i64 = 30;

const INCIDENT: TicketType = TicketType::Incident;

/// Tool that sends the alerts, which decides how payloads are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum AlertSource {
    /// Prometheus Alertmanager.
    Alertmanager,
    /// Grafana Alerting.
    Grafana,
    /// Datadog, with the payload given in the manual.
    Datadog,
    /// Any other tool, in kinet's own JSON format.
    Generic,
}

/// What happens to the ticket when its alert is resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum ResolveAction {
    /// Nothing.
    None,
    /// An internal comment is added.
    Comment,
    /// The ticket moves to `resolve_status`.
    Transition,
}

/// Ticket fields that stand for a severity of an alert.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SeverityMapping {
    /// Priority key; `null` for the tenant's default.
    #[serde(default)]
    pub priority: Option<String>,
    /// Option key of the Incident field `severity`; `null` to leave it empty.
    #[serde(default)]
    pub severity: Option<String>,
}

/// Mappings by severity of the alert, in lower case.
pub(crate) type SeverityMap = BTreeMap<String, SeverityMapping>;

#[derive(sqlx::FromRow)]
struct Integration {
    id: Uuid,
    source: AlertSource,
    severity_map: SqlJson<SeverityMap>,
    on_resolve: ResolveAction,
    resolve_status: Option<String>,
}

/// What became of an alert.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum AlertOutcome {
    /// It opened a ticket.
    Created,
    /// Its ticket got a comment: the severity changed, or it fires again after being resolved.
    Updated,
    /// Its ticket is open already; only the occurrence count changed.
    Repeated,
    /// Its ticket was told that it is over, as the integration says.
    Resolved,
    /// It is over but has no open ticket.
    Ignored,
    /// It could not be processed.
    Failed,
}

/// Result for one alert of a request.
#[derive(Debug, Serialize, ToSchema)]
pub struct AlertResult {
    /// Fingerprint of the alert, if it could be read.
    pub fingerprint: Option<String>,
    /// What became of it.
    pub outcome: AlertOutcome,
    /// Ticket of the alert.
    pub ticket_id: Option<Uuid>,
    /// Key of that ticket.
    pub ticket_key: Option<String>,
    /// Why it failed, or what else went wrong.
    pub error: Option<String>,
}

/// Response of `POST /api/v1/integrations/alerts`.
#[derive(Debug, Serialize, ToSchema)]
pub struct IngestAlertsResponse {
    /// One result per alert, in the order received.
    pub results: Vec<AlertResult>,
}

/// The alert that opened a ticket.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub struct TicketExternalRef {
    /// Name of the integration.
    pub integration_name: String,
    /// Tool that sent the alert.
    pub source: AlertSource,
    /// What the tool identifies the alert by.
    pub fingerprint: String,
    /// Page about the alert in the tool.
    pub url: Option<String>,
    /// Severity as last reported by the tool.
    pub severity: Option<String>,
    /// How often the alert was reported firing.
    pub occurrence_count: i32,
    /// When it was last reported firing.
    pub last_fired_at: DateTime<Utc>,
    /// When it was reported resolved; `null` while it fires.
    pub resolved_at: Option<DateTime<Utc>>,
}

/// Receive alerts from a monitoring tool.
///
/// The body is what the integration's tool sends: the webhook of Alertmanager or Grafana, the payload
/// for Datadog given in the manual, or `{ fingerprint, status, title, description, severity, service,
/// detected_at, url }`, alone or in an `alerts` array. Alerts that cannot be processed are reported
/// in the response and the ingestion log, and do not affect the others. Sending an alert again is
/// harmless.
#[utoipa::path(
    post,
    path = "/api/v1/integrations/alerts",
    operation_id = "alerts_ingest",
    tag = "alerts",
    security(("bearer_auth" = [])),
    request_body = Object,
    responses(
        (status = 200, description = "What became of each alert", body = ApiResponse<IngestAlertsResponse>),
        (status = 400, description = "The body is not what the integration's tool sends", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "The API key of an alert integration required", body = ErrorResponse),
    )
)]
pub async fn ingest_alerts(
    State(state): State<AppState>,
    OperatorUser(caller): OperatorUser,
    headers: HeaderMap,
    body: Bytes,
) -> Result<ApiOk<IngestAlertsResponse>, ApiError> {
    let integration: Integration = sqlx::query_as(
        "SELECT i.id, i.source, i.severity_map, i.on_resolve, i.resolve_status
         FROM alert_integrations i
         JOIN api_keys k ON k.id = i.api_key_id
         WHERE k.service_user_id = $1 AND i.tenant_id = $2",
    )
    .bind(caller.user_id)
    .bind(caller.tenant_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::Forbidden)?;

    let failed = |fingerprint, error| AlertResult {
        fingerprint,
        outcome: AlertOutcome::Failed,
        ticket_id: None,
        ticket_key: None,
        error: Some(error),
    };
    let alerts = match payload::parse(integration.source, &body) {
        Ok(alerts) => alerts,
        Err(reason) => {
            let result = failed(None, reason.clone());
            log(&state.pool, caller, integration.id, &result).await?;
            return Err(ApiError::Validation(reason));
        }
    };

    let schema = TicketSchemaSnapshot::load(&state.pool, caller.tenant_id).await?;
    let ctx = ChangeContext::new(&state, &schema, caller, &headers);
    let mut results = Vec::with_capacity(alerts.len());
    for alert in alerts {
        let result = match alert {
            Ok(alert) => {
                let mut tx = state.pool.begin().await?;
                match process(&mut tx, &ctx, caller, &integration, &alert).await {
                    Ok(result) => {
                        log(&mut *tx, caller, integration.id, &result).await?;
                        tx.commit().await?;
                        results.push(result);
                        continue;
                    }
                    // The tenant's rules refuse the alert, and would again.
                    Err(
                        err @ (ApiError::Validation(_)
                        | ApiError::BusinessConflict(_)
                        | ApiError::NotFound),
                    ) => {
                        tx.rollback().await?;
                        failed(Some(alert.fingerprint), err.to_string())
                    }
                    // Otherwise the tool should try again; what is done already is not repeated.
                    Err(err) => return Err(err),
                }
            }
            Err(unreadable) => failed(unreadable.fingerprint, unreadable.reason),
        };
        log(&state.pool, caller, integration.id, &result).await?;
        results.push(result);
    }
    tracing::debug!(
        integration_id = %integration.id,
        request_id = request_id(&headers),
        alerts = results.len(),
        "alerts ingested"
    );
    Ok(ApiOk(IngestAlertsResponse { results }))
}

async fn log(
    executor: impl sqlx::PgExecutor<'_>,
    caller: TenantUser,
    integration_id: Uuid,
    result: &AlertResult,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO alert_ingest_logs
             (id, tenant_id, integration_id, fingerprint, outcome, ticket_id, error)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(Uuid::now_v7())
    .bind(caller.tenant_id)
    .bind(integration_id)
    .bind(&result.fingerprint)
    .bind(result.outcome)
    .bind(result.ticket_id)
    .bind(&result.error)
    .execute(executor)
    .await?;
    Ok(())
}

/// Latest ticket of an alert.
#[derive(sqlx::FromRow)]
struct KnownAlert {
    ticket_id: Uuid,
    ticket_key: String,
    status: String,
    severity: Option<String>,
    resolved_at: Option<DateTime<Utc>>,
}

async fn process(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ChangeContext<'_>,
    caller: TenantUser,
    integration: &Integration,
    alert: &Alert,
) -> Result<AlertResult, ApiError> {
    // Two notifications of a new alert must not both open a ticket.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('alert:' || $1::text || $2, 0))")
        .bind(integration.id)
        .bind(&alert.fingerprint)
        .execute(&mut **tx)
        .await?;
    let known: Option<KnownAlert> = sqlx::query_as(
        "SELECT r.ticket_id, t.ticket_key, t.status, r.severity, r.resolved_at
         FROM ticket_external_refs r
         JOIN tickets t ON t.id = r.ticket_id
         WHERE r.integration_id = $1 AND r.fingerprint = $2 AND r.tenant_id = $3
         ORDER BY r.created_at DESC
         LIMIT 1",
    )
    .bind(integration.id)
    .bind(&alert.fingerprint)
    .bind(ctx.tenant_id)
    .fetch_optional(&mut **tx)
    .await?;
    let is_open = |known: &KnownAlert| !ctx.schema.is_closed_status(INCIDENT, &known.status);

    let result = |outcome, ticket: Option<(Uuid, String)>, error| {
        let (ticket_id, ticket_key) = ticket.unzip();
        AlertResult {
            fingerprint: Some(alert.fingerprint.clone()),
            outcome,
            ticket_id,
            ticket_key,
            error,
        }
    };
    match (known, alert.resolved) {
        (Some(known), false) if is_open(&known) => {
            let comment = refire(tx, &known, alert).await?;
            let outcome = match comment {
                Some(text) => {
                    add_comment(tx, ctx, caller, known.ticket_id, &text).await?;
                    AlertOutcome::Updated
                }
                None => AlertOutcome::Repeated,
            };
            Ok(result(
                outcome,
                Some((known.ticket_id, known.ticket_key)),
                None,
            ))
        }
        (_, false) => {
            let ticket = open_ticket(tx, ctx, caller, integration, alert).await?;
            Ok(result(AlertOutcome::Created, Some(ticket), None))
        }
        (Some(known), true) if known.resolved_at.is_none() => {
            sqlx::query("UPDATE ticket_external_refs SET resolved_at = NOW() WHERE ticket_id = $1")
                .bind(known.ticket_id)
                .execute(&mut **tx)
                .await?;
            let ticket = Some((known.ticket_id, known.ticket_key.clone()));
            if !is_open(&known) {
                return Ok(result(AlertOutcome::Ignored, ticket, None));
            }
            let problem = resolve(tx, ctx, caller, integration, known.ticket_id).await?;
            Ok(result(AlertOutcome::Resolved, ticket, problem))
        }
        (known, true) => Ok(result(
            AlertOutcome::Ignored,
            known.map(|known| (known.ticket_id, known.ticket_key)),
            None,
        )),
    }
}

/// Count another notification of an alert whose ticket is open, and say what is worth a comment.
async fn refire(
    tx: &mut Transaction<'_, Postgres>,
    known: &KnownAlert,
    alert: &Alert,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query(
        "UPDATE ticket_external_refs
         SET occurrence_count = occurrence_count + 1,
             last_fired_at = NOW(),
             resolved_at = NULL,
             severity = $2,
             url = COALESCE($3, url)
         WHERE ticket_id = $1",
    )
    .bind(known.ticket_id)
    .bind(&alert.severity)
    .bind(&alert.url)
    .execute(&mut **tx)
    .await?;

    let mut news = Vec::new();
    if known.resolved_at.is_some() {
        news.push("The alert is firing again.".to_string());
    }
    if known.severity != alert.severity {
        let name = |severity: &Option<String>| severity.clone().unwrap_or("none".to_string());
        news.push(format!(
            "The severity of the alert changed from {} to {}.",
            name(&known.severity),
            name(&alert.severity)
        ));
    }
    Ok((!news.is_empty()).then(|| news.join(" ")))
}

async fn add_comment(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ChangeContext<'_>,
    caller: TenantUser,
    ticket_id: Uuid,
    body: &str,
) -> Result<(), ApiError> {
    let data = json!({ "ticket_id": ticket_id, "visibility": "internal", "body": body });
    let op = put_op("ticket_comments", Uuid::now_v7(), &data)?;
    apply_ops(tx, ctx.config, caller, ctx.request_id, &[op]).await?;
    Ok(())
}

/// Tell the open ticket that its alert is over, as the integration says. Returns what went wrong, if
/// the ticket got a comment instead of the configured status.
async fn resolve(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ChangeContext<'_>,
    caller: TenantUser,
    integration: &Integration,
    ticket_id: Uuid,
) -> Result<Option<String>, ApiError> {
    const COMMENT: &str = "The alert is resolved.";
    match (integration.on_resolve, &integration.resolve_status) {
        (ResolveAction::None, _) => Ok(None),
        (ResolveAction::Transition, Some(status)) => {
            if let Err(err) = ctx.schema.validate_status(INCIDENT, status, None) {
                add_comment(tx, ctx, caller, ticket_id, COMMENT).await?;
                return Ok(Some(err.to_string()));
            }
            let ticket = LockedTicket::lock(tx, ctx.tenant_id, ticket_id).await?;
            // Someone may have moved or closed the ticket just now.
            if ticket.status == *status || ctx.schema.is_closed_status(INCIDENT, &ticket.status) {
                return Ok(None);
            }
            let plan = plan_move(tx, ctx, &ticket, status).await?.ok_or_else(|| {
                ApiError::BusinessConflict(format!("moving to '{status}' needs approval"))
            })?;
            transition_status(tx, ctx, &ticket, &plan, None).await?;
            Ok(None)
        }
        _ => {
            add_comment(tx, ctx, caller, ticket_id, COMMENT).await?;
            Ok(None)
        }
    }
}

/// Open the Incident of an alert and remember that they belong together.
async fn open_ticket(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ChangeContext<'_>,
    caller: TenantUser,
    integration: &Integration,
    alert: &Alert,
) -> Result<(Uuid, String), ApiError> {
    let id = Uuid::now_v7();
    let data = ticket_data(ctx.schema, &integration.severity_map, alert, caller.user_id);
    let op = put_op("tickets", id, &data)?;
    let mut keys = apply_ops(tx, ctx.config, caller, ctx.request_id, &[op]).await?;
    sqlx::query(
        "INSERT INTO ticket_external_refs
             (ticket_id, tenant_id, integration_id, fingerprint, url, severity)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(ctx.tenant_id)
    .bind(integration.id)
    .bind(&alert.fingerprint)
    .bind(&alert.url)
    .bind(&alert.severity)
    .execute(&mut **tx)
    .await?;
    Ok((id, keys.remove(&id.to_string()).unwrap_or_default()))
}

fn truncate(text: &str, max_chars: usize) -> String {
    text.trim().chars().take(max_chars).collect()
}

/// Fields of the Incident for an alert. What the tenant's schema does not (or no longer) have is left
/// out, since a ticket without a severity beats none.
fn ticket_data(
    schema: &TicketSchemaSnapshot,
    severity_map: &SeverityMap,
    alert: &Alert,
    requester_id: Uuid,
) -> Map<String, Value> {
    let mapping = alert
        .severity
        .as_ref()
        .and_then(|severity| severity_map.get(severity));
    let priority = mapping
        .and_then(|mapping| mapping.priority.as_deref())
        .filter(|priority| schema.validate_priority(priority, None).is_ok());
    let severity = mapping
        .and_then(|mapping| mapping.severity.as_deref())
        .filter(|key| schema.has_active_detail_option(INCIDENT, "severity", key));

    let mut details = Map::new();
    let mut set = |key: &str, kind: &str, value: Option<String>| {
        let field = schema.active_detail_field(INCIDENT, key);
        if field.is_some_and(|field| field.definition.field_kind == kind) {
            details.extend(value.map(|value| (key.to_string(), json!(value))));
        }
    };
    set("severity", "select", severity.map(str::to_string));
    let service = alert.service.as_deref();
    set(
        "affected_service",
        "text",
        service.map(|service| truncate(service, MAX_DETAIL_TEXT_CHARS)),
    );
    set(
        "detected_at",
        "datetime",
        Some(
            alert
                .detected_at
                .unwrap_or_else(Utc::now)
                .format("%Y-%m-%dT%H:%M:%SZ")
                .to_string(),
        ),
    );

    let title = truncate(&alert.title, MAX_TICKET_TITLE_CHARS);
    let mut data = Map::new();
    data.insert("ticket_type".to_string(), json!(INCIDENT.as_str()));
    data.insert(
        "title".to_string(),
        json!(if title.is_empty() {
            format!("Alert {}", truncate(&alert.fingerprint, 100))
        } else {
            title
        }),
    );
    data.insert(
        "description".to_string(),
        json!(truncate(&alert.description, MAX_TICKET_DESCRIPTION_CHARS)),
    );
    data.insert("requester_id".to_string(), json!(requester_id));
    data.insert("details".to_string(), Value::Object(details));
    if let Some(priority) = priority {
        data.insert("priority".to_string(), json!(priority));
    }
    data
}

/// Get the alert that opened a ticket, or `null` for other tickets.
#[utoipa::path(
    get,
    path = "/api/v1/tickets/{id}/external-ref",
    operation_id = "tickets_get_external_ref",
    tag = "tickets",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Ticket UUID")),
    responses(
        (status = 200, description = "Alert of the ticket, if any", body = ApiResponse<TicketExternalRef>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
    )
)]
pub async fn get_ticket_external_ref(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(ticket_id): Path<Uuid>,
) -> Result<ApiOk<Option<TicketExternalRef>>, ApiError> {
    ensure_ticket_exists(&state.pool, operator.tenant_id, ticket_id).await?;
    let external_ref = sqlx::query_as(
        "SELECT k.name AS integration_name, i.source, r.fingerprint, r.url, r.severity,
                r.occurrence_count, r.last_fired_at, r.resolved_at
         FROM ticket_external_refs r
         JOIN alert_integrations i ON i.id = r.integration_id
         JOIN api_keys k ON k.id = i.api_key_id
         WHERE r.ticket_id = $1 AND r.tenant_id = $2",
    )
    .bind(ticket_id)
    .bind(operator.tenant_id)
    .fetch_optional(&state.pool)
    .await?;
    Ok(ApiOk(external_ref))
}

/// Delete entries of the ingestion log that are past [`LOG_RETENTION_DAYS`], in batches that stay
/// below the statement timeout. Returns how many there were.
pub async fn purge_ingest_logs(pool: &PgPool) -> Result<u64, sqlx::Error> {
    const BATCH: u64 = 5_000;
    let mut total = 0;
    loop {
        let deleted = sqlx::query(
            "DELETE FROM alert_ingest_logs
             WHERE id IN (
                 SELECT id FROM alert_ingest_logs
                 WHERE created_at < NOW() - make_interval(days => $1)
                 LIMIT $2
                 FOR UPDATE SKIP LOCKED
             )",
        )
        .bind(LOG_RETENTION_DAYS as i32)
        .bind(BATCH as i64)
        .execute(pool)
        .await?
        .rows_affected();
        total += deleted;
        if deleted < BATCH {
            return Ok(total);
        }
    }
}
