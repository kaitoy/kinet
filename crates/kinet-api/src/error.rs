use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

/// Field-level optimistic locking collision reported on HTTP 409 responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FieldConflict {
    pub field: String,
    pub server_value: serde_json::Value,
    pub client_value: serde_json::Value,
}

/// Standard JSON error envelope returned by `kinet-api`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ErrorResponse {
    pub error: String,
    pub message: String,
}

/// JSON error envelope returned on HTTP 409 conflict responses with field-level collision details.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ConflictErrorResponse {
    pub error: String,
    pub message: String,
    pub conflicts: Vec<FieldConflict>,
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
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<sqlx::Error> for ApiError {
    fn from(err: sqlx::Error) -> Self {
        Self::Internal(anyhow::Error::new(err))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            Self::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "error": "unauthorized",
                    "message": "Unauthorized"
                })),
            )
                .into_response(),
            Self::Forbidden => (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": "forbidden",
                    "message": "Forbidden"
                })),
            )
                .into_response(),
            Self::NotFound => (
                StatusCode::NOT_FOUND,
                Json(json!({
                    "error": "not_found",
                    "message": "Not found"
                })),
            )
                .into_response(),
            Self::Validation(message) => (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": "validation_error",
                    "message": message
                })),
            )
                .into_response(),
            Self::MethodNotAllowed(message) => (
                StatusCode::METHOD_NOT_ALLOWED,
                Json(json!({
                    "error": "method_not_allowed",
                    "message": message
                })),
            )
                .into_response(),
            Self::Conflict { fields } => (
                StatusCode::CONFLICT,
                Json(json!({
                    "error": "conflict",
                    "message": "Conflict",
                    "conflicts": fields
                })),
            )
                .into_response(),
            Self::BusinessConflict(message) => (
                StatusCode::CONFLICT,
                Json(json!({
                    "error": "conflict",
                    "message": message
                })),
            )
                .into_response(),
            Self::BadGateway(message) => (
                StatusCode::BAD_GATEWAY,
                Json(json!({
                    "error": "bad_gateway",
                    "message": message
                })),
            )
                .into_response(),
            Self::GatewayTimeout(message) => (
                StatusCode::GATEWAY_TIMEOUT,
                Json(json!({
                    "error": "gateway_timeout",
                    "message": message
                })),
            )
                .into_response(),
            Self::PayloadTooLarge(message) => (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({
                    "error": "payload_too_large",
                    "message": message
                })),
            )
                .into_response(),
            Self::ServiceUnavailable(message) => (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({
                    "error": "service_unavailable",
                    "message": message
                })),
            )
                .into_response(),
            Self::Internal(err) => {
                tracing::error!(error = ?err, "internal server error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({
                        "error": "internal_error",
                        "message": "Internal server error"
                    })),
                )
                    .into_response()
            }
        }
    }
}
