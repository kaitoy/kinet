use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use crate::response::{current_meta, ApiEnvelopeError, ApiMeta};

/// Field-level optimistic locking collision reported on HTTP 409 responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FieldConflict {
    pub field: String,
    pub server_value: serde_json::Value,
    pub client_value: serde_json::Value,
}

/// `{ meta, data: null, error }` envelope body returned by every [`ApiError`] response.
///
/// Field-level optimistic locking collisions (HTTP 409) are reported as
/// `error.details.conflicts: FieldConflict[]`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ErrorResponse {
    /// Per-request timing and correlation metadata.
    pub meta: ApiMeta,
    /// Always `null` on error responses.
    #[schema(value_type = Option<Object>)]
    pub data: Option<serde_json::Value>,
    /// Structured error code, message, and optional details.
    pub error: ApiEnvelopeError,
}

/// Unified HTTP API error type converted into JSON error envelopes.
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("unauthorized")]
    Unauthorized,
    #[error("forbidden")]
    Forbidden,
    #[error("not found")]
    NotFound,
    #[error("validation error: {0}")]
    Validation(String),
    #[error("method not allowed: {0}")]
    MethodNotAllowed(String),
    #[error("conflict")]
    Conflict { fields: Vec<FieldConflict> },
    /// Conflict arising from a domain or business-rule invariant violation.
    #[error("conflict: {0}")]
    BusinessConflict(String),
    /// The caller must wait before repeating the request.
    #[error("too many requests: {0}")]
    TooManyRequests(String),
    /// Upstream dependency returned an invalid or failed HTTP response.
    #[error("bad gateway: {0}")]
    BadGateway(String),
    /// Upstream dependency timed out before completing the request.
    #[error("gateway timeout: {0}")]
    GatewayTimeout(String),
    /// Uploaded payload exceeds the configured size limit.
    #[error("payload too large: {0}")]
    PayloadTooLarge(String),
    /// Client did not finish sending the request body within the allowed time window.
    #[error("request timeout: {0}")]
    RequestTimeout(String),
    /// Optional backing service (e.g. attachment storage) is not configured.
    #[error("service unavailable: {0}")]
    ServiceUnavailable(String),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<sqlx::Error> for ApiError {
    fn from(err: sqlx::Error) -> Self {
        Self::Internal(anyhow::Error::new(err))
    }
}

impl ApiError {
    /// Split the error into `(status, code, message, details)`, logging `Internal` causes.
    fn into_parts(self) -> (StatusCode, &'static str, String, Option<serde_json::Value>) {
        match self {
            Self::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Unauthorized".into(),
                None,
            ),
            Self::Forbidden => (StatusCode::FORBIDDEN, "forbidden", "Forbidden".into(), None),
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found", "Not found".into(), None),
            Self::Validation(msg) => (StatusCode::BAD_REQUEST, "validation_error", msg, None),
            Self::MethodNotAllowed(msg) => (
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                msg,
                None,
            ),
            Self::Conflict { fields } => (
                StatusCode::CONFLICT,
                "conflict",
                "Conflict".into(),
                Some(json!({ "conflicts": fields })),
            ),
            Self::BusinessConflict(msg) => (StatusCode::CONFLICT, "conflict", msg, None),
            Self::TooManyRequests(msg) => (
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_requests",
                msg,
                None,
            ),
            Self::BadGateway(msg) => (StatusCode::BAD_GATEWAY, "bad_gateway", msg, None),
            Self::GatewayTimeout(msg) => {
                (StatusCode::GATEWAY_TIMEOUT, "gateway_timeout", msg, None)
            }
            Self::PayloadTooLarge(msg) => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                msg,
                None,
            ),
            Self::RequestTimeout(msg) => {
                (StatusCode::REQUEST_TIMEOUT, "request_timeout", msg, None)
            }
            Self::ServiceUnavailable(msg) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "service_unavailable",
                msg,
                None,
            ),
            Self::Internal(err) => {
                tracing::error!(error = ?err, "internal server error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "Internal server error".into(),
                    None,
                )
            }
        }
    }
}

impl ApiError {
    /// Convert this error into a standard JSON envelope response with a `Retry-After` header.
    pub fn into_response_with_retry_after(self, retry_after_secs: u64) -> Response {
        let mut resp = self.into_response();
        if let Ok(value) = HeaderValue::from_str(&retry_after_secs.to_string()) {
            resp.headers_mut().insert(header::RETRY_AFTER, value);
        }
        resp
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message, details) = self.into_parts();
        let body = ErrorResponse {
            meta: current_meta(),
            data: None,
            error: ApiEnvelopeError {
                code: code.to_string(),
                message,
                details,
            },
        };
        (status, Json(body)).into_response()
    }
}
