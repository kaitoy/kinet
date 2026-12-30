//! Per-request context middleware and `{ meta, data, error }` API response envelopes.

use axum::body::Body;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Request};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

const MAX_REQUEST_ID_LEN: usize = 128;

/// Header name used to propagate or echo per-request correlation IDs.
pub const REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");

/// Correlation ID sent by the client, unless it is missing or blank.
pub(crate) fn request_id(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(REQUEST_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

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
///
/// Successful responses are produced by [`ApiOk`]; error responses by
/// [`ApiError`]'s `IntoResponse` impl (see [`crate::error::ErrorResponse`]).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ApiResponse<T> {
    /// Per-request timing and correlation metadata.
    pub meta: ApiMeta,
    /// Response payload when the request succeeded, or `null` on error.
    pub data: Option<T>,
    /// Structured error details when the request failed, or `null` on success.
    pub error: Option<ApiEnvelopeError>,
}

tokio::task_local! {
    /// [`RequestContext`] of the request currently being handled, scoped by
    /// [`request_context_middleware`] so responders can build [`ApiMeta`] without extractors.
    static CURRENT_REQUEST: RequestContext;
}

/// Build the [`ApiMeta`] for the in-flight request.
///
/// Outside [`request_context_middleware`] (e.g. unit tests calling `into_response` directly)
/// a fresh request ID and timestamp are generated instead.
pub fn current_meta() -> ApiMeta {
    CURRENT_REQUEST
        .try_with(RequestContext::build_meta)
        .unwrap_or_else(|_| {
            RequestContext {
                request_id: Uuid::new_v4().to_string(),
                received_at: Utc::now(),
            }
            .build_meta()
        })
}

/// Successful JSON response wrapping `T` as `{ meta, data: T, error: null }` with HTTP 200.
///
/// Combine with a status tuple for other codes, e.g. `(StatusCode::CREATED, ApiOk(record))`.
#[derive(Debug, Clone)]
pub struct ApiOk<T>(pub T);

impl<T: Serialize> IntoResponse for ApiOk<T> {
    fn into_response(self) -> Response {
        Json(ApiResponse {
            meta: current_meta(),
            data: Some(self.0),
            error: None,
        })
        .into_response()
    }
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
    req.extensions_mut().insert(ctx.clone());

    let mut response = CURRENT_REQUEST.scope(ctx, next.run(req)).await;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ApiError;
    use axum::http::StatusCode;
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

    fn app() -> Router {
        Router::new()
            .route(
                "/ok",
                get(|| async { (StatusCode::CREATED, ApiOk(json!([{ "id": 1 }]))) }),
            )
            .route(
                "/err",
                get(|| async { Err::<ApiOk<()>, _>(ApiError::Validation("invalid limit".into())) }),
            )
            .layer(axum::middleware::from_fn(request_context_middleware))
    }

    fn get_req(uri: &str, request_id: Option<&str>) -> Request<Body> {
        let mut builder = Request::builder().uri(uri);
        if let Some(id) = request_id {
            builder = builder.header(REQUEST_ID_HEADER, id);
        }
        builder.body(Body::empty()).unwrap()
    }

    #[tokio::test]
    async fn api_ok_serializes_meta_data_and_null_error_with_request_context() {
        let resp = app()
            .oneshot(get_req("/ok", Some("req-123")))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED);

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
    async fn api_error_uses_request_context_meta_and_null_data() {
        let resp = app()
            .oneshot(get_req("/err", Some("req-err")))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let body = read_json(resp).await;
        assert_eq!(body["meta"]["request_id"], "req-err");
        assert!(body["data"].is_null());
        assert_eq!(body["error"]["code"], "validation_error");
        assert_eq!(body["error"]["message"], "invalid limit");
    }

    #[tokio::test]
    async fn api_ok_outside_middleware_generates_fresh_meta() {
        let body = read_json(ApiOk("pong").into_response()).await;
        let request_id = body["meta"]["request_id"].as_str().expect("request_id");
        assert!(Uuid::parse_str(request_id).is_ok());
        assert_eq!(body["data"], "pong");
    }

    #[tokio::test]
    async fn middleware_echoes_inbound_request_id_and_generates_uuid_when_absent() {
        // Explicit inbound header is preserved
        let resp = app()
            .oneshot(get_req("/ok", Some("client-req-42")))
            .await
            .unwrap();
        assert_eq!(
            resp.headers()
                .get(REQUEST_ID_HEADER)
                .and_then(|v| v.to_str().ok()),
            Some("client-req-42")
        );
        let body = read_json(resp).await;
        assert_eq!(body["meta"]["request_id"], "client-req-42");

        // Missing header issues a valid UUIDv4
        let resp2 = app().oneshot(get_req("/ok", None)).await.unwrap();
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
