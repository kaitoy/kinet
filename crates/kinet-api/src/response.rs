//! Per-request context middleware and `{ meta, data, error }` API response envelopes.

use axum::body::Body;
use axum::http::{HeaderName, HeaderValue, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;

const MAX_REQUEST_ID_LEN: usize = 128;

/// Header name used to propagate or echo per-request correlation IDs.
pub const REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");

/// Per-request correlation metadata attached to Axum request extensions by
/// [`request_context_middleware`].
#[derive(Debug, Clone)]
pub struct RequestContext {
    /// Correlation identifier echoed in `X-Request-Id` and `meta.request_id`.
    pub request_id: String,
    /// UTC timestamp when the HTTP request entered the middleware.
    pub received_at: DateTime<Utc>,
}

/// Request metadata block included in every `{ meta, data, error }` response envelope.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ApiMeta {
    /// Request correlation identifier.
    pub request_id: String,
    /// UTC timestamp when the request was received.
    pub received_at: DateTime<Utc>,
    /// UTC timestamp when the response envelope was constructed.
    pub responded_at: DateTime<Utc>,
}

/// Structured error payload returned in the `error` field of an [`ApiResponse`].
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ApiEnvelopeError {
    /// Machine-readable snake_case error code.
    pub code: String,
    /// Human-readable error message.
    pub message: String,
    /// Optional structured error details.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

/// Generic `{ meta, data, error }` API response envelope modeled after `a2flow`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ApiResponse<T> {
    /// Per-request timing and correlation metadata.
    pub meta: ApiMeta,
    /// Response payload when the request succeeded, or `null` on error.
    pub data: Option<T>,
    /// Structured error details when the request failed, or `null` on success.
    pub error: Option<ApiEnvelopeError>,
}

/// Axum middleware that attaches [`RequestContext`] to each request and sets `X-Request-Id`.
pub async fn request_context_middleware(mut req: Request<Body>, next: Next) -> Response {
    let request_id = req
        .headers()
        .get(&REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| {
            !value.is_empty()
                && value.len() <= MAX_REQUEST_ID_LEN
                && value.bytes().all(|b| b.is_ascii_graphic())
        })
        .map(ToString::to_string)
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    let ctx = RequestContext {
        request_id: request_id.clone(),
        received_at: Utc::now(),
    };
    req.extensions_mut().insert(ctx);

    let mut response = next.run(req).await;
    if let Ok(header_value) = HeaderValue::from_str(&request_id) {
        response
            .headers_mut()
            .insert(REQUEST_ID_HEADER, header_value);
    }
    response
}

impl RequestContext {
    /// Construct an [`ApiMeta`] block stamped with the current UTC response timestamp.
    pub fn build_meta(&self) -> ApiMeta {
        ApiMeta {
            request_id: self.request_id.clone(),
            received_at: self.received_at,
            responded_at: Utc::now(),
        }
    }
}

/// Build an HTTP JSON response wrapping `data` in an [`ApiResponse`] with `error: null`.
pub fn enveloped_ok<T: Serialize>(ctx: &RequestContext, status: StatusCode, data: T) -> Response {
    let body = ApiResponse {
        meta: ctx.build_meta(),
        data: Some(data),
        error: None,
    };
    (status, Json(body)).into_response()
}

/// Convert a handler `Result<T, ApiError>` into an [`ApiResponse`] HTTP response.
pub fn enveloped_result<T: Serialize>(
    ctx: &RequestContext,
    status: StatusCode,
    result: Result<T, ApiError>,
) -> Response {
    match result {
        Ok(data) => enveloped_ok(ctx, status, data),
        Err(err) => {
            let (err_status, code, message, details) = match err {
                ApiError::Unauthorized => (
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "Unauthorized".to_string(),
                    None,
                ),
                ApiError::Forbidden => (
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "Forbidden".to_string(),
                    None,
                ),
                ApiError::NotFound => (
                    StatusCode::NOT_FOUND,
                    "not_found",
                    "Not found".to_string(),
                    None,
                ),
                ApiError::Validation(msg) => {
                    (StatusCode::BAD_REQUEST, "validation_error", msg, None)
                }
                ApiError::MethodNotAllowed(msg) => (
                    StatusCode::METHOD_NOT_ALLOWED,
                    "method_not_allowed",
                    msg,
                    None,
                ),
                ApiError::Conflict { fields } => (
                    StatusCode::CONFLICT,
                    "conflict",
                    "Conflict".to_string(),
                    Some(json!({ "conflicts": fields })),
                ),
                ApiError::BusinessConflict(msg) => (StatusCode::CONFLICT, "conflict", msg, None),
                ApiError::BadGateway(msg) => (StatusCode::BAD_GATEWAY, "bad_gateway", msg, None),
                ApiError::GatewayTimeout(msg) => {
                    (StatusCode::GATEWAY_TIMEOUT, "gateway_timeout", msg, None)
                }
                ApiError::PayloadTooLarge(msg) => (
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "payload_too_large",
                    msg,
                    None,
                ),
                ApiError::ServiceUnavailable(msg) => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "service_unavailable",
                    msg,
                    None,
                ),
                ApiError::Internal(inner) => {
                    tracing::error!(error = ?inner, "internal server error");
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal_error",
                        "Internal server error".to_string(),
                        None,
                    )
                }
            };
            let body = ApiResponse::<Value> {
                meta: ctx.build_meta(),
                data: None,
                error: Some(ApiEnvelopeError {
                    code: code.to_string(),
                    message,
                    details,
                }),
            };
            (err_status, Json(body)).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Extension;
    use axum::routing::get;
    use axum::Router;
    use http_body_util::BodyExt;
    use serde_json::json;
    use tower::ServiceExt;
    use uuid::Uuid;

    async fn read_json(resp: Response) -> Value {
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn enveloped_ok_serializes_meta_data_and_null_error() {
        let received_at = Utc::now();
        let ctx = RequestContext {
            request_id: "req-123".to_string(),
            received_at,
        };

        let resp = enveloped_ok(&ctx, StatusCode::OK, vec![json!({ "id": 1 })]);
        assert_eq!(resp.status(), StatusCode::OK);

        let body = read_json(resp).await;
        assert_eq!(body["meta"]["request_id"], "req-123");
        let parsed_received: DateTime<Utc> =
            serde_json::from_value(body["meta"]["received_at"].clone()).unwrap();
        let parsed_responded: DateTime<Utc> =
            serde_json::from_value(body["meta"]["responded_at"].clone()).unwrap();
        assert!(parsed_received <= parsed_responded);
        assert_eq!(body["data"], json!([{ "id": 1 }]));
        assert!(body["error"].is_null());
    }

    #[tokio::test]
    async fn enveloped_result_maps_validation_and_not_found_errors() {
        let ctx = RequestContext {
            request_id: "req-err".to_string(),
            received_at: Utc::now(),
        };

        let bad_req = enveloped_result::<Vec<String>>(
            &ctx,
            StatusCode::OK,
            Err(ApiError::Validation("invalid limit".to_string())),
        );
        assert_eq!(bad_req.status(), StatusCode::BAD_REQUEST);
        let bad_body = read_json(bad_req).await;
        assert_eq!(bad_body["meta"]["request_id"], "req-err");
        assert!(bad_body["data"].is_null());
        assert_eq!(bad_body["error"]["code"], "validation_error");
        assert_eq!(bad_body["error"]["message"], "invalid limit");

        let not_found =
            enveloped_result::<Vec<String>>(&ctx, StatusCode::OK, Err(ApiError::NotFound));
        assert_eq!(not_found.status(), StatusCode::NOT_FOUND);
        let nf_body = read_json(not_found).await;
        assert!(nf_body["data"].is_null());
        assert_eq!(nf_body["error"]["code"], "not_found");
    }

    #[tokio::test]
    async fn middleware_echoes_inbound_request_id_and_generates_uuid_when_absent() {
        let app = Router::new()
            .route(
                "/ping",
                get(|Extension(ctx): Extension<RequestContext>| async move {
                    enveloped_ok(&ctx, StatusCode::OK, "pong")
                }),
            )
            .layer(axum::middleware::from_fn(request_context_middleware));

        // Explicit inbound header is preserved
        let req_with_id = Request::builder()
            .uri("/ping")
            .header(REQUEST_ID_HEADER, "client-req-42")
            .body(Body::empty())
            .unwrap();
        let resp = app.clone().oneshot(req_with_id).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(REQUEST_ID_HEADER)
                .and_then(|v| v.to_str().ok()),
            Some("client-req-42")
        );
        let body = read_json(resp).await;
        assert_eq!(body["meta"]["request_id"], "client-req-42");

        // Missing header issues a valid UUIDv4
        let req_no_id = Request::builder().uri("/ping").body(Body::empty()).unwrap();
        let resp2 = app.oneshot(req_no_id).await.unwrap();
        let header_id = resp2
            .headers()
            .get(REQUEST_ID_HEADER)
            .and_then(|v| v.to_str().ok())
            .expect("x-request-id header")
            .to_string();
        assert!(Uuid::parse_str(&header_id).is_ok());
        let body2 = read_json(resp2).await;
        assert_eq!(body2["meta"]["request_id"], header_id);
    }
}
