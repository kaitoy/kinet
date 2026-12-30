pub mod api_doc;
/// Multi-step approvals of Change Requests and Requests, with policies and status gates.
pub mod approvals;
/// Ticket and comment file attachments backed by S3-compatible object storage.
pub mod attachments;
pub mod auth;
/// Platform-scoped CAPTCHA settings and server-side verification for self-service sign-up.
pub mod captcha;
pub mod config;
/// Pure-Rust AES-256-GCM encryption for stored secrets with key-rotation support.
pub mod crypto;
/// Jev-compatible Decision API client and wire types.
pub mod decision;
pub mod domain;
pub mod error;
/// Admin management of operator user groups used as ticket assignment groups.
pub mod groups;
/// In-app system notifications for ticket assignments and status changes.
pub mod notifications;
pub mod openapi;
pub mod portal;
/// Reusable `a2flow`-style collection query parsing (`limit`, `offset`, `s`, `q`, `field`).
pub mod query;
/// Admin management of custom ticket queues (saved workbench list filters).
pub mod queues;
/// Per-request correlation middleware and `{ meta, data, error }` response envelopes.
pub mod response;
/// Runtime-customizable ticket field and selectable option metadata, validation, and admin routes.
pub mod schema;
/// Self-service sign-up, which creates a tenant and its first admin.
pub mod signup;
pub mod sync;
/// Platform administration of tenants and their impersonation history (super admins only).
pub mod tenants;
pub mod tickets;
/// Admin user account management module.
pub mod users;

use std::sync::Arc;

use axum::extract::State;
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use sqlx::PgPool;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use utoipa::ToSchema;

use crate::attachments::{AttachmentStore, UploadConcurrencyLimiter};
use crate::auth::jwt::JwtService;
use crate::auth::password::PasswordHashLimiter;
use crate::captcha::CaptchaVerifier;
use crate::config::Config;
use crate::crypto::SecretCipher;
use crate::decision::DecisionClient;
use crate::notifications::smtp::EmailSender;
use crate::tickets::suggestions::SuggestionsRateLimiter;
use crate::users::avatar::AvatarUploadLimiter;

/// Liveness and readiness status payload returned by `/healthz` and `/readyz`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HealthStatusResponse {
    pub status: &'static str,
}

/// Shared application state injected into Axum request handlers.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: Arc<Config>,
    pub jwt: Arc<JwtService>,
    /// Optional Jev-compatible Decision API client (`None` when disabled).
    pub decision: Option<Arc<DecisionClient>>,
    /// Per-tenant sliding-window rate limiter for Decision API suggestion requests.
    pub suggestions_rate_limiter: Arc<SuggestionsRateLimiter>,
    /// Optional S3-compatible attachment object store (`None` when attachments are disabled).
    pub storage: Option<Arc<dyn AttachmentStore>>,
    /// Bounded global, per-tenant, per-user, and per-session attachment upload concurrency limiter.
    pub upload_limiter: Arc<UploadConcurrencyLimiter>,
    /// Shared concurrency limiter bounding simultaneous Argon2id hash/verify operations.
    pub password_limiter: Arc<PasswordHashLimiter>,
    /// Concurrency limiter bounding global and per-user custom avatar uploads.
    pub avatar_uploads: Arc<AvatarUploadLimiter>,
    /// AES-256-GCM cipher used to encrypt and decrypt stored secrets such as SMTP credentials.
    pub cipher: Arc<SecretCipher>,
    /// Outbound email transport adapter used by admin test emails and background delivery.
    pub email_sender: Arc<dyn EmailSender>,
    /// Server-side CAPTCHA verification adapter used during self-service sign-up.
    pub captcha_verifier: Arc<dyn CaptchaVerifier>,
}

/// Build the primary HTTP router for the kinet API.
pub fn build_router(state: AppState) -> Router {
    let cors = build_cors_layer(&state.config.cors_allowed_origins);

    let mut router = Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .merge(api_doc::router())
        .merge(approvals::router())
        .merge(attachments::router(
            state.config.attachment_max_bytes,
            state.config.attachment_part_bytes,
        ))
        .merge(auth::routes::router())
        .merge(captcha::router())
        .merge(groups::router())
        .merge(notifications::router())
        .merge(portal::router())
        .merge(queues::router())
        .merge(schema::router())
        .merge(signup::router())
        .merge(sync::router())
        .merge(tenants::router())
        .merge(tickets::router())
        .merge(users::router())
        .with_state(state)
        .layer(axum::middleware::from_fn(
            response::request_context_middleware,
        ))
        .layer(TraceLayer::new_for_http());

    if let Some(cors_layer) = cors {
        router = router.layer(cors_layer);
    }

    router
}

fn build_cors_layer(origins: &[String]) -> Option<CorsLayer> {
    if origins.is_empty() {
        return None;
    }

    let parsed: Vec<HeaderValue> = origins
        .iter()
        .filter_map(|origin| {
            let trimmed = origin.trim();
            if trimmed.is_empty() || trimmed == "*" {
                if trimmed == "*" {
                    tracing::warn!("ignoring wildcard '*' CORS origin with credentials enabled");
                }
                return None;
            }
            match trimmed.parse::<HeaderValue>() {
                Ok(val) => Some(val),
                Err(err) => {
                    tracing::warn!(origin = %origin, error = %err, "ignoring invalid CORS origin");
                    None
                }
            }
        })
        .collect();

    if parsed.is_empty() {
        None
    } else {
        Some(
            CorsLayer::new()
                .allow_origin(parsed)
                .allow_methods([
                    Method::GET,
                    Method::POST,
                    Method::PUT,
                    Method::PATCH,
                    Method::DELETE,
                    Method::OPTIONS,
                ])
                .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE, header::ACCEPT])
                .allow_credentials(true),
        )
    }
}

/// Liveness probe returning `200 OK` when the HTTP server is running.
#[utoipa::path(
    get,
    path = "/healthz",
    operation_id = "healthz",
    tag = "health",
    responses(
        (status = 200, description = "Service is alive", body = HealthStatusResponse),
    )
)]
pub async fn healthz() -> impl IntoResponse {
    (StatusCode::OK, Json(HealthStatusResponse { status: "ok" }))
}

/// Readiness probe verifying database connectivity.
#[utoipa::path(
    get,
    path = "/readyz",
    operation_id = "readyz",
    tag = "health",
    responses(
        (status = 200, description = "Service and database are ready", body = HealthStatusResponse),
        (status = 503, description = "Database connectivity check failed", body = HealthStatusResponse),
    )
)]
pub async fn readyz(State(state): State<AppState>) -> impl IntoResponse {
    match sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(&state.pool)
        .await
    {
        Ok(_) => (
            StatusCode::OK,
            Json(HealthStatusResponse { status: "ready" }),
        )
            .into_response(),
        Err(err) => {
            tracing::warn!(error = ?err, "readiness check failed");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(HealthStatusResponse {
                    status: "unavailable",
                }),
            )
                .into_response()
        }
    }
}
