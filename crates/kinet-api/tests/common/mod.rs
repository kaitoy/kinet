#![allow(dead_code)]

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use axum::Router;
use http_body_util::BodyExt;
use kinet_api::auth::password::hash_password;
use kinet_api::auth::{Role, DEFAULT_TENANT_ID};
use kinet_api::captcha::{CaptchaVerifier, CaptchaVerifyError, ResolvedCaptchaConfig};
use kinet_api::config::Config;
use kinet_api::crypto::SecretCipher;
use kinet_api::decision::DecisionClient;
use kinet_api::error::ApiError;
use kinet_api::notifications::smtp::{
    BoxFuture, EmailSendError, EmailSender, EmailSession, OutboundEmailMessage, ResolvedSmtpConfig,
};
use kinet_api::oauth::ClientMetadataFetcher;
use kinet_api::{build_router, AppState};
use object_store::{chunked::ChunkedStore, memory::InMemory, ObjectStoreExt};
use reqwest::Url;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

/// Turn on outgoing email, with a relay that needs no password.
pub async fn enable_smtp(pool: &PgPool) {
    sqlx::query(
        "UPDATE smtp_settings
         SET enabled = TRUE,
             host = 'smtp.example.com',
             port = 587,
             security = 'starttls',
             from_email = 'noreply@kinet.example.com',
             from_name = 'kinet'
         WHERE id = $1",
    )
    .bind(kinet_api::notifications::smtp::SMTP_SETTINGS_SINGLETON_ID)
    .execute(pool)
    .await
    .expect("enable smtp settings");
}

/// Recorded outbound email captured by [`MockEmailSender`].
#[derive(Debug, Clone)]
pub struct SentEmailRecord {
    pub config: ResolvedSmtpConfig,
    pub message: OutboundEmailMessage,
}

/// Deterministic test double implementing [`EmailSender`] without touching the network.
#[derive(Default)]
pub struct MockEmailSender {
    sent: Arc<Mutex<Vec<SentEmailRecord>>>,
    open_session_errors: Arc<Mutex<VecDeque<EmailSendError>>>,
    send_errors: Arc<Mutex<VecDeque<EmailSendError>>>,
    open_session_calls: Arc<AtomicUsize>,
}

impl MockEmailSender {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sent_messages(&self) -> Vec<SentEmailRecord> {
        self.sent.lock().expect("mock sent lock").clone()
    }

    pub fn open_session_calls(&self) -> usize {
        self.open_session_calls.load(Ordering::SeqCst)
    }

    pub fn enqueue_open_session_error(&self, err: EmailSendError) {
        self.open_session_errors
            .lock()
            .expect("mock open_session_errors lock")
            .push_back(err);
    }

    pub fn enqueue_send_error(&self, err: EmailSendError) {
        self.send_errors
            .lock()
            .expect("mock send_errors lock")
            .push_back(err);
    }

    pub fn clear(&self) {
        self.sent.lock().expect("mock sent lock").clear();
        self.open_session_errors
            .lock()
            .expect("mock open_session_errors lock")
            .clear();
        self.send_errors
            .lock()
            .expect("mock send_errors lock")
            .clear();
        self.open_session_calls.store(0, Ordering::SeqCst);
    }
}

struct MockEmailSession {
    config: ResolvedSmtpConfig,
    sent: Arc<Mutex<Vec<SentEmailRecord>>>,
    send_errors: Arc<Mutex<VecDeque<EmailSendError>>>,
}

impl EmailSession for MockEmailSession {
    fn send<'a>(
        &'a self,
        message: &'a OutboundEmailMessage,
    ) -> BoxFuture<'a, Result<(), EmailSendError>> {
        Box::pin(async move {
            let next_err = self
                .send_errors
                .lock()
                .expect("mock send_errors lock")
                .pop_front();
            if let Some(err) = next_err {
                return Err(err);
            }
            self.sent
                .lock()
                .expect("mock sent lock")
                .push(SentEmailRecord {
                    config: self.config.clone(),
                    message: message.clone(),
                });
            Ok(())
        })
    }
}

impl EmailSender for MockEmailSender {
    fn open_session<'a>(
        &'a self,
        config: &'a ResolvedSmtpConfig,
    ) -> BoxFuture<'a, Result<Box<dyn EmailSession>, EmailSendError>> {
        Box::pin(async move {
            self.open_session_calls.fetch_add(1, Ordering::SeqCst);
            let next_err = self
                .open_session_errors
                .lock()
                .expect("mock open_session_errors lock")
                .pop_front();
            if let Some(err) = next_err {
                return Err(err);
            }
            let session: Box<dyn EmailSession> = Box::new(MockEmailSession {
                config: config.clone(),
                sent: Arc::clone(&self.sent),
                send_errors: Arc::clone(&self.send_errors),
            });
            Ok(session)
        })
    }

    fn send_one<'a>(
        &'a self,
        config: &'a ResolvedSmtpConfig,
        message: &'a OutboundEmailMessage,
    ) -> BoxFuture<'a, Result<(), EmailSendError>> {
        Box::pin(async move {
            let session = self.open_session(config).await?;
            session.send(message).await
        })
    }
}

/// Recorded CAPTCHA verification call captured by [`MockCaptchaVerifier`].
#[derive(Debug, Clone)]
pub struct CaptchaVerifyCall {
    pub config: ResolvedCaptchaConfig,
    pub token: String,
    pub client_ip: Option<String>,
}

/// Deterministic test double implementing [`CaptchaVerifier`] without touching the network.
#[derive(Default)]
pub struct MockCaptchaVerifier {
    calls: Arc<Mutex<Vec<CaptchaVerifyCall>>>,
    responses: Arc<Mutex<VecDeque<Result<(), CaptchaVerifyError>>>>,
}

impl MockCaptchaVerifier {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn calls(&self) -> Vec<CaptchaVerifyCall> {
        self.calls.lock().expect("mock captcha calls lock").clone()
    }

    pub fn enqueue(&self, result: Result<(), CaptchaVerifyError>) {
        self.responses
            .lock()
            .expect("mock captcha responses lock")
            .push_back(result);
    }
}

impl CaptchaVerifier for MockCaptchaVerifier {
    fn verify<'a>(
        &'a self,
        config: &'a ResolvedCaptchaConfig,
        token: &'a str,
        client_ip: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), CaptchaVerifyError>> {
        Box::pin(async move {
            self.calls
                .lock()
                .expect("mock captcha calls lock")
                .push(CaptchaVerifyCall {
                    config: config.clone(),
                    token: token.to_string(),
                    client_ip: client_ip.map(str::to_string),
                });
            self.responses
                .lock()
                .expect("mock captcha responses lock")
                .pop_front()
                .unwrap_or(Ok(()))
        })
    }
}

/// Client metadata documents served by [`StaticClientMetadata`]: the real ones of Claude and Claude
/// Code, reduced to the members that matter.
pub const CLAUDE_CLIENT_ID: &str = "https://claude.ai/oauth/mcp-oauth-client-metadata";
pub const CLAUDE_CODE_CLIENT_ID: &str = "https://claude.ai/oauth/claude-code-client-metadata";

/// Test double implementing [`ClientMetadataFetcher`] without touching the network.
pub struct StaticClientMetadata;

impl ClientMetadataFetcher for StaticClientMetadata {
    fn fetch<'a>(&'a self, url: &'a Url) -> BoxFuture<'a, Result<Vec<u8>, ApiError>> {
        let document = match url.as_str() {
            CLAUDE_CLIENT_ID => json!({
                "client_id": CLAUDE_CLIENT_ID,
                "client_name": "Claude",
                "redirect_uris": ["https://claude.ai/api/mcp/auth_callback"],
            }),
            CLAUDE_CODE_CLIENT_ID => json!({
                "client_id": CLAUDE_CODE_CLIENT_ID,
                "client_name": "Claude Code",
                "redirect_uris": ["http://localhost/callback", "http://127.0.0.1/callback"],
            }),
            // A document that claims to be another client.
            _ => json!({
                "client_id": CLAUDE_CLIENT_ID,
                "client_name": "Impostor",
                "redirect_uris": ["https://claude.ai/api/mcp/auth_callback"],
            }),
        };
        Box::pin(async move { Ok(document.to_string().into_bytes()) })
    }
}

pub fn test_app(pool: PgPool) -> (Router, AppState) {
    let config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    test_app_with_config(pool, config)
}

pub fn test_app_with_config(pool: PgPool, config: Config) -> (Router, AppState) {
    test_app_with_email_sender(pool, config, Arc::new(MockEmailSender::new()))
}

/// Configuration of an app at the public URL `https://kinet.example.com`, which MCP and links in
/// emails need.
pub fn config_with_public_url() -> Config {
    let mut config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
    config.app_base_url = Some("https://kinet.example.com".to_string());
    config
}

/// Like [`test_app`], with [`config_with_public_url`].
pub fn test_app_with_public_url(pool: PgPool) -> (Router, AppState) {
    test_app_with_config(pool, config_with_public_url())
}

pub fn test_app_with_email_sender(
    pool: PgPool,
    config: Config,
    email_sender: Arc<dyn EmailSender>,
) -> (Router, AppState) {
    test_app_with_services(
        pool,
        config,
        email_sender,
        Arc::new(MockCaptchaVerifier::new()),
        Arc::new(SecretCipher::for_test_ephemeral()),
    )
}

pub fn test_app_with_services(
    pool: PgPool,
    config: Config,
    email_sender: Arc<dyn EmailSender>,
    captcha_verifier: Arc<dyn CaptchaVerifier>,
    cipher: Arc<SecretCipher>,
) -> (Router, AppState) {
    let decision = config.decision_api.clone().map(|cfg| {
        Arc::new(DecisionClient::new(cfg).expect("valid test DecisionApiConfig should build"))
    });
    let state = AppState {
        decision,
        storage: Some(Arc::new(InMemory::new())),
        cipher,
        email_sender,
        captcha_verifier,
        oauth_clients: Arc::new(StaticClientMetadata),
        ..AppState::for_test(pool, config)
    };
    let app = build_router(state.clone());
    (app, state)
}

pub async fn create_local_user(
    pool: &PgPool,
    email: &str,
    display_name: &str,
    password: &str,
    role: Role,
    is_active: bool,
) -> Uuid {
    create_tenant_user(
        pool,
        DEFAULT_TENANT_ID,
        email,
        display_name,
        password,
        role,
        is_active,
    )
    .await
}

/// Like [`create_local_user`], but in the given tenant instead of the default one.
/// Super admins belong to no tenant, so `tenant_id` is ignored for them.
/// Marks the user's email address as verified so existing email notification tests work out of the box.
pub async fn create_tenant_user(
    pool: &PgPool,
    tenant_id: Uuid,
    email: &str,
    display_name: &str,
    password: &str,
    role: Role,
    is_active: bool,
) -> Uuid {
    create_tenant_user_with_verification(
        pool,
        tenant_id,
        email,
        display_name,
        password,
        role,
        is_active,
        true,
    )
    .await
}

/// Like [`create_tenant_user`], but allows creating an unverified user (`email_verified_at = NULL`).
#[allow(clippy::too_many_arguments)]
pub async fn create_tenant_user_with_verification(
    pool: &PgPool,
    tenant_id: Uuid,
    email: &str,
    display_name: &str,
    password: &str,
    role: Role,
    is_active: bool,
    email_verified: bool,
) -> Uuid {
    let user_id = Uuid::now_v7();
    let normalized_email = email.trim().to_lowercase();
    let password_hash = hash_password(password).expect("password hash should succeed");

    sqlx::query(
        "INSERT INTO users (id, display_name, email, role, is_active, tenant_id, email_verified_at)
         VALUES ($1, $2, $3, $4, $5, $6, CASE WHEN $7 THEN NOW() ELSE NULL END)",
    )
    .bind(user_id)
    .bind(display_name)
    .bind(normalized_email)
    .bind(role.as_str())
    .bind(is_active)
    .bind((role != Role::SuperAdmin).then_some(tenant_id))
    .bind(email_verified)
    .execute(pool)
    .await
    .expect("insert test user");

    sqlx::query(
        "INSERT INTO user_credentials (user_id, password_hash)
         VALUES ($1, $2)",
    )
    .bind(user_id)
    .bind(password_hash)
    .execute(pool)
    .await
    .expect("insert test credentials");

    user_id
}

pub fn bearer_for(state: &AppState, user_id: Uuid, role: Role) -> String {
    let token = state
        .jwt
        .issue_access_token(
            user_id,
            role,
            (role != Role::SuperAdmin).then_some(DEFAULT_TENANT_ID),
        )
        .expect("token issuance should succeed");
    format!("Bearer {token}")
}

pub async fn send_request(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
    auth_header: Option<&str>,
    cookie_header: Option<&str>,
) -> Response {
    let headers = [
        (header::AUTHORIZATION, auth_header),
        (header::COOKIE, cookie_header),
    ];
    let headers = headers.into_iter().filter_map(|(k, v)| Some((k, v?)));
    send_request_with_headers(app, method, uri, body, headers).await
}

/// A streamed request body that arrives in chunks of `chunk_size` bytes.
pub async fn chunked_body(data: &[u8], chunk_size: usize) -> Body {
    let store = ChunkedStore::new(Arc::new(InMemory::new()), chunk_size);
    let key = object_store::path::Path::from("body");
    let bytes = bytes::Bytes::copy_from_slice(data);
    store.put(&key, bytes.into()).await.unwrap();
    let body = Body::from_stream(store.get(&key).await.unwrap().into_stream());
    // Like the body of a real connection, it may be polled again after its end.
    Body::new(body.fuse())
}

/// Sends a request with arbitrary extra headers.
pub async fn send_request_with_headers<'a>(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
    headers: impl IntoIterator<Item = (header::HeaderName, &'a str)>,
) -> Response {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(name, value);
    }

    let req = match body {
        Some(val) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(val.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };

    app.clone().oneshot(req).await.unwrap()
}

/// Sends a JSON request with arbitrary extra headers and an injected peer [`ConnectInfo`].
pub async fn send_request_with_connect_info<'a>(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
    headers: impl IntoIterator<Item = (header::HeaderName, &'a str)>,
    peer_addr: SocketAddr,
) -> Response {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(name, value);
    }

    let mut req = match body {
        Some(val) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(val.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    req.extensions_mut().insert(ConnectInfo(peer_addr));

    app.clone().oneshot(req).await.unwrap()
}

/// Sends an authenticated request and returns its status and unwrapped envelope payload.
pub async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
    auth: &str,
) -> (StatusCode, Value) {
    let resp = send_request(app, method, uri, body, Some(auth), None).await;
    let (status, _, body) = read_response_json(resp).await;
    (status, body)
}

/// A signed-in browser: its refresh cookie, current access token, and last session response.
pub struct Session {
    pub cookie: String,
    pub bearer: String,
    pub body: Value,
}

impl Session {
    /// Signs in, or returns the status of the rejection.
    pub async fn login(
        app: &Router,
        tenant: &str,
        email: &str,
        password: &str,
    ) -> Result<Session, StatusCode> {
        let body = json!({ "tenant": tenant, "email": email, "password": password });
        let uri = "/api/v1/auth/login";
        Self::read(send_request(app, Method::POST, uri, Some(body), None, None).await).await
    }

    /// Reads the response of an endpoint that starts a session.
    pub async fn read(resp: Response) -> Result<Session, StatusCode> {
        let (status, headers, body) = read_response_json(resp).await;
        if status != StatusCode::OK {
            return Err(status);
        }
        Ok(Session {
            cookie: extract_cookie_value(&headers, "kinet_refresh").unwrap(),
            bearer: format!("Bearer {}", body["access_token"].as_str().unwrap()),
            body,
        })
    }

    /// Posts to a session endpoint with the cookie, moving to the rotated session on success.
    pub async fn change(&mut self, app: &Router, path: &str, body: Option<Value>) -> StatusCode {
        let cookie = format!("kinet_refresh={}", self.cookie);
        let uri = format!("/api/v1/auth/{path}");
        let resp = send_request(app, Method::POST, &uri, body, None, Some(&cookie)).await;
        match Self::read(resp).await {
            Ok(next) => {
                *self = next;
                StatusCode::OK
            }
            Err(status) => status,
        }
    }

    /// Sends a request authenticated by the access token.
    pub async fn call(
        &self,
        app: &Router,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        call(app, method, uri, body, &self.bearer).await
    }
}

/// Uploads a single sync operation.
pub async fn upload(app: &Router, auth: &str, op: Value) -> (StatusCode, Value) {
    let body = json!({ "ops": [op] });
    call(app, Method::POST, "/api/v1/sync/upload", Some(body), auth).await
}

/// Reads a `{ meta, data, error }` envelope, asserting its invariants, and returns `data` on
/// 2xx or the `error` object (`{ code, message, details? }`) otherwise.
///
/// Empty bodies (e.g. `204 No Content`) yield `Value::Null`.
pub async fn read_response_json(resp: Response) -> (StatusCode, HeaderMap, Value) {
    let (status, headers, mut body) = read_raw_json(resp).await;
    if body.is_null() {
        return (status, headers, body);
    }
    assert!(
        body["meta"]["request_id"].is_string()
            && body["meta"]["received_at"].is_string()
            && body["meta"]["responded_at"].is_string(),
        "expected {{ meta, data, error }} envelope, got {status}: {body}"
    );
    let payload = if status.is_success() {
        assert!(body["error"].is_null(), "success with error: {body}");
        body["data"].take()
    } else {
        assert!(body["data"].is_null(), "error with data: {body}");
        assert!(
            body["error"]["code"].is_string(),
            "missing error.code: {body}"
        );
        body["error"].take()
    };
    (status, headers, payload)
}

/// Reads the raw JSON body without unwrapping the envelope (falls back to a JSON string for
/// non-JSON bodies, and `Value::Null` for empty ones).
pub async fn read_raw_json(resp: Response) -> (StatusCode, HeaderMap, Value) {
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or(Value::String(String::from_utf8_lossy(&bytes).to_string()))
    };
    (status, headers, json)
}

/// Sends one JSON-RPC message to the MCP endpoint.
pub async fn mcp_rpc(
    app: &Router,
    token: Option<&str>,
    method: &str,
    params: Value,
) -> (StatusCode, HeaderMap, Value) {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let auth = token.map(|token| format!("Bearer {token}"));
    let headers = [
        (header::HOST, "kinet.example.com"),
        (header::ACCEPT, "application/json, text/event-stream"),
        (
            header::HeaderName::from_static("mcp-protocol-version"),
            "2025-11-25",
        ),
    ];
    let headers = headers
        .into_iter()
        .chain(auth.as_deref().map(|auth| (header::AUTHORIZATION, auth)));
    read_raw_json(send_request_with_headers(app, Method::POST, "/mcp", Some(body), headers).await)
        .await
}

/// Calls an MCP tool: `Ok` with its JSON, or `Err` with the error the agent sees.
pub async fn mcp_tool(
    app: &Router,
    token: &str,
    name: &str,
    arguments: Value,
) -> Result<Value, Value> {
    let params = json!({ "name": name, "arguments": arguments });
    let (status, _, body) = mcp_rpc(app, Some(token), "tools/call", params).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    if body["error"].is_object() {
        return Err(body["error"].clone());
    }
    let text = body["result"]["content"][0]["text"].as_str().expect("text");
    let value = serde_json::from_str(text).unwrap();
    if body["result"]["isError"] == json!(true) {
        Err(value)
    } else {
        Ok(value)
    }
}

pub fn extract_set_cookies(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok().map(ToString::to_string))
        .collect()
}

pub fn extract_cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    extract_set_cookies(headers).into_iter().find_map(|cookie| {
        let first_pair = cookie.split(';').next()?.trim();
        first_pair.strip_prefix(&prefix).map(ToString::to_string)
    })
}

/// Connects an app to the user's account, without the browser part, with `token` as access token.
/// Returns the ID of the connection.
pub async fn connect_mcp_app(pool: &PgPool, user_id: Uuid, token: &str) -> Uuid {
    let connection = Uuid::now_v7();
    sqlx::query(
        "WITH connection AS (
             INSERT INTO oauth_connections
                 (id, tenant_id, user_id, client_id, client_name, code_hash, redirect_uri,
                  code_challenge, last_used_at)
             SELECT $1, tenant_id, id, 'https://claude.ai/x', 'Claude', $2, 'x', 'x', NOW()
             FROM users WHERE id = $3
         )
         INSERT INTO oauth_tokens (token_hash, connection_id, kind, expires_at)
         SELECT encode(sha256(convert_to(prefix || $2, 'UTF8')), 'hex'), $1, kind,
                NOW() + INTERVAL '1 hour'
         FROM (VALUES ('access', ''), ('refresh', 'refresh-')) AS token (kind, prefix)",
    )
    .bind(connection)
    .bind(token)
    .bind(user_id)
    .execute(pool)
    .await
    .expect("connect app");
    connection
}

/// Sends an `events/*` request the way clients of the 2026-07-28 protocol do.
pub async fn mcp_event_request(app: &Router, token: &str, method: &str, params: Value) -> Response {
    let name = params["name"].as_str().unwrap_or_default().to_string();
    mcp_event_request_named(app, token, method, &name, params).await
}

/// Like [`mcp_event_request`], with `name` in the `Mcp-Name` header whatever `params` say.
pub async fn mcp_event_request_named(
    app: &Router,
    token: &str,
    method: &str,
    name: &str,
    mut params: Value,
) -> Response {
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1" },
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    let body = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params });
    let auth = format!("Bearer {token}");
    let header = header::HeaderName::from_static;
    let headers = [
        (header::ACCEPT, "application/json, text/event-stream"),
        (header("mcp-protocol-version"), "2026-07-28"),
        (header::HOST, "kinet.example.com"),
        (header("mcp-method"), method),
        (header("mcp-name"), name),
        (header::AUTHORIZATION, auth.as_str()),
    ];
    let headers = headers.into_iter().filter(|(_, value)| !value.is_empty());
    send_request_with_headers(app, Method::POST, "/mcp", Some(body), headers).await
}

/// Like [`mcp_event_request`], for requests with a single answer: `Ok` with the result, or `Err`
/// with the JSON-RPC error.
pub async fn mcp_event_rpc(
    app: &Router,
    token: &str,
    method: &str,
    params: Value,
) -> Result<Value, Value> {
    let response = mcp_event_request(app, token, method, params).await;
    let (_, _, mut body) = read_raw_json(response).await;
    if body["error"].is_object() {
        Err(body["error"].take())
    } else {
        assert!(body["result"].is_object(), "{body}");
        Ok(body["result"].take())
    }
}

/// Polls for `notification.created` events.
pub async fn mcp_poll(app: &Router, token: &str, mut params: Value) -> Result<Value, Value> {
    params["name"] = json!("notification.created");
    mcp_event_rpc(app, token, "events/poll", params).await
}

/// Polls until `count` events followed `cursor`: transactions of tests that run at the same time
/// may delay them for a moment.
pub async fn mcp_events(
    app: &Router,
    token: &str,
    cursor: &Value,
    arguments: Value,
    count: usize,
) -> Value {
    let params = json!({ "cursor": cursor, "arguments": arguments });
    let mut page = Value::Null;
    for _ in 0..100 {
        page = mcp_poll(app, token, params.clone()).await.unwrap();
        if page["events"].as_array().unwrap().len() >= count {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(page["events"].as_array().unwrap().len(), count, "{page}");
    page
}

/// An open `events/stream` of an agent.
pub struct McpEventStream {
    body: Body,
    buffer: String,
}

impl McpEventStream {
    /// Opens a stream of `notification.created` and returns it with its confirmation.
    pub async fn open(app: &Router, token: &str, mut params: Value) -> (Self, Value) {
        params["name"] = json!("notification.created");
        let response = mcp_event_request(app, token, "events/stream", params).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/event-stream"
        );
        let mut stream = Self {
            body: response.into_body(),
            buffer: String::new(),
        };
        let active = stream.next().await;
        assert_eq!(active["method"], "notifications/events/active", "{active}");
        (stream, active["params"].clone())
    }

    /// The next message, which has to arrive within ten seconds.
    pub async fn next(&mut self) -> Value {
        self.next_within(10_000)
            .await
            .expect("a message in the stream")
    }

    /// The next message, or `None` if there is none within `millis`.
    pub async fn next_within(&mut self, millis: u64) -> Option<Value> {
        let read = async {
            loop {
                while let Some((line, rest)) = self.buffer.split_once('\n') {
                    let data = line
                        .strip_prefix("data:")
                        .map(|data| data.trim().to_owned());
                    self.buffer = rest.to_owned();
                    if let Some(data) = data.filter(|data| !data.is_empty()) {
                        return serde_json::from_str(&data).expect("JSON message");
                    }
                }
                let frame = self.body.frame().await.expect("open stream").unwrap();
                let bytes = frame.into_data().expect("data frame");
                self.buffer.push_str(std::str::from_utf8(&bytes).unwrap());
            }
        };
        let limit = std::time::Duration::from_millis(millis);
        tokio::time::timeout(limit, read).await.ok()
    }

    /// The next message, which has to be an event.
    pub async fn event(&mut self) -> Value {
        let mut message = self.next().await;
        let method = &message["method"];
        assert_eq!(method, "notifications/events/event", "{message}");
        message["params"].take()
    }
}
