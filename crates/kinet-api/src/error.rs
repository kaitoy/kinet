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
    /// HTTP 401 unauthorized response carrying a specific machine-readable error code.
    #[error("unauthorized ({code}): {message}")]
    UnauthorizedCode { code: &'static str, message: String },
    #[error("forbidden")]
    Forbidden,
    #[error("not found")]
    NotFound,
    #[error("validation error: {0}")]
    Validation(String),
    /// The request was well-formed but could not be processed (e.g., failed CAPTCHA verification).
    #[error("unprocessable entity: {0}")]
    UnprocessableEntity(String),
    #[error("method not allowed: {0}")]
    MethodNotAllowed(String),
    #[error("conflict")]
    Conflict { fields: Vec<FieldConflict> },
    /// Conflict arising from a domain or business-rule invariant violation.
    #[error("conflict: {0}")]
    BusinessConflict(String),
    /// The client took too long to transmit the request body.
    #[error("request timeout: {0}")]
    RequestTimeout(String),
    /// The caller must wait before repeating the request.
    #[error("too many requests: {0}")]
    TooManyRequests(String),
    /// Rate limit exceeded; the response includes a `Retry-After` header in seconds.
    #[error("too many requests: {message}")]
    TooManyRequestsWithRetry {
        message: String,
        retry_after_secs: u64,
    },
    /// Upstream dependency returned an invalid or failed HTTP response.
    #[error("bad gateway: {0}")]
    BadGateway(String),
    /// Upstream dependency timed out before completing the request.
    #[error("gateway timeout: {0}")]
    GatewayTimeout(String),
    /// Uploaded payload exceeds the configured size limit.
    #[error("payload too large: {0}")]
    PayloadTooLarge(String),
    /// Optional backing service (e.g. attachment storage) is not configured.
    #[error("service unavailable: {0}")]
    ServiceUnavailable(String),
    /// Capacity temporarily exhausted; the response includes a `Retry-After` header in seconds.
    #[error("service unavailable: {message}")]
    ServiceUnavailableWithRetry {
        message: String,
        retry_after_secs: u64,
    },
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

/// Return `true` when `err` is PostgreSQL's `55P03` (`lock_not_available`), raised when
/// a transaction's `lock_timeout` expires or a `NOWAIT` lock cannot be acquired.
pub(crate) fn is_lock_not_available(err: &sqlx::Error) -> bool {
    matches!(
        err,
        sqlx::Error::Database(db_err) if db_err.code().as_deref() == Some("55P03")
    )
}

impl From<sqlx::Error> for ApiError {
    fn from(err: sqlx::Error) -> Self {
        if is_lock_not_available(&err) {
            return Self::ServiceUnavailable(
                "resource is temporarily locked by another operation; please retry".to_string(),
            );
        }
        if let sqlx::Error::Database(db_err) = &err {
            if db_err.code().as_deref() == Some("57014") {
                tracing::warn!(error = ?err, "database query canceled by statement_timeout");
                return Self::GatewayTimeout("database query timed out".to_string());
            }
            // Text is always valid UTF-8 here, so NUL is all that PostgreSQL can refuse: in text
            // (`22021`) or in JSON (`22P05`).
            if matches!(db_err.code().as_deref(), Some("22021" | "22P05")) {
                return Self::Validation("text must not contain NUL characters".to_string());
            }
        }
        Self::Internal(anyhow::Error::new(err))
    }
}

impl ApiError {
    /// Split the error into `(status, code, message, details, retry_after_secs)`, logging `Internal` causes.
    fn into_parts(
        self,
    ) -> (
        StatusCode,
        &'static str,
        String,
        Option<serde_json::Value>,
        Option<u64>,
    ) {
        match self {
            Self::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Unauthorized".into(),
                None,
                None,
            ),
            Self::UnauthorizedCode { code, message } => {
                (StatusCode::UNAUTHORIZED, code, message, None, None)
            }
            Self::Forbidden => (
                StatusCode::FORBIDDEN,
                "forbidden",
                "Forbidden".into(),
                None,
                None,
            ),
            Self::NotFound => (
                StatusCode::NOT_FOUND,
                "not_found",
                "Not found".into(),
                None,
                None,
            ),
            Self::Validation(msg) => (StatusCode::BAD_REQUEST, "validation_error", msg, None, None),
            Self::UnprocessableEntity(msg) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "unprocessable_entity",
                msg,
                None,
                None,
            ),
            Self::MethodNotAllowed(msg) => (
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                msg,
                None,
                None,
            ),
            Self::Conflict { fields } => (
                StatusCode::CONFLICT,
                "conflict",
                "Conflict".into(),
                Some(json!({ "conflicts": fields })),
                None,
            ),
            Self::BusinessConflict(msg) => (StatusCode::CONFLICT, "conflict", msg, None, None),
            Self::RequestTimeout(msg) => (
                StatusCode::REQUEST_TIMEOUT,
                "request_timeout",
                msg,
                None,
                None,
            ),
            Self::TooManyRequests(msg) => (
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_requests",
                msg,
                None,
                None,
            ),
            Self::TooManyRequestsWithRetry {
                message,
                retry_after_secs,
            } => (
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_requests",
                message,
                None,
                Some(retry_after_secs.max(1)),
            ),
            Self::BadGateway(msg) => (StatusCode::BAD_GATEWAY, "bad_gateway", msg, None, None),
            Self::GatewayTimeout(msg) => (
                StatusCode::GATEWAY_TIMEOUT,
                "gateway_timeout",
                msg,
                None,
                None,
            ),
            Self::PayloadTooLarge(msg) => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                msg,
                None,
                None,
            ),
            Self::ServiceUnavailable(msg) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "service_unavailable",
                msg,
                None,
                None,
            ),
            Self::ServiceUnavailableWithRetry {
                message,
                retry_after_secs,
            } => (
                StatusCode::SERVICE_UNAVAILABLE,
                "service_unavailable",
                message,
                None,
                Some(retry_after_secs.max(1)),
            ),
            Self::Internal(err) => {
                tracing::error!(error = ?err, "internal server error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "Internal server error".into(),
                    None,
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
        let (status, code, message, details, retry_after_secs) = self.into_parts();
        let body = ErrorResponse {
            meta: current_meta(),
            data: None,
            error: ApiEnvelopeError {
                code: code.to_string(),
                message,
                details,
            },
        };
        let mut response = (status, Json(body)).into_response();
        if let Some(secs) = retry_after_secs {
            if let Ok(value) = HeaderValue::from_str(&secs.to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
        }
        response
    }
}
