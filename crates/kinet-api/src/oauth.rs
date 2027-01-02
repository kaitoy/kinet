//! OAuth 2.1 authorization server for MCP clients: discovery, consent, tokens, and the apps a user
//! has connected.
//!
//! Clients are public and identify themselves by the URL of a Client ID Metadata Document, which is
//! fetched only from [`Config::mcp_client_hosts`](crate::config::Config::mcp_client_hosts). Tokens
//! are opaque and valid at [`MCP_PATH`] only: the REST API accepts nothing but its own JWTs.

use axum::extract::rejection::FormRejection;
use axum::extract::{Path, Query, RawQuery, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Form, Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::routes::{generate_token, hash_token};
use crate::auth::{AuthUser, Role, TenantUser};
use crate::error::{ApiError, ErrorResponse};
use crate::notifications::smtp::BoxFuture;
use crate::query::{fetch_page, ColumnKind, ListColumn, Page, PageParams};
use crate::response::{ApiOk, ApiResponse};
use crate::AppState;

/// Path of the MCP endpoint below `APP_BASE_URL`.
pub const MCP_PATH: &str = "/mcp";
/// The only scope: everything the user may do with tickets.
pub const MCP_SCOPE: &str = "tickets";

/// How long an exchanged refresh token still works, so that a client whose response got lost, or
/// that refreshed twice at once, is not mistaken for a thief.
const REFRESH_REUSE_GRACE_SECS: i64 = 30;
const MAX_METADATA_BYTES: usize = 64 * 1024;
const METADATA_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
const MAX_CLIENT_NAME_CHARS: usize = 100;

/// Fields users can filter and sort their connected apps by.
const CONNECTION_LIST: &[ListColumn] = &[
    ListColumn::new("id", "id", ColumnKind::Uuid),
    ListColumn::new("client_name", "client_name", ColumnKind::Text),
    ListColumn::new("created_at", "created_at", ColumnKind::Timestamp),
    ListColumn::new("last_used_at", "last_used_at", ColumnKind::Timestamp),
];

/// Build the router for OAuth discovery, consent, tokens, and connected apps.
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/.well-known/oauth-protected-resource",
            get(protected_resource_metadata),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(protected_resource_metadata),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(authorization_server_metadata),
        )
        .route("/oauth/token", post(issue_token))
        .route(
            "/api/v1/oauth/authorization",
            get(preview_authorization).post(decide_authorization),
        )
        .route("/api/v1/oauth/connections", get(list_connections))
        .route("/api/v1/oauth/connections/{id}", delete(delete_connection))
}

/// Downloads client metadata documents. Tests replace it to stay off the network.
pub trait ClientMetadataFetcher: Send + Sync {
    /// Return the body of the document at `url`, whose host the caller has checked.
    fn fetch<'a>(&'a self, url: &'a Url) -> BoxFuture<'a, Result<Vec<u8>, ApiError>>;
}

/// [`ClientMetadataFetcher`] over HTTPS, without redirects and with a time and size limit.
pub struct ReqwestClientMetadataFetcher(reqwest::Client);

impl ReqwestClientMetadataFetcher {
    /// Build the HTTP client.
    pub fn new() -> Result<Self, reqwest::Error> {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .https_only(true)
            .timeout(METADATA_TIMEOUT)
            .build()
            .map(Self)
    }
}

impl ClientMetadataFetcher for ReqwestClientMetadataFetcher {
    fn fetch<'a>(&'a self, url: &'a Url) -> BoxFuture<'a, Result<Vec<u8>, ApiError>> {
        Box::pin(async move {
            let failed = |err: reqwest::Error| {
                tracing::warn!(error = %err, "failed to fetch OAuth client metadata");
                ApiError::BadGateway("could not load the app's client metadata".to_string())
            };
            let request = self.0.get(url.clone());
            let mut response = request
                .header(header::ACCEPT, "application/json")
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(failed)?;
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(failed)? {
                body.extend_from_slice(&chunk);
                if body.len() > MAX_METADATA_BYTES {
                    return Err(ApiError::BadGateway(
                        "the app's client metadata is too large".to_string(),
                    ));
                }
            }
            Ok(body)
        })
    }
}

/// Origin of this server as the OAuth issuer, or `404` while MCP is off.
fn issuer(state: &AppState) -> Result<&str, ApiError> {
    state
        .config
        .app_base_url
        .as_deref()
        .ok_or(ApiError::NotFound)
}

/// `WWW-Authenticate` value that points MCP clients to the authorization server.
pub(crate) fn bearer_challenge(issuer: &str, token_rejected: bool) -> String {
    let error = if token_rejected {
        "error=\"invalid_token\", "
    } else {
        ""
    };
    format!(
        "Bearer {error}resource_metadata=\"{issuer}/.well-known/oauth-protected-resource{MCP_PATH}\", scope=\"{MCP_SCOPE}\""
    )
}

/// RFC 9728 metadata of the MCP endpoint.
#[derive(Debug, Serialize, ToSchema)]
pub struct ProtectedResourceMetadata {
    /// URL of the MCP endpoint, exactly as clients must enter it.
    pub resource: String,
    pub resource_name: &'static str,
    pub authorization_servers: Vec<String>,
    pub scopes_supported: Vec<&'static str>,
    pub bearer_methods_supported: Vec<&'static str>,
}

/// Describe the MCP endpoint to OAuth clients.
#[utoipa::path(
    get,
    path = "/.well-known/oauth-protected-resource/mcp",
    operation_id = "oauth_protected_resource",
    tag = "oauth",
    responses(
        (status = 200, description = "RFC 9728 protected resource metadata", body = ProtectedResourceMetadata),
        (status = 404, description = "MCP is off because APP_BASE_URL is not set", body = ErrorResponse),
    )
)]
pub async fn protected_resource_metadata(
    State(state): State<AppState>,
) -> Result<Json<ProtectedResourceMetadata>, ApiError> {
    let issuer = issuer(&state)?;
    Ok(Json(ProtectedResourceMetadata {
        resource: format!("{issuer}{MCP_PATH}"),
        resource_name: "kinet",
        authorization_servers: vec![issuer.to_string()],
        scopes_supported: vec![MCP_SCOPE],
        bearer_methods_supported: vec!["header"],
    }))
}

/// RFC 8414 metadata of this authorization server.
#[derive(Debug, Serialize, ToSchema)]
pub struct AuthorizationServerMetadata {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub response_types_supported: Vec<&'static str>,
    pub grant_types_supported: Vec<&'static str>,
    pub code_challenge_methods_supported: Vec<&'static str>,
    pub token_endpoint_auth_methods_supported: Vec<&'static str>,
    pub scopes_supported: Vec<&'static str>,
    pub client_id_metadata_document_supported: bool,
    pub authorization_response_iss_parameter_supported: bool,
}

/// Describe the authorization server to OAuth clients.
#[utoipa::path(
    get,
    path = "/.well-known/oauth-authorization-server",
    operation_id = "oauth_authorization_server",
    tag = "oauth",
    responses(
        (status = 200, description = "RFC 8414 authorization server metadata", body = AuthorizationServerMetadata),
        (status = 404, description = "MCP is off because APP_BASE_URL is not set", body = ErrorResponse),
    )
)]
pub async fn authorization_server_metadata(
    State(state): State<AppState>,
) -> Result<Json<AuthorizationServerMetadata>, ApiError> {
    let issuer = issuer(&state)?;
    Ok(Json(AuthorizationServerMetadata {
        issuer: issuer.to_string(),
        authorization_endpoint: format!("{issuer}/oauth/authorize"),
        token_endpoint: format!("{issuer}/oauth/token"),
        response_types_supported: vec!["code"],
        grant_types_supported: vec!["authorization_code", "refresh_token"],
        code_challenge_methods_supported: vec!["S256"],
        token_endpoint_auth_methods_supported: vec!["none"],
        scopes_supported: vec![MCP_SCOPE],
        client_id_metadata_document_supported: true,
        authorization_response_iss_parameter_supported: true,
    }))
}

/// OAuth authorization request, as the client put it in the URL of the consent page.
#[derive(Debug, Clone, Default, Deserialize, ToSchema, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(default)]
pub struct AuthorizationRequest {
    /// Must be `code`.
    pub response_type: String,
    /// URL of the client's metadata document.
    pub client_id: String,
    pub redirect_uri: String,
    /// PKCE challenge.
    pub code_challenge: String,
    /// Must be `S256`.
    pub code_challenge_method: String,
    /// Opaque value handed back to the client.
    pub state: Option<String>,
    /// URL of the MCP endpoint the client wants to use.
    pub resource: Option<String>,
}

/// What the consent page shows about an authorization request.
#[derive(Debug, Serialize, ToSchema)]
pub struct AuthorizationPreview {
    /// Name the client gives itself.
    pub client_name: String,
    /// Host that vouches for the client by serving its metadata.
    pub client_host: String,
    /// Host the browser returns to.
    pub redirect_host: String,
    /// Whether that is the user's own computer, where any program could be listening.
    pub redirect_is_local: bool,
}

/// Request payload for `POST /api/v1/oauth/authorization`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct AuthorizationDecisionRequest {
    pub request: AuthorizationRequest,
    /// Whether the user lets the client act on their behalf.
    pub approve: bool,
}

/// Where the browser goes after the user decided.
#[derive(Debug, Serialize, ToSchema)]
pub struct AuthorizationDecisionResponse {
    pub redirect_to: String,
}

#[derive(Debug, Deserialize)]
struct ClientMetadata {
    client_id: String,
    client_name: String,
    redirect_uris: Vec<String>,
}

/// An authorization request whose client and redirect URI are genuine.
struct ValidAuthorization {
    client_name: String,
    client_host: String,
    redirect: Url,
}

fn invalid(message: &str) -> ApiError {
    ApiError::Validation(message.to_string())
}

/// Parse a client ID that is the URL of a metadata document on one of the `trusted` hosts.
fn parse_client_id(client_id: &str, trusted: &[String]) -> Result<Url, ApiError> {
    let url = Url::parse(client_id).map_err(|_| invalid("client_id must be a URL"))?;
    let plain = url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.path() != "/";
    if !plain {
        return Err(invalid(
            "client_id must be the https URL of a client metadata document",
        ));
    }
    let host = url.host_str().unwrap_or_default();
    if !trusted.iter().any(|allowed| allowed == host) {
        return Err(ApiError::Validation(format!(
            "apps from '{host}' may not connect to this server"
        )));
    }
    Ok(url)
}

fn is_local(url: &Url) -> bool {
    matches!(
        url.host_str(),
        Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
    )
}

/// Return the requested redirect URI if the client registered it.
///
/// Apps on the user's computer listen on whatever port is free, so the port of a local one does
/// not count (RFC 8252, section 7.3).
fn match_redirect_uri(registered: &[String], requested: &str) -> Option<Url> {
    let url = Url::parse(requested).ok()?;
    let safe = url.fragment().is_none()
        && (url.scheme() == "https" || (url.scheme() == "http" && is_local(&url)));
    if !safe {
        return None;
    }
    let without_port = |url: &Url| {
        let mut url = url.clone();
        url.set_port(None).ok()?;
        Some(url)
    };
    let matches = registered.iter().any(|candidate| {
        candidate == requested
            || (url.scheme() == "http"
                && Url::parse(candidate).is_ok_and(|candidate| {
                    is_local(&candidate) && without_port(&candidate) == without_port(&url)
                }))
    });
    matches.then_some(url)
}

/// Check that the request's `resource`, if any, is this server's MCP endpoint. Compares parsed URLs,
/// since clients may lowercase the host or drop the default port of the configured address.
fn is_our_resource(issuer: &str, resource: Option<&str>) -> bool {
    resource.is_none_or(|resource| {
        let ours = Url::parse(&format!("{issuer}{MCP_PATH}"));
        ours.is_ok_and(|ours| Url::parse(resource.trim_end_matches('/')) == Ok(ours))
    })
}

async fn validate_authorization(
    state: &AppState,
    request: &AuthorizationRequest,
) -> Result<ValidAuthorization, ApiError> {
    let issuer = issuer(state)?;
    if request.response_type != "code" {
        return Err(invalid("response_type must be 'code'"));
    }
    if request.code_challenge_method != "S256" {
        return Err(invalid("code_challenge_method must be 'S256'"));
    }
    let challenge = URL_SAFE_NO_PAD.decode(&request.code_challenge);
    if !challenge.is_ok_and(|digest| digest.len() == 32) {
        return Err(invalid("code_challenge must be a SHA-256 digest"));
    }
    if !is_our_resource(issuer, request.resource.as_deref()) {
        return Err(ApiError::Validation(format!(
            "resource must be '{issuer}{MCP_PATH}'"
        )));
    }

    let url = parse_client_id(&request.client_id, &state.config.mcp_client_hosts)?;
    let document = state.oauth_clients.fetch(&url).await?;
    let client: ClientMetadata = serde_json::from_slice(&document)
        .map_err(|_| invalid("the app's client metadata is malformed"))?;
    if client.client_id != request.client_id {
        return Err(invalid("the app's client metadata names another client"));
    }
    let redirect = match_redirect_uri(&client.redirect_uris, &request.redirect_uri)
        .ok_or_else(|| invalid("redirect_uri is not registered for this app"))?;
    let client_name: String = client
        .client_name
        .trim()
        .chars()
        .take(MAX_CLIENT_NAME_CHARS)
        .collect();
    if client_name.is_empty() {
        return Err(invalid("the app's client metadata has no name"));
    }
    Ok(ValidAuthorization {
        client_name,
        client_host: url.host_str().unwrap_or_default().to_string(),
        redirect,
    })
}

/// Check an app's authorization request and describe it for the consent page.
#[utoipa::path(
    get,
    path = "/api/v1/oauth/authorization",
    operation_id = "oauth_preview_authorization",
    tag = "oauth",
    security(("bearer_auth" = [])),
    params(AuthorizationRequest),
    responses(
        (status = 200, description = "The app asking for access", body = ApiResponse<AuthorizationPreview>),
        (status = 400, description = "Invalid request or untrusted app", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admins and impersonated sessions cannot connect apps", body = ErrorResponse),
        (status = 404, description = "MCP is off because APP_BASE_URL is not set", body = ErrorResponse),
        (status = 502, description = "The app's client metadata could not be loaded", body = ErrorResponse),
    )
)]
pub async fn preview_authorization(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(request): Query<AuthorizationRequest>,
) -> Result<ApiOk<AuthorizationPreview>, ApiError> {
    auth.acting_for_self()?;
    let valid = validate_authorization(&state, &request).await?;
    Ok(ApiOk(AuthorizationPreview {
        client_name: valid.client_name,
        client_host: valid.client_host,
        redirect_host: valid.redirect.host_str().unwrap_or_default().to_string(),
        redirect_is_local: is_local(&valid.redirect),
    }))
}

/// Record the user's decision and return the address that hands it to the app.
#[utoipa::path(
    post,
    path = "/api/v1/oauth/authorization",
    operation_id = "oauth_decide_authorization",
    tag = "oauth",
    security(("bearer_auth" = [])),
    request_body = AuthorizationDecisionRequest,
    responses(
        (status = 200, description = "Where to send the browser", body = ApiResponse<AuthorizationDecisionResponse>),
        (status = 400, description = "Invalid request or untrusted app", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admins and impersonated sessions cannot connect apps", body = ErrorResponse),
        (status = 404, description = "MCP is off because APP_BASE_URL is not set", body = ErrorResponse),
        (status = 502, description = "The app's client metadata could not be loaded", body = ErrorResponse),
    )
)]
pub async fn decide_authorization(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(AuthorizationDecisionRequest { request, approve }): Json<AuthorizationDecisionRequest>,
) -> Result<ApiOk<AuthorizationDecisionResponse>, ApiError> {
    let user = auth.acting_for_self()?;
    let valid = validate_authorization(&state, &request).await?;
    let (key, value) = if approve {
        let code = create_connection(
            &state,
            user,
            auth.token_version,
            &request,
            &valid.client_name,
        )
        .await?;
        ("code", code)
    } else {
        ("error", "access_denied".to_string())
    };
    let mut redirect = valid.redirect;
    redirect
        .query_pairs_mut()
        .append_pair(key, &value)
        .extend_pairs(request.state.iter().map(|state| ("state", state)))
        .append_pair("iss", issuer(&state)?);
    Ok(ApiOk(AuthorizationDecisionResponse {
        redirect_to: redirect.into(),
    }))
}

/// Store the connection the user agreed to and return its authorization code.
async fn create_connection(
    state: &AppState,
    user: TenantUser,
    token_version: i64,
    request: &AuthorizationRequest,
    client_name: &str,
) -> Result<String, ApiError> {
    let mut tx = state.pool.begin().await?;
    // The lock makes a simultaneous password change or deactivation wait, and then end this
    // connection too.
    sqlx::query("SELECT 1 FROM users WHERE id = $1 AND token_version = $2 AND is_active FOR SHARE")
        .bind(user.user_id)
        .bind(token_version)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    // Connections that were never completed, or whose app stayed away until its token expired.
    sqlx::query(&format!(
        "DELETE FROM oauth_connections c
         WHERE c.tenant_id = $1 AND c.user_id = $2
           AND c.created_at < NOW() - INTERVAL '10 minutes'
           AND NOT {IS_RENEWABLE}"
    ))
    .bind(user.tenant_id)
    .bind(user.user_id)
    .execute(&mut *tx)
    .await?;

    let code = generate_token();
    sqlx::query(
        "INSERT INTO oauth_connections (
             id, tenant_id, user_id, client_id, client_name, code_hash, redirect_uri, code_challenge
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(Uuid::now_v7())
    .bind(user.tenant_id)
    .bind(user.user_id)
    .bind(&request.client_id)
    .bind(client_name)
    .bind(hash_token(&code))
    .bind(&request.redirect_uri)
    .bind(&request.code_challenge)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(code)
}

/// Form fields of `POST /oauth/token`.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct TokenRequest {
    /// `authorization_code` or `refresh_token`.
    pub grant_type: String,
    pub client_id: String,
    /// Authorization code (`authorization_code` only).
    pub code: Option<String>,
    /// The redirect URI of the authorization request (`authorization_code` only).
    pub redirect_uri: Option<String>,
    /// PKCE verifier (`authorization_code` only).
    pub code_verifier: Option<String>,
    /// Refresh token (`refresh_token` only).
    pub refresh_token: Option<String>,
    pub resource: Option<String>,
}

/// Successful response of `POST /oauth/token`.
#[derive(Debug, Serialize, ToSchema)]
pub struct TokenResponse {
    pub access_token: String,
    pub token_type: &'static str,
    /// Lifetime of the access token in seconds.
    pub expires_in: u64,
    /// Replaces the refresh token that was sent, if any.
    pub refresh_token: String,
    pub scope: &'static str,
}

/// Why `POST /oauth/token` refused, in the format of RFC 6749, section 5.2.
enum TokenError {
    Oauth(&'static str, &'static str),
    Api(ApiError),
}

impl<E: Into<ApiError>> From<E> for TokenError {
    fn from(err: E) -> Self {
        Self::Api(err.into())
    }
}

impl IntoResponse for TokenError {
    fn into_response(self) -> Response {
        match self {
            Self::Oauth(error, description) => (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": error, "error_description": description })),
            )
                .into_response(),
            Self::Api(err) => err.into_response(),
        }
    }
}

/// Exchange an authorization code or refresh token for new tokens.
#[utoipa::path(
    post,
    path = "/oauth/token",
    operation_id = "oauth_token",
    tag = "oauth",
    request_body(content = TokenRequest, content_type = "application/x-www-form-urlencoded"),
    responses(
        (status = 200, description = "New access and refresh token", body = TokenResponse),
        (status = 400, description = "RFC 6749 error object with `error` and `error_description`"),
        (status = 404, description = "MCP is off because APP_BASE_URL is not set", body = ErrorResponse),
    )
)]
pub async fn issue_token(
    State(state): State<AppState>,
    form: Result<Form<TokenRequest>, FormRejection>,
) -> Response {
    match exchange(&state, form).await {
        Ok(tokens) => ([(header::CACHE_CONTROL, "no-store")], Json(tokens)).into_response(),
        Err(err) => err.into_response(),
    }
}

async fn exchange(
    state: &AppState,
    form: Result<Form<TokenRequest>, FormRejection>,
) -> Result<TokenResponse, TokenError> {
    let issuer = issuer(state)?;
    let Ok(Form(request)) = form else {
        return Err(TokenError::Oauth("invalid_request", "malformed form body"));
    };
    if !is_our_resource(issuer, request.resource.as_deref()) {
        return Err(TokenError::Oauth(
            "invalid_target",
            "resource is not the MCP endpoint of this server",
        ));
    }
    match request.grant_type.as_str() {
        "authorization_code" => redeem_code(state, &request).await,
        "refresh_token" => rotate_refresh_token(state, &request).await,
        _ => Err(TokenError::Oauth(
            "unsupported_grant_type",
            "grant_type must be 'authorization_code' or 'refresh_token'",
        )),
    }
}

const INVALID_CODE: TokenError = TokenError::Oauth(
    "invalid_grant",
    "the authorization code is invalid, expired or used",
);
const INVALID_REFRESH_TOKEN: TokenError = TokenError::Oauth(
    "invalid_grant",
    "the refresh token is invalid, expired or revoked",
);

/// Lock the connection behind a refresh token, which serializes all exchanges for it. Returns
/// `false` unless it belongs to `client_id` and its user may still use it.
async fn lock_connection(
    tx: &mut Transaction<'_, Postgres>,
    connection_id: Uuid,
    client_id: &str,
) -> Result<bool, sqlx::Error> {
    let usable: Option<bool> = sqlx::query_scalar(
        "SELECT c.client_id = $2 AND u.is_active AND t.is_active
         FROM oauth_connections c
         JOIN users u ON u.id = c.user_id
         JOIN tenants t ON t.id = c.tenant_id
         WHERE c.id = $1
         FOR UPDATE OF c",
    )
    .bind(connection_id)
    .bind(client_id)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(usable == Some(true))
}

/// End a connection because one of its secrets was replayed: whoever sent it second, one of the
/// two holders is not the app.
async fn end_replayed(
    mut tx: Transaction<'_, Postgres>,
    connection_id: Uuid,
) -> Result<(), sqlx::Error> {
    tracing::warn!(%connection_id, "OAuth code or refresh token replayed; connection ended");
    sqlx::query("DELETE FROM oauth_connections WHERE id = $1")
        .bind(connection_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

#[derive(sqlx::FromRow)]
struct CodeRow {
    connection_id: Uuid,
    redirect_uri: String,
    code_challenge: String,
    is_used: bool,
    is_expired: bool,
}

async fn redeem_code(
    state: &AppState,
    request: &TokenRequest,
) -> Result<TokenResponse, TokenError> {
    let (Some(code), Some(redirect_uri), Some(verifier)) =
        (&request.code, &request.redirect_uri, &request.code_verifier)
    else {
        return Err(TokenError::Oauth(
            "invalid_request",
            "code, redirect_uri and code_verifier are required",
        ));
    };
    let mut tx = state.pool.begin().await?;
    // The lock serializes redemptions: a second one waits, and then sees that the code is used.
    let row: CodeRow = sqlx::query_as(
        "SELECT c.id AS connection_id, c.redirect_uri, c.code_challenge,
                c.last_used_at IS NOT NULL AS is_used,
                c.created_at <= NOW() - INTERVAL '1 minute' AS is_expired
         FROM oauth_connections c
         JOIN users u ON u.id = c.user_id
         JOIN tenants t ON t.id = c.tenant_id
         WHERE c.code_hash = $1 AND c.client_id = $2 AND u.is_active AND t.is_active
         FOR UPDATE OF c",
    )
    .bind(hash_token(code))
    .bind(&request.client_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(INVALID_CODE)?;
    if row.is_used {
        end_replayed(tx, row.connection_id).await?;
        return Err(INVALID_CODE);
    }
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    if row.is_expired || row.redirect_uri != *redirect_uri || row.code_challenge != challenge {
        return Err(INVALID_CODE);
    }
    issue_tokens(state, tx, row.connection_id).await
}

async fn rotate_refresh_token(
    state: &AppState,
    request: &TokenRequest,
) -> Result<TokenResponse, TokenError> {
    let Some(refresh_token) = &request.refresh_token else {
        return Err(TokenError::Oauth(
            "invalid_request",
            "refresh_token is required",
        ));
    };
    let token_hash = hash_token(refresh_token);
    let mut tx = state.pool.begin().await?;
    let connection_id: Uuid = sqlx::query_scalar(
        "SELECT connection_id FROM oauth_tokens WHERE token_hash = $1 AND kind = 'refresh'",
    )
    .bind(&token_hash)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(INVALID_REFRESH_TOKEN)?;
    if !lock_connection(&mut tx, connection_id, &request.client_id).await? {
        return Err(INVALID_REFRESH_TOKEN);
    }
    let (expires_at, used_at): (DateTime<Utc>, Option<DateTime<Utc>>) =
        sqlx::query_as("SELECT expires_at, used_at FROM oauth_tokens WHERE token_hash = $1")
            .bind(&token_hash)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(INVALID_REFRESH_TOKEN)?;
    if expires_at <= Utc::now() {
        return Err(INVALID_REFRESH_TOKEN);
    }
    if used_at.is_some_and(|at| at < Utc::now() - Duration::seconds(REFRESH_REUSE_GRACE_SECS)) {
        end_replayed(tx, connection_id).await?;
        return Err(INVALID_REFRESH_TOKEN);
    }
    sqlx::query("UPDATE oauth_tokens SET used_at = COALESCE(used_at, NOW()) WHERE token_hash = $1")
        .bind(&token_hash)
        .execute(&mut *tx)
        .await?;
    issue_tokens(state, tx, connection_id).await
}

/// Give a locked connection a new access and refresh token, and commit `tx`. Setting `last_used_at`
/// also marks its authorization code as used.
async fn issue_tokens(
    state: &AppState,
    mut tx: Transaction<'_, Postgres>,
    connection_id: Uuid,
) -> Result<TokenResponse, TokenError> {
    let expires_in = state.config.jwt_access_ttl_secs;
    let access_token = generate_token();
    let refresh_token = generate_token();
    sqlx::query("DELETE FROM oauth_tokens WHERE connection_id = $1 AND expires_at <= NOW()")
        .bind(connection_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO oauth_tokens (token_hash, connection_id, kind, expires_at)
         VALUES ($2, $1, 'access', $3), ($4, $1, 'refresh', $5)",
    )
    .bind(connection_id)
    .bind(hash_token(&access_token))
    .bind(Utc::now() + Duration::seconds(expires_in.cast_signed()))
    .bind(hash_token(&refresh_token))
    .bind(Utc::now() + Duration::days(state.config.refresh_ttl_days))
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE oauth_connections SET last_used_at = NOW() WHERE id = $1")
        .bind(connection_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(TokenResponse {
        access_token,
        token_type: "Bearer",
        expires_in,
        refresh_token,
        scope: MCP_SCOPE,
    })
}

/// Whether the app of connection `c` can still get access tokens. If not, it has to be connected
/// again.
const IS_RENEWABLE: &str = "EXISTS (
     SELECT 1 FROM oauth_tokens t
     WHERE t.connection_id = c.id AND t.kind = 'refresh' AND t.expires_at > NOW()
 )";

/// The connections that may be used: neither their user nor their tenant is disabled.
const USABLE_CONNECTIONS: &str = "oauth_connections c
     JOIN users u ON u.id = c.user_id AND u.is_active
     JOIN tenants t ON t.id = c.tenant_id AND t.is_active";

/// Return the user an MCP access token acts as, with their current role, or
/// [`ApiError::Unauthorized`].
pub(crate) async fn authenticate(
    state: &AppState,
    token: &str,
) -> Result<(AuthUser, ConnectionId), ApiError> {
    let sql = format!(
        "SELECT u.id, c.tenant_id, u.role, u.token_version, c.id
         FROM {USABLE_CONNECTIONS}
         JOIN oauth_tokens k ON k.connection_id = c.id
         WHERE k.token_hash = $1 AND k.kind = 'access' AND k.expires_at > NOW()"
    );
    let row: Option<(Uuid, Uuid, String, i64, Uuid)> = sqlx::query_as(&sql)
        .bind(hash_token(token))
        .fetch_optional(&state.pool)
        .await?;
    let (user_id, tenant_id, role, token_version, connection) =
        row.ok_or(ApiError::Unauthorized)?;
    let user = AuthUser {
        user_id,
        role: Role::parse(&role)?,
        tenant_id: Some(tenant_id),
        impersonation_event_id: None,
        token_version,
    };
    Ok((user, ConnectionId(connection)))
}

/// The app connection that an access token belongs to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ConnectionId(Uuid);

/// The current role of the user an app is connected to, or `None` if the app was disconnected or
/// stayed unused for too long, or the user or tenant disabled. For requests that outlive the check
/// of their access token.
pub(crate) async fn connected_role(
    state: &AppState,
    connection: ConnectionId,
) -> Result<Option<Role>, ApiError> {
    let sql = format!("SELECT u.role FROM {USABLE_CONNECTIONS} WHERE c.id = $1 AND {IS_RENEWABLE}");
    let role: Option<String> = sqlx::query_scalar(&sql)
        .bind(connection.0)
        .fetch_optional(&state.pool)
        .await?;
    role.as_deref().map(Role::parse).transpose()
}

/// An app that may act as the user at the MCP endpoint.
#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub struct OauthConnection {
    pub id: Uuid,
    /// Name the app gave itself when the user connected it.
    pub client_name: String,
    pub created_at: DateTime<Utc>,
    /// When the app last obtained tokens, which it does every few minutes while in use.
    pub last_used_at: DateTime<Utc>,
}

/// List the apps connected to the caller's account, most recently used first by default.
///
/// Fields: `id`, `client_name`, `created_at`, `last_used_at`.
#[utoipa::path(
    get,
    path = "/api/v1/oauth/connections",
    operation_id = "oauth_list_connections",
    tag = "oauth",
    security(("bearer_auth" = [])),
    params(PageParams),
    responses(
        (status = 200, description = "Connected apps of the caller", body = ApiResponse<Page<OauthConnection>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
    )
)]
pub async fn list_connections(
    State(state): State<AppState>,
    auth: AuthUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<OauthConnection>>, ApiError> {
    fetch_page(
        &state.pool,
        raw_query.as_deref(),
        CONNECTION_LIST,
        "-last_used_at",
        "id, client_name, created_at, last_used_at",
        |qb| {
            qb.push(" FROM oauth_connections c WHERE c.user_id = ");
            qb.push_bind(auth.user_id);
            qb.push(" AND ").push(IS_RENEWABLE);
        },
    )
    .await
    .map(ApiOk)
}

/// Disconnect an app from the caller's account; its tokens stop working at once.
#[utoipa::path(
    delete,
    path = "/api/v1/oauth/connections/{id}",
    operation_id = "oauth_delete_connection",
    tag = "oauth",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Connection UUID")
    ),
    responses(
        (status = 204, description = "App disconnected"),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 404, description = "The caller has no such connection", body = ErrorResponse),
    )
)]
pub async fn delete_connection(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let deleted = sqlx::query("DELETE FROM oauth_connections WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(auth.user_id)
        .execute(&state.pool)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_ids_are_plain_https_urls_on_trusted_hosts() {
        let trusted = ["claude.ai".to_string()];
        assert!(parse_client_id("https://claude.ai/oauth/client", &trusted).is_ok());
        for bad in [
            "",
            "claude",
            "http://claude.ai/oauth/client",
            "https://claude.ai",
            "https://claude.ai:8443/oauth/client",
            "https://user@claude.ai/oauth/client",
            "https://claude.ai/oauth/client?next=1",
            "https://claude.ai/oauth/client#x",
            "https://claude.ai.evil.example/oauth/client",
            "https://evil.example/claude.ai",
            "https://169.254.169.254/latest/meta-data",
        ] {
            assert!(parse_client_id(bad, &trusted).is_err(), "{bad}");
        }
    }

    #[test]
    fn redirect_uris_match_exactly_except_for_a_local_port() {
        let registered = [
            "https://claude.ai/api/mcp/auth_callback".to_string(),
            "http://localhost/callback".to_string(),
            "javascript:alert(1)".to_string(),
        ];
        for good in [
            "https://claude.ai/api/mcp/auth_callback",
            "http://localhost/callback",
            "http://localhost:3118/callback",
        ] {
            assert!(match_redirect_uri(&registered, good).is_some(), "{good}");
        }
        for bad in [
            "https://claude.ai/api/mcp/auth_callback/",
            "https://claude.ai:444/api/mcp/auth_callback",
            "https://claude.ai/api/mcp/auth_callback?x=1",
            "http://127.0.0.1:3118/callback",
            "http://localhost:3118/other",
            "http://localhost.evil.example/callback",
            "http://localhost:3118@evil.example/callback",
            "https://localhost:3118/callback",
            "javascript:alert(1)",
        ] {
            assert!(match_redirect_uri(&registered, bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn resource_must_be_the_mcp_endpoint() {
        let ours = |resource| is_our_resource("https://kinet.example.com", resource);
        assert!(ours(None));
        assert!(ours(Some("https://kinet.example.com/mcp")));
        assert!(ours(Some("https://kinet.example.com/mcp/")));
        assert!(!ours(Some("https://kinet.example.com")));
        assert!(!ours(Some("https://kinet.example.com.evil.example/mcp")));
        assert!(!ours(Some("https://kinet.example.com:8443/mcp")));
        assert!(!ours(Some("http://kinet.example.com/mcp")));
        assert!(!ours(Some("https://user@kinet.example.com/mcp")));
        for issuer in ["https://Kinet.Example.com", "https://kinet.example.com:443"] {
            for resource in [
                format!("{issuer}/mcp"),
                "https://kinet.example.com/mcp".to_string(),
            ] {
                assert!(is_our_resource(issuer, Some(&resource)), "{resource}");
            }
        }
    }
}
