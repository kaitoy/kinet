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

impl ApiError {
    /// Split the error into `(status, code, message, details)`, logging `Internal` causes.
    ///
    /// This is the single status/code table shared by the legacy `{ error, message }` body
    /// ([`IntoResponse`]) and the `{ meta, data, error }` envelope
    /// ([`crate::response::enveloped_result`]).
    pub fn into_parts(self) -> (StatusCode, &'static str, String, Option<serde_json::Value>) {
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

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message, details) = self.into_parts();
        let mut body = json!({ "error": code, "message": message });
        // Legacy body keeps details (e.g. `conflicts`) at the top level.
        if let (Some(serde_json::Value::Object(extra)), Some(obj)) = (details, body.as_object_mut())
        {
            obj.extend(extra);
        }
        (status, Json(body)).into_response()
    }
}
