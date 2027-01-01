use axum::extract::{Path, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::types::Json as SqlJson;
use utoipa::ToSchema;
use uuid::Uuid;

use super::{
    get_ticket_external_ref, ingest_alerts, AlertOutcome, AlertSource, ResolveAction, SeverityMap,
    SeverityMapping, INCIDENT,
};
use crate::api_keys::{self, issuing_admin, validate_expiry, ApiKeyScope};
use crate::auth::{AdminUser, AuthUser};
use crate::error::{ApiError, ErrorResponse};
use crate::groups::validate_name;
use crate::query::{fetch_page, ColumnKind, ListColumn, Page, PageParams};
use crate::response::{ApiOk, ApiResponse};
use crate::schema::TicketSchemaSnapshot;
use crate::AppState;

const MAX_SEVERITIES: usize = 50;
const MAX_SEVERITY_CHARS: usize = 100;
/// Severities that tools commonly use, for the map of a new integration.
const DEFAULT_SEVERITIES: [(&[&str], &str, &str); 4] = [
    (&["critical", "p1"], "urgent", "sev1"),
    (&["error", "high", "p2"], "high", "sev2"),
    (&["warning", "medium", "p3"], "medium", "sev3"),
    (&["info", "low", "p4", "p5"], "low", "sev4"),
];

const INTEGRATION_COLUMNS: &str = "i.id, k.name, i.api_key_id, k.key_prefix, k.expires_at,
     k.revoked_at, i.source, i.severity_map, i.on_resolve, i.resolve_status, i.created_at,
     i.updated_at";

/// Integration fields clients can filter and sort by.
const INTEGRATION_LIST: &[ListColumn] = &[
    ListColumn::new("id", "i.id", ColumnKind::Uuid),
    ListColumn::new("name", "k.name", ColumnKind::Text).sorted_by("lower(k.name)"),
    ListColumn::new(
        "source",
        "i.source",
        ColumnKind::Enum(&["alertmanager", "grafana", "datadog", "generic"]),
    ),
    ListColumn::new("is_revoked", "(k.revoked_at IS NOT NULL)", ColumnKind::Bool),
    ListColumn::new("created_at", "i.created_at", ColumnKind::Timestamp),
];

/// Ingestion log fields clients can filter and sort by.
const LOG_LIST: &[ListColumn] = &[
    ListColumn::new("id", "l.id", ColumnKind::Uuid),
    ListColumn::new("integration_id", "l.integration_id", ColumnKind::Uuid),
    ListColumn::new("fingerprint", "l.fingerprint", ColumnKind::Text),
    ListColumn::new(
        "outcome",
        "l.outcome",
        ColumnKind::Enum(&[
            "created", "updated", "repeated", "resolved", "ignored", "failed",
        ]),
    ),
    ListColumn::new("created_at", "l.created_at", ColumnKind::Timestamp),
];

/// Build the router for receiving alerts and managing alert integrations.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/integrations/alerts", post(ingest_alerts))
        .route(
            "/api/v1/tickets/{id}/external-ref",
            get(get_ticket_external_ref),
        )
        .route(
            "/api/v1/alert-integrations",
            get(list_alert_integrations).post(create_alert_integration),
        )
        .route("/api/v1/alert-integrations/logs", get(list_alert_logs))
        .route(
            "/api/v1/alert-integrations/{id}",
            patch(update_alert_integration),
        )
}

/// Alert integration with the state of its API key.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct AlertIntegrationResponse {
    /// Integration UUID.
    pub id: Uuid,
    /// Name of the integration, its API key and its service account.
    pub name: String,
    /// API key that the tool sends. Rotate or revoke it at `/api/v1/api-keys/{id}`.
    pub api_key_id: Uuid,
    /// First characters of the key.
    pub key_prefix: String,
    /// When the key stops working; `null` if never.
    pub expires_at: Option<DateTime<Utc>>,
    /// When the key was revoked, which ends the integration.
    pub revoked_at: Option<DateTime<Utc>>,
    /// Tool that sends the alerts.
    pub source: AlertSource,
    /// Ticket fields by severity of the alert, in lower case.
    #[schema(value_type = std::collections::BTreeMap<String, SeverityMapping>)]
    pub severity_map: SqlJson<SeverityMap>,
    /// What happens to the ticket when the alert is resolved.
    pub on_resolve: ResolveAction,
    /// Incident status that `transition` moves the ticket to.
    pub resolve_status: Option<String>,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Last update timestamp.
    pub updated_at: DateTime<Utc>,
}

/// A new integration. This is the only response that contains the secret of its key.
#[derive(Debug, Serialize, ToSchema)]
pub struct AlertIntegrationSecretResponse {
    /// The integration.
    pub integration: AlertIntegrationResponse,
    /// API key to send as `Authorization: Bearer <secret>`. It cannot be shown again.
    pub secret: String,
}

/// Request payload for `POST /api/v1/alert-integrations`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateAlertIntegrationRequest {
    /// Name (trimmed, 1..=200 characters).
    pub name: String,
    /// Tool that sends the alerts; cannot be changed later.
    pub source: AlertSource,
    /// When the key stops working; omit or `null` for never.
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
}

/// Request payload for `PATCH /api/v1/alert-integrations/{id}`. Fields left out keep their value.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateAlertIntegrationRequest {
    /// Replacement for the whole map.
    #[serde(default)]
    #[schema(value_type = Option<std::collections::BTreeMap<String, SeverityMapping>>)]
    pub severity_map: Option<SeverityMap>,
    /// What happens to the ticket when the alert is resolved.
    #[serde(default)]
    pub on_resolve: Option<ResolveAction>,
    /// Active Incident status; required with, and only allowed with, `transition`.
    #[serde(default)]
    pub resolve_status: Option<String>,
}

/// What became of one alert.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub struct AlertLogItem {
    /// Entry UUID.
    pub id: Uuid,
    /// Integration that received the alert.
    pub integration_id: Uuid,
    /// Name of that integration.
    pub integration_name: String,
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
    /// When it was received.
    pub created_at: DateTime<Utc>,
}

/// List the tenant's alert integrations, newest first by default.
///
/// Fields: `id`, `name`, `source`, `is_revoked`, `created_at`.
#[utoipa::path(
    get,
    path = "/api/v1/alert-integrations",
    operation_id = "alert_integrations_list",
    tag = "alerts",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "One page of the list", body = ApiResponse<Page<AlertIntegrationResponse>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn list_alert_integrations(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<AlertIntegrationResponse>>, ApiError> {
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        INTEGRATION_LIST,
        "-created_at",
        INTEGRATION_COLUMNS,
        |qb| {
            qb.push(
                " FROM alert_integrations i JOIN api_keys k ON k.id = i.api_key_id
                 WHERE i.tenant_id = ",
            );
            qb.push_bind(admin.tenant_id);
        },
    )
    .await
    .map(ApiOk)
}

/// Create an alert integration with an API key of its own. The response is the only one that contains
/// the key.
///
/// It starts with a map of common severities and adds a comment when an alert is resolved.
#[utoipa::path(
    post,
    path = "/api/v1/alert-integrations",
    operation_id = "alert_integrations_create",
    tag = "alerts",
    security(("bearer_auth" = [])),
    request_body = CreateAlertIntegrationRequest,
    responses(
        (status = 201, description = "Created integration with its key", body = ApiResponse<AlertIntegrationSecretResponse>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required, and not through impersonation", body = ErrorResponse),
    )
)]
pub async fn create_alert_integration(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Json(req): Json<CreateAlertIntegrationRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let admin = issuing_admin(auth)?;
    let name = validate_name(&req.name)?;
    validate_expiry(req.expires_at)?;

    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, admin.tenant_id).await?;
    let issued = api_keys::insert_key(
        &mut tx,
        admin,
        &name,
        &[ApiKeyScope::AlertsIngest],
        req.expires_at,
        &headers,
    )
    .await?;
    let integration: AlertIntegrationResponse = sqlx::query_as(&format!(
        "WITH i AS (
             INSERT INTO alert_integrations
                 (id, tenant_id, api_key_id, source, severity_map, on_resolve)
             VALUES ($1, $2, $3, $4, $5, 'comment')
             RETURNING *
         )
         SELECT {INTEGRATION_COLUMNS} FROM i JOIN api_keys k ON k.id = i.api_key_id"
    ))
    .bind(Uuid::now_v7())
    .bind(admin.tenant_id)
    .bind(issued.api_key.id)
    .bind(req.source)
    .bind(SqlJson(default_severity_map(&schema)))
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        ApiOk(AlertIntegrationSecretResponse {
            integration,
            secret: issued.secret,
        }),
    ))
}

/// The common severities, as far as the tenant has the priorities and severities they stand for.
fn default_severity_map(schema: &TicketSchemaSnapshot) -> SeverityMap {
    DEFAULT_SEVERITIES
        .iter()
        .flat_map(|(names, priority, severity)| {
            let mapping = SeverityMapping {
                priority: schema
                    .validate_priority(priority, None)
                    .is_ok()
                    .then(|| priority.to_string()),
                severity: schema
                    .has_active_detail_option(INCIDENT, "severity", severity)
                    .then(|| severity.to_string()),
            };
            names
                .iter()
                .map(move |name| (name.to_string(), mapping.clone()))
        })
        .collect()
}

fn validate_severity_map(
    schema: &TicketSchemaSnapshot,
    map: SeverityMap,
) -> Result<SeverityMap, ApiError> {
    if map.len() > MAX_SEVERITIES {
        return Err(ApiError::Validation(format!(
            "severity_map must have at most {MAX_SEVERITIES} entries"
        )));
    }
    map.into_iter()
        .map(|(name, mapping)| {
            let name = name.trim().to_lowercase();
            if name.is_empty() || name.chars().count() > MAX_SEVERITY_CHARS {
                return Err(ApiError::Validation(format!(
                    "severities must be 1..={MAX_SEVERITY_CHARS} characters"
                )));
            }
            if let Some(priority) = &mapping.priority {
                schema.validate_priority(priority, None)?;
            }
            if let Some(severity) = &mapping.severity {
                if !schema.has_active_detail_option(INCIDENT, "severity", severity) {
                    return Err(ApiError::Validation(format!(
                        "invalid incident severity '{severity}'"
                    )));
                }
            }
            Ok((name, mapping))
        })
        .collect()
}

/// Change how an integration handles alerts.
#[utoipa::path(
    patch,
    path = "/api/v1/alert-integrations/{id}",
    operation_id = "alert_integrations_update",
    tag = "alerts",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Integration UUID")),
    request_body = UpdateAlertIntegrationRequest,
    responses(
        (status = 200, description = "Updated integration", body = ApiResponse<AlertIntegrationResponse>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Integration not found", body = ErrorResponse),
    )
)]
pub async fn update_alert_integration(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<UpdateAlertIntegrationRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let mut tx = state.pool.begin().await?;
    let schema = TicketSchemaSnapshot::load_tx(&mut tx, admin.tenant_id).await?;
    let select = format!(
        "SELECT {INTEGRATION_COLUMNS}
         FROM alert_integrations i JOIN api_keys k ON k.id = i.api_key_id
         WHERE i.id = $1 AND i.tenant_id = $2
         FOR UPDATE OF i"
    );
    let current: AlertIntegrationResponse = sqlx::query_as(&select)
        .bind(id)
        .bind(admin.tenant_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::NotFound)?;

    let severity_map = match req.severity_map {
        Some(map) => validate_severity_map(&schema, map)?,
        None => current.severity_map.0.clone(),
    };
    let on_resolve = req.on_resolve.unwrap_or(current.on_resolve);
    let resolve_status = match (on_resolve, req.resolve_status) {
        (ResolveAction::Transition, Some(status)) => {
            schema.validate_status(INCIDENT, &status, None)?;
            Some(status)
        }
        (ResolveAction::Transition, None) if current.resolve_status.is_some() => {
            current.resolve_status.clone()
        }
        (ResolveAction::Transition, None) => {
            return Err(ApiError::Validation(
                "on_resolve 'transition' needs a resolve_status".to_string(),
            ));
        }
        (_, Some(_)) => {
            return Err(ApiError::Validation(
                "resolve_status is only allowed with on_resolve 'transition'".to_string(),
            ));
        }
        (_, None) => None,
    };

    let mut diffs = Map::new();
    let mut compare = |field: &str, before: Value, after: Value| {
        if before != after {
            diffs.insert(
                field.to_string(),
                json!({ "before": before, "after": after }),
            );
        }
    };
    compare(
        "severity_map",
        json!(current.severity_map),
        json!(severity_map),
    );
    compare("on_resolve", json!(current.on_resolve), json!(on_resolve));
    compare(
        "resolve_status",
        json!(current.resolve_status),
        json!(resolve_status),
    );
    if diffs.is_empty() {
        return Ok(ApiOk(current));
    }

    sqlx::query(
        "UPDATE alert_integrations
         SET severity_map = $2, on_resolve = $3, resolve_status = $4, updated_at = NOW()
         WHERE id = $1",
    )
    .bind(id)
    .bind(SqlJson(severity_map))
    .bind(on_resolve)
    .bind(resolve_status)
    .execute(&mut *tx)
    .await?;
    api_keys::log(
        &mut tx,
        admin,
        current.api_key_id,
        "updated",
        Value::Object(diffs),
        &headers,
    )
    .await?;
    let updated: AlertIntegrationResponse = sqlx::query_as(&select)
        .bind(id)
        .bind(admin.tenant_id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(ApiOk(updated))
}

/// List what became of received alerts, newest first by default. Entries are kept for 30 days.
///
/// Fields: `id`, `integration_id`, `fingerprint`, `outcome`, `created_at`.
#[utoipa::path(
    get,
    path = "/api/v1/alert-integrations/logs",
    operation_id = "alert_integrations_list_logs",
    tag = "alerts",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "One page of the list", body = ApiResponse<Page<AlertLogItem>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn list_alert_logs(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<AlertLogItem>>, ApiError> {
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        LOG_LIST,
        "-created_at",
        "l.id, l.integration_id, k.name AS integration_name, l.fingerprint, l.outcome,
         l.ticket_id, t.ticket_key, l.error, l.created_at",
        |qb| {
            qb.push(
                " FROM alert_ingest_logs l
                 JOIN alert_integrations i ON i.id = l.integration_id
                 JOIN api_keys k ON k.id = i.api_key_id
                 LEFT JOIN tickets t ON t.id = l.ticket_id
                 WHERE l.tenant_id = ",
            );
            qb.push_bind(admin.tenant_id);
        },
    )
    .await
    .map(ApiOk)
}
