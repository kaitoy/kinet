//! API keys: how scripts and monitoring tools call the REST API without a person signing in.
//!
//! Every key has its own service account, a user with the role `service` that is recorded as the
//! author of what the key does. A key passes as an operator, but only on the endpoints listed for
//! its scopes in [`ENDPOINTS`]; everything else answers `403`. PowerSync accepts only access tokens
//! (JWTs), which no key can obtain, so keys cannot open sync sessions.

use axum::extract::{MatchedPath, Path, RawQuery, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::routes::{generate_token, hash_token};
use crate::auth::{AdminUser, AuthUser, Role, TenantUser};
use crate::error::{ApiError, ErrorResponse};
use crate::groups::validate_name;
use crate::query::{fetch_page, ColumnKind, ListColumn, Page, PageParams};
use crate::queues::present;
use crate::response::{request_id, ApiOk, ApiResponse};
use crate::AppState;

/// What every key starts with, which tells it from an access token.
pub(crate) const KEY_PREFIX: &str = "kinet_";
/// Characters of a key that are stored readable, [`KEY_PREFIX`] included.
const SHOWN_KEY_CHARS: usize = 12;

const KEY_COLUMNS: &str = "k.id, k.name, k.key_prefix, k.service_user_id, k.scopes, k.expires_at,
     k.last_used_at, k.revoked_at, k.created_by, c.display_name AS created_by_name, k.created_at";

/// Key fields clients can filter and sort by.
const KEY_LIST: &[ListColumn] = &[
    ListColumn::new("id", "k.id", ColumnKind::Uuid),
    ListColumn::new("name", "k.name", ColumnKind::Text).sorted_by("lower(k.name)"),
    ListColumn::new("expires_at", "k.expires_at", ColumnKind::Timestamp),
    ListColumn::new("last_used_at", "k.last_used_at", ColumnKind::Timestamp),
    ListColumn::new("is_revoked", "(k.revoked_at IS NOT NULL)", ColumnKind::Bool),
    ListColumn::new("created_at", "k.created_at", ColumnKind::Timestamp),
];

/// Audit log fields clients can filter and sort by.
const AUDIT_LOG_LIST: &[ListColumn] = &[
    ListColumn::new("id", "a.id", ColumnKind::Uuid),
    ListColumn::new("api_key_id", "a.api_key_id", ColumnKind::Uuid),
    ListColumn::new(
        "action",
        "a.action",
        ColumnKind::Enum(&["created", "updated", "rotated", "revoked"]),
    ),
    ListColumn::new("created_at", "a.created_at", ColumnKind::Timestamp),
];

/// Permission of an API key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
pub enum ApiKeyScope {
    /// Search and read tickets with their comments, links, watchers and history.
    #[serde(rename = "tickets:read")]
    TicketsRead,
    /// Create, update, reopen and comment on tickets. Without `tickets:read`, responses contain only
    /// the `id`, `ticket_key` and `version` of the ticket.
    #[serde(rename = "tickets:write")]
    TicketsWrite,
    /// Send alerts. Only for the key of an alert integration, which is created along with it.
    #[serde(rename = "alerts:ingest")]
    AlertsIngest,
}

impl ApiKeyScope {
    const fn as_str(self) -> &'static str {
        match self {
            Self::TicketsRead => "tickets:read",
            Self::TicketsWrite => "tickets:write",
            Self::AlertsIngest => "alerts:ingest",
        }
    }
}

/// Request extension of calls made with an API key that lacks [`ApiKeyScope::TicketsRead`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct WriteOnlyKey;

/// The endpoints API keys can call, with the scope each needs.
const ENDPOINTS: &[(&str, &str, ApiKeyScope)] = {
    use ApiKeyScope::{AlertsIngest, TicketsRead, TicketsWrite};
    &[
        ("GET", "/api/v1/schema", TicketsRead),
        ("GET", "/api/v1/tickets/search", TicketsRead),
        ("GET", "/api/v1/tickets/{id}", TicketsRead),
        ("GET", "/api/v1/tickets/{id}/comments", TicketsRead),
        ("GET", "/api/v1/tickets/{id}/links", TicketsRead),
        ("GET", "/api/v1/tickets/{id}/watchers", TicketsRead),
        ("GET", "/api/v1/tickets/{id}/audit-logs", TicketsRead),
        ("GET", "/api/v1/tickets/{id}/external-ref", TicketsRead),
        ("POST", "/api/v1/tickets", TicketsWrite),
        ("PATCH", "/api/v1/tickets/{id}", TicketsWrite),
        ("POST", "/api/v1/tickets/{id}/comments", TicketsWrite),
        ("POST", "/api/v1/tickets/{id}/reopen", TicketsWrite),
        ("POST", "/api/v1/integrations/alerts", AlertsIngest),
    ]
};

/// Build the router for admin API key management (`/api/v1/api-keys*`).
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/api-keys", get(list_api_keys).post(create_api_key))
        .route("/api/v1/api-keys/audit-logs", get(list_api_key_audit_logs))
        .route("/api/v1/api-keys/{id}/rotate", post(rotate_api_key))
        .route("/api/v1/api-keys/{id}/revoke", post(revoke_api_key))
}

/// Authenticate a request made with an API key as the key's service account.
///
/// Rejects with `401` if the key is unknown, revoked or expired or its tenant is inactive, and with
/// `403` if none of its scopes covers the endpoint. Marks the request with [`WriteOnlyKey`] if the
/// key may not read tickets.
pub(crate) async fn authenticate(
    state: &AppState,
    parts: &mut Parts,
    key: &str,
) -> Result<AuthUser, ApiError> {
    let row: Option<(Uuid, Uuid, Uuid, Vec<String>, i64, bool)> = sqlx::query_as(
        "SELECT k.id, k.tenant_id, k.service_user_id, k.scopes, u.token_version,
                COALESCE(k.last_used_at < NOW() - INTERVAL '1 minute', TRUE)
         FROM api_keys k
         JOIN users u ON u.id = k.service_user_id
         JOIN tenants t ON t.id = k.tenant_id
         WHERE k.key_hash = $1
           AND k.revoked_at IS NULL
           AND (k.expires_at IS NULL OR k.expires_at > NOW())
           AND u.is_active AND t.is_active",
    )
    .bind(hash_token(key))
    .fetch_optional(&state.pool)
    .await?;
    let (key_id, tenant_id, user_id, scopes, token_version, last_use_is_stale) =
        row.ok_or(ApiError::Unauthorized)?;

    let path = parts
        .extensions
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    let allowed = ENDPOINTS.iter().any(|(method, endpoint, scope)| {
        parts.method == *method
            && path == Some(*endpoint)
            && scopes.iter().any(|granted| granted == scope.as_str())
    });
    if !allowed {
        return Err(ApiError::Forbidden);
    }
    if !scopes
        .iter()
        .any(|granted| granted == ApiKeyScope::TicketsRead.as_str())
    {
        parts.extensions.insert(WriteOnlyKey);
    }

    // To the minute is enough, and spares busy keys a write per request.
    if last_use_is_stale {
        // Checked again, so that of requests that arrive together only the first one writes.
        sqlx::query(
            "UPDATE api_keys SET last_used_at = NOW()
             WHERE id = $1
               AND COALESCE(last_used_at < NOW() - INTERVAL '1 minute', TRUE)",
        )
        .bind(key_id)
        .execute(&state.pool)
        .await?;
    }
    Ok(AuthUser {
        user_id,
        role: Role::Operator,
        tenant_id: Some(tenant_id),
        impersonation_event_id: None,
        token_version,
    })
}

/// API key as admins see it, without the secret.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct ApiKeyResponse {
    /// Key UUID.
    pub id: Uuid,
    /// Name of the key and of its service account.
    pub name: String,
    /// First characters of the key, to recognize it by.
    pub key_prefix: String,
    /// User recorded as the author of what the key does.
    pub service_user_id: Uuid,
    /// What the key may do.
    #[schema(value_type = Vec<ApiKeyScope>)]
    pub scopes: Vec<String>,
    /// When the key stops working; `null` if never.
    pub expires_at: Option<DateTime<Utc>>,
    /// Last use, to the minute.
    pub last_used_at: Option<DateTime<Utc>>,
    /// When the key was revoked, if it was.
    pub revoked_at: Option<DateTime<Utc>>,
    /// Admin who created the key.
    pub created_by: Uuid,
    /// Display name of that admin.
    pub created_by_name: String,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// A new or rotated key. This is the only response that contains the secret.
#[derive(Debug, Serialize, ToSchema)]
pub struct ApiKeySecretResponse {
    /// The key's record.
    pub api_key: ApiKeyResponse,
    /// The key to send as `Authorization: Bearer <secret>`. It cannot be shown again.
    pub secret: String,
}

/// Request payload for `POST /api/v1/api-keys`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateApiKeyRequest {
    /// Name of the key and its service account (trimmed, 1..=200 characters).
    pub name: String,
    /// What the key may do; at least one.
    pub scopes: Vec<ApiKeyScope>,
    /// When the key stops working; omit or `null` for never.
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
}

/// Request payload for `POST /api/v1/api-keys/{id}/rotate`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RotateApiKeyRequest {
    /// New expiry; `null` for never, omit to keep the current one.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<DateTime<Utc>>, nullable)]
    pub expires_at: Option<Option<DateTime<Utc>>>,
}

/// Entry of the history of API keys.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub struct ApiKeyAuditLogItem {
    /// Entry UUID.
    pub id: Uuid,
    /// Key that changed.
    pub api_key_id: Uuid,
    /// Name of that key.
    pub api_key_name: String,
    /// Admin who changed it.
    pub actor_id: Uuid,
    /// Display name of that admin.
    pub actor_display_name: String,
    /// `created`, `updated` (the settings of its alert integration), `rotated` or `revoked`.
    pub action: String,
    /// Changed fields, each `{ before, after }`. Never contains a secret.
    #[schema(value_type = Object)]
    pub diffs: Value,
    /// Correlation ID of the request.
    pub request_id: Option<String>,
    /// When it happened.
    pub created_at: DateTime<Utc>,
}

/// The admin who may issue a key.
pub(crate) fn issuing_admin(auth: AuthUser) -> Result<TenantUser, ApiError> {
    let user = auth.acting_for_self()?;
    if user.role != Role::Admin {
        return Err(ApiError::Forbidden);
    }
    Ok(user)
}

fn validate_expiry(expires_at: Option<DateTime<Utc>>) -> Result<(), ApiError> {
    if expires_at.is_some_and(|at| at <= Utc::now()) {
        return Err(ApiError::Validation(
            "expires_at must be in the future".to_string(),
        ));
    }
    Ok(())
}

/// A new key and the part of it that is stored readable.
fn generate_key() -> (String, String) {
    let key = format!("{KEY_PREFIX}{}", generate_token());
    let shown = key[..SHOWN_KEY_CHARS].to_string();
    (key, shown)
}

async fn fetch_key(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
    id: Uuid,
) -> Result<ApiKeyResponse, ApiError> {
    sqlx::query_as(&format!(
        "SELECT {KEY_COLUMNS} FROM api_keys k JOIN users c ON c.id = k.created_by
         WHERE k.id = $1 AND k.tenant_id = $2
         FOR UPDATE OF k"
    ))
    .bind(id)
    .bind(tenant_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound)
}

/// Add an entry to the history of a key.
pub(crate) async fn log(
    tx: &mut Transaction<'_, Postgres>,
    actor: TenantUser,
    key_id: Uuid,
    action: &str,
    diffs: Value,
    headers: &HeaderMap,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO api_key_audit_logs
             (id, tenant_id, api_key_id, actor_id, action, diffs, request_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(Uuid::now_v7())
    .bind(actor.tenant_id)
    .bind(key_id)
    .bind(actor.user_id)
    .bind(action)
    .bind(diffs)
    .bind(request_id(headers))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Create a key with its service account, log it, and return it with the secret. Checks the name and
/// the expiry; the caller gets `admin` from [`issuing_admin`].
pub(crate) async fn insert_key(
    tx: &mut Transaction<'_, Postgres>,
    admin: TenantUser,
    name: &str,
    scopes: &[ApiKeyScope],
    expires_at: Option<DateTime<Utc>>,
    headers: &HeaderMap,
) -> Result<ApiKeySecretResponse, ApiError> {
    let name = validate_name(name)?;
    validate_expiry(expires_at)?;
    let id = Uuid::now_v7();
    let service_user_id = Uuid::now_v7();
    let (secret, key_prefix) = generate_key();
    let scopes: Vec<&str> = scopes.iter().map(|scope| scope.as_str()).collect();

    // `.invalid` is reserved, so the address that every user needs can never receive mail.
    sqlx::query(
        "INSERT INTO users (id, display_name, email, role, is_active, tenant_id)
         VALUES ($1, $2, $3, 'service', TRUE, $4)",
    )
    .bind(service_user_id)
    .bind(&name)
    .bind(format!("{service_user_id}@service.invalid"))
    .bind(admin.tenant_id)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO api_keys (id, tenant_id, name, key_prefix, key_hash, service_user_id, scopes,
                               expires_at, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(admin.tenant_id)
    .bind(&name)
    .bind(key_prefix)
    .bind(hash_token(&secret))
    .bind(service_user_id)
    .bind(&scopes)
    .bind(expires_at)
    .bind(admin.user_id)
    .execute(&mut **tx)
    .await?;
    let diffs = json!({
        "name": { "before": null, "after": name },
        "scopes": { "before": null, "after": scopes },
        "expires_at": { "before": null, "after": expires_at },
    });
    log(tx, admin, id, "created", diffs, headers).await?;

    Ok(ApiKeySecretResponse {
        api_key: fetch_key(tx, admin.tenant_id, id).await?,
        secret,
    })
}

/// List the tenant's API keys, newest first by default.
///
/// Fields: `id`, `name`, `expires_at`, `last_used_at`, `is_revoked`, `created_at`.
#[utoipa::path(
    get,
    path = "/api/v1/api-keys",
    operation_id = "api_keys_list",
    tag = "api-keys",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "One page of the list", body = ApiResponse<Page<ApiKeyResponse>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn list_api_keys(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<ApiKeyResponse>>, ApiError> {
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        KEY_LIST,
        "-created_at",
        KEY_COLUMNS,
        |qb| {
            qb.push(" FROM api_keys k JOIN users c ON c.id = k.created_by WHERE k.tenant_id = ");
            qb.push_bind(admin.tenant_id);
        },
    )
    .await
    .map(ApiOk)
}

/// Create an API key. The response is the only one that contains the secret.
#[utoipa::path(
    post,
    path = "/api/v1/api-keys",
    operation_id = "api_keys_create",
    tag = "api-keys",
    security(("bearer_auth" = [])),
    request_body = CreateApiKeyRequest,
    responses(
        (status = 201, description = "Created key with its secret", body = ApiResponse<ApiKeySecretResponse>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required, and not through impersonation", body = ErrorResponse),
    )
)]
pub async fn create_api_key(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Json(req): Json<CreateApiKeyRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let admin = issuing_admin(auth)?;
    if req.scopes.contains(&ApiKeyScope::AlertsIngest) {
        return Err(ApiError::Validation(
            "a key with the scope alerts:ingest comes with an alert integration; create one instead"
                .to_string(),
        ));
    }
    let mut scopes = req.scopes;
    scopes.sort_unstable();
    scopes.dedup();
    if scopes.is_empty() {
        return Err(ApiError::Validation(
            "at least one scope is required".to_string(),
        ));
    }

    let mut tx = state.pool.begin().await?;
    let created = insert_key(&mut tx, admin, &req.name, &scopes, req.expires_at, &headers).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, ApiOk(created)))
}

/// Replace a key's secret. The old one stops working at once; the service account stays.
#[utoipa::path(
    post,
    path = "/api/v1/api-keys/{id}/rotate",
    operation_id = "api_keys_rotate",
    tag = "api-keys",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "API key UUID")),
    request_body = RotateApiKeyRequest,
    responses(
        (status = 200, description = "Key with its new secret", body = ApiResponse<ApiKeySecretResponse>),
        (status = 400, description = "The expiry is in the past", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required, and not through impersonation", body = ErrorResponse),
        (status = 404, description = "Key not found", body = ErrorResponse),
        (status = 409, description = "The key is revoked", body = ErrorResponse),
    )
)]
pub async fn rotate_api_key(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<RotateApiKeyRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let admin = issuing_admin(auth)?;
    let mut tx = state.pool.begin().await?;
    let current = fetch_key(&mut tx, admin.tenant_id, id).await?;
    if current.revoked_at.is_some() {
        return Err(ApiError::BusinessConflict(
            "a revoked API key cannot be rotated; create a new one".to_string(),
        ));
    }
    let expires_at = req.expires_at.unwrap_or(current.expires_at);
    validate_expiry(expires_at)?;

    let (secret, key_prefix) = generate_key();
    sqlx::query(
        "UPDATE api_keys SET key_prefix = $2, key_hash = $3, expires_at = $4 WHERE id = $1",
    )
    .bind(id)
    .bind(&key_prefix)
    .bind(hash_token(&secret))
    .bind(expires_at)
    .execute(&mut *tx)
    .await?;
    let mut diffs = json!({
        "key_prefix": { "before": current.key_prefix, "after": key_prefix },
    });
    if expires_at != current.expires_at {
        diffs["expires_at"] = json!({ "before": current.expires_at, "after": expires_at });
    }
    log(&mut tx, admin, id, "rotated", diffs, &headers).await?;
    let api_key = fetch_key(&mut tx, admin.tenant_id, id).await?;
    tx.commit().await?;
    Ok(ApiOk(ApiKeySecretResponse { api_key, secret }))
}

/// Revoke a key for good. Revoking it again changes nothing.
#[utoipa::path(
    post,
    path = "/api/v1/api-keys/{id}/revoke",
    operation_id = "api_keys_revoke",
    tag = "api-keys",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "API key UUID")),
    responses(
        (status = 200, description = "Revoked key", body = ApiResponse<ApiKeyResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Key not found", body = ErrorResponse),
    )
)]
pub async fn revoke_api_key(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let mut tx = state.pool.begin().await?;
    let mut key = fetch_key(&mut tx, admin.tenant_id, id).await?;
    if key.revoked_at.is_none() {
        key.revoked_at = sqlx::query_scalar(
            "UPDATE api_keys SET revoked_at = NOW() WHERE id = $1 RETURNING revoked_at",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        let diffs = json!({ "revoked_at": { "before": null, "after": key.revoked_at } });
        log(&mut tx, admin, id, "revoked", diffs, &headers).await?;
    }
    tx.commit().await?;
    Ok(ApiOk(key))
}

/// List who created, rotated and revoked API keys, newest first by default.
///
/// Fields: `id`, `api_key_id`, `action`, `created_at`.
#[utoipa::path(
    get,
    path = "/api/v1/api-keys/audit-logs",
    operation_id = "api_keys_list_audit_logs",
    tag = "api-keys",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "One page of the list", body = ApiResponse<Page<ApiKeyAuditLogItem>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn list_api_key_audit_logs(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<ApiKeyAuditLogItem>>, ApiError> {
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        AUDIT_LOG_LIST,
        "-created_at",
        "a.id, a.api_key_id, k.name AS api_key_name, a.actor_id,
         u.display_name AS actor_display_name, a.action, a.diffs, a.request_id, a.created_at",
        |qb| {
            qb.push(
                " FROM api_key_audit_logs a
                 JOIN api_keys k ON k.id = a.api_key_id
                 JOIN users u ON u.id = a.actor_id
                 WHERE a.tenant_id = ",
            );
            qb.push_bind(admin.tenant_id);
        },
    )
    .await
    .map(ApiOk)
}
