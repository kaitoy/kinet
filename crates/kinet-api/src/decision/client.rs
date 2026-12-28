//! Async HTTP client for calling Jev-compatible Decision APIs.

use std::collections::BTreeMap;
use std::time::Duration;

use reqwest::header::{HeaderName, HeaderValue};
use serde_json::Value;

use crate::config::DecisionApiConfig;

use super::{DecisionAnswer, DecisionClientError, DecisionQuestion, DecisionResponse};

/// Maximum Decision API HTTP response body size buffered into memory (1 MiB).
pub const MAX_DECISION_RESPONSE_BYTES: usize = 1024 * 1024;

/// HTTP client configured for a specific Jev-compatible Decision API endpoint.
#[derive(Debug, Clone)]
pub struct DecisionClient {
    http: reqwest::Client,
    config: DecisionApiConfig,
    auth_header_name: HeaderName,
    auth_header_value: Option<HeaderValue>,
}

impl DecisionClient {
    /// Construct a new `DecisionClient` from validated `DecisionApiConfig`.
    pub fn new(config: DecisionApiConfig) -> Result<Self, DecisionClientError> {
        let auth_header_name = config.auth_header.parse::<HeaderName>().map_err(|err| {
            DecisionClientError::InvalidConfig(format!(
                "invalid auth header name '{}': {err}",
                config.auth_header
            ))
        })?;

        let auth_header_value = match config
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            Some(api_key) => {
                let raw_value = if config.auth_header.eq_ignore_ascii_case("authorization")
                    && !api_key
                        .get(..7)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("bearer "))
                {
                    format!("Bearer {api_key}")
                } else {
                    api_key.to_string()
                };

                let mut header_value = HeaderValue::from_str(&raw_value).map_err(|_| {
                    DecisionClientError::InvalidConfig(
                        "API key contains invalid HTTP header characters".to_string(),
                    )
                })?;
                header_value.set_sensitive(true);
                Some(header_value)
            }
            None => None,
        };

        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_millis(config.timeout_ms))
            .build()
            .map_err(|err| {
                DecisionClientError::InvalidConfig(format!("failed to build HTTP client: {err}"))
            })?;

        Ok(Self {
            http,
            config,
            auth_header_name,
            auth_header_value,
        })
    }

    /// Evaluate a batch of named `DecisionQuestion`s against the provided formatted context string.
    pub async fn evaluate(
        &self,
        context: &str,
        questions: &BTreeMap<String, DecisionQuestion>,
    ) -> Result<BTreeMap<String, DecisionAnswer>, DecisionClientError> {
        let mut payload = serde_json::Map::new();
        payload.insert(
            "model".to_string(),
            Value::String(self.config.model.clone()),
        );
        payload.insert(
            self.config.context_field.as_str().to_string(),
            Value::String(context.to_string()),
        );
        payload.insert(
            "questions".to_string(),
            serde_json::to_value(questions).map_err(|err| {
                DecisionClientError::InvalidConfig(format!("failed to serialize questions: {err}"))
            })?,
        );

        let safe_endpoint = redact_endpoint_query(&self.config.endpoint_url);

        let mut request = self
            .http
            .post(&self.config.endpoint_url)
            .json(&Value::Object(payload));
        if let Some(header_value) = &self.auth_header_value {
            request = request.header(self.auth_header_name.clone(), header_value.clone());
        }

        let mut response = request.send().await.map_err(|err| {
            if err.is_timeout() {
                tracing::warn!(
                    endpoint = %safe_endpoint,
                    "decision API request timed out"
                );
                DecisionClientError::Timeout
            } else {
                let sanitized = err.without_url().to_string();
                tracing::warn!(
                    endpoint = %safe_endpoint,
                    error = %sanitized,
                    "decision API transport error"
                );
                DecisionClientError::Transport(sanitized)
            }
        })?;

        let status = response.status();
        if !status.is_success() {
            let code = status.as_u16();
            tracing::warn!(
                endpoint = %safe_endpoint,
                status = code,
                "decision API returned non-success status"
            );
            return Err(DecisionClientError::UpstreamStatus(code));
        }

        if let Some(content_length) = response.content_length() {
            if content_length > MAX_DECISION_RESPONSE_BYTES as u64 {
                tracing::warn!(
                    endpoint = %safe_endpoint,
                    content_length,
                    max_bytes = MAX_DECISION_RESPONSE_BYTES,
                    "decision API response Content-Length exceeds limit"
                );
                return Err(DecisionClientError::InvalidResponse(format!(
                    "decision API response exceeds {MAX_DECISION_RESPONSE_BYTES} bytes"
                )));
            }
        }

        let initial_cap = response
            .content_length()
            .and_then(|len| usize::try_from(len).ok())
            .map(|len| len.min(MAX_DECISION_RESPONSE_BYTES))
            .unwrap_or(0);
        let mut body = Vec::with_capacity(initial_cap);
        while let Some(chunk) = response.chunk().await.map_err(|err| {
            if err.is_timeout() {
                tracing::warn!(
                    endpoint = %safe_endpoint,
                    "decision API response body timed out"
                );
                DecisionClientError::Timeout
            } else {
                let sanitized = err.without_url().to_string();
                tracing::warn!(
                    endpoint = %safe_endpoint,
                    error = %sanitized,
                    "decision API response read error"
                );
                DecisionClientError::Transport(sanitized)
            }
        })? {
            if body.len().saturating_add(chunk.len()) > MAX_DECISION_RESPONSE_BYTES {
                tracing::warn!(
                    endpoint = %safe_endpoint,
                    max_bytes = MAX_DECISION_RESPONSE_BYTES,
                    "decision API response body exceeded size limit"
                );
                return Err(DecisionClientError::InvalidResponse(format!(
                    "decision API response exceeds {MAX_DECISION_RESPONSE_BYTES} bytes"
                )));
            }
            body.extend_from_slice(&chunk);
        }

        let parsed: DecisionResponse = serde_json::from_slice(&body).map_err(|err| {
            tracing::warn!(
                endpoint = %safe_endpoint,
                error = %err,
                "decision API returned invalid JSON payload"
            );
            DecisionClientError::InvalidResponse(err.to_string())
        })?;

        Ok(parsed.answers)
    }
}

fn redact_endpoint_query(endpoint_url: &str) -> &str {
    match endpoint_url.find('?') {
        Some(idx) => &endpoint_url[..idx],
        None => endpoint_url,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::body::Bytes;
    use axum::extract::State;
    use axum::http::{HeaderMap, Method, StatusCode, Uri};
    use axum::routing::post;
    use axum::Router;
    use serde_json::{json, Value};
    use tokio::net::TcpListener;

    use super::*;
    use crate::config::{DecisionApiProvider, DecisionContextField};
    use crate::error::ApiError;

    #[derive(Clone, Debug)]
    struct CapturedRequest {
        method: Method,
        path: String,
        headers: Vec<(String, String)>,
        body: Value,
    }

    #[derive(Clone)]
    struct MockState {
        captured: Arc<Mutex<Vec<CapturedRequest>>>,
        response_status: StatusCode,
        response_body: Vec<u8>,
        delay_ms: u64,
    }

    async fn mock_handler(
        State(state): State<MockState>,
        method: Method,
        uri: Uri,
        headers: HeaderMap,
        body: Bytes,
    ) -> (
        StatusCode,
        [(axum::http::header::HeaderName, &'static str); 1],
        Vec<u8>,
    ) {
        if state.delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(state.delay_ms)).await;
        }

        let header_pairs = headers
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|val| (name.as_str().to_ascii_lowercase(), val.to_string()))
            })
            .collect();

        let parsed_body = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
        state
            .captured
            .lock()
            .expect("lock captured requests")
            .push(CapturedRequest {
                method,
                path: uri.path().to_string(),
                headers: header_pairs,
                body: parsed_body,
            });

        (
            state.response_status,
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            state.response_body.clone(),
        )
    }

    async fn spawn_mock_server(
        path: &str,
        response_status: StatusCode,
        response_body: Vec<u8>,
        delay_ms: u64,
    ) -> (
        String,
        Arc<Mutex<Vec<CapturedRequest>>>,
        tokio::task::JoinHandle<()>,
    ) {
        let captured = Arc::new(Mutex::new(Vec::new()));
        let state = MockState {
            captured: Arc::clone(&captured),
            response_status,
            response_body,
            delay_ms,
        };

        let app = Router::new()
            .route(path, post(mock_handler))
            .with_state(state);

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let addr = listener.local_addr().expect("local addr");
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        (format!("http://{addr}{path}"), captured, handle)
    }

    fn sample_questions() -> BTreeMap<String, DecisionQuestion> {
        let mut criteria = BTreeMap::new();
        criteria.insert(
            "urgent".to_string(),
            "Critical production outage".to_string(),
        );
        criteria.insert("low".to_string(), "Minor inquiry".to_string());

        let mut questions = BTreeMap::new();
        questions.insert(
            "priority".to_string(),
            DecisionQuestion::Choice {
                instructions: "Select priority".to_string(),
                criteria,
            },
        );
        questions
    }

    fn header_value<'a>(req: &'a CapturedRequest, name: &str) -> Option<&'a str> {
        let needle = name.to_ascii_lowercase();
        req.headers
            .iter()
            .find(|(k, _)| k == &needle)
            .map(|(_, v)| v.as_str())
    }

    #[tokio::test]
    async fn client_sends_jev_microsoft_and_gemini_wire_formats() {
        let mock_resp = serde_json::to_vec(&json!({
            "answers": {
                "priority": {
                    "type": "choice",
                    "choice": "urgent",
                    "probabilities": { "urgent": 0.92, "low": 0.08 }
                }
            }
        }))
        .expect("serialize mock response");

        // 1. Jev preset: Authorization: Bearer secret-jev + "state"
        let (jev_url, jev_cap, jev_handle) =
            spawn_mock_server("/v1/systemone", StatusCode::OK, mock_resp.clone(), 0).await;
        let jev_client = DecisionClient::new(DecisionApiConfig {
            provider: DecisionApiProvider::Jev,
            endpoint_url: jev_url,
            api_key: Some("secret-jev".to_string()),
            model: "jev-latest".to_string(),
            timeout_ms: 2000,
            auth_header: "Authorization".to_string(),
            context_field: DecisionContextField::State,
        })
        .expect("jev client");
        let jev_ans = jev_client
            .evaluate("Checkout API 503", &sample_questions())
            .await
            .expect("jev evaluate should succeed");
        assert_eq!(jev_ans["priority"].choice.as_deref(), Some("urgent"));
        {
            let reqs = jev_cap.lock().expect("lock");
            assert_eq!(reqs.len(), 1);
            assert_eq!(reqs[0].method, Method::POST);
            assert_eq!(reqs[0].path, "/v1/systemone");
            assert_eq!(
                header_value(&reqs[0], "authorization"),
                Some("Bearer secret-jev")
            );
            assert_eq!(reqs[0].body["state"], "Checkout API 503");
            assert!(reqs[0].body.get("input").is_none());
            assert_eq!(reqs[0].body["model"], "jev-latest");
        }
        jev_handle.abort();

        // 2. Microsoft Decision 1.1 preset: api-key: secret-ms (no Bearer) + "state"
        let (ms_url, ms_cap, ms_handle) = spawn_mock_server(
            "/providers/microsoft/v1/systemone",
            StatusCode::OK,
            mock_resp.clone(),
            0,
        )
        .await;
        let ms_client = DecisionClient::new(DecisionApiConfig {
            provider: DecisionApiProvider::Microsoft,
            endpoint_url: ms_url,
            api_key: Some("secret-ms".to_string()),
            model: "Decision-1.1".to_string(),
            timeout_ms: 2000,
            auth_header: "api-key".to_string(),
            context_field: DecisionContextField::State,
        })
        .expect("microsoft client");
        ms_client
            .evaluate("Payments degraded", &sample_questions())
            .await
            .expect("microsoft evaluate should succeed");
        {
            let reqs = ms_cap.lock().expect("lock");
            assert_eq!(reqs.len(), 1);
            assert_eq!(reqs[0].path, "/providers/microsoft/v1/systemone");
            assert_eq!(header_value(&reqs[0], "api-key"), Some("secret-ms"));
            assert!(header_value(&reqs[0], "authorization").is_none());
            assert_eq!(reqs[0].body["state"], "Payments degraded");
        }
        ms_handle.abort();

        // 3. Gemini Decision 1 preset: x-goog-api-key: secret-gem (no Bearer) + "input"
        let (gem_url, gem_cap, gem_handle) =
            spawn_mock_server("/v1beta/decisions", StatusCode::OK, mock_resp.clone(), 0).await;
        let gem_client = DecisionClient::new(DecisionApiConfig {
            provider: DecisionApiProvider::Gemini,
            endpoint_url: gem_url,
            api_key: Some("secret-gem".to_string()),
            model: "gemini-decision-1".to_string(),
            timeout_ms: 2000,
            auth_header: "x-goog-api-key".to_string(),
            context_field: DecisionContextField::Input,
        })
        .expect("gemini client");
        gem_client
            .evaluate("Login timeout", &sample_questions())
            .await
            .expect("gemini evaluate should succeed");
        {
            let reqs = gem_cap.lock().expect("lock");
            assert_eq!(reqs.len(), 1);
            assert_eq!(reqs[0].path, "/v1beta/decisions");
            assert_eq!(header_value(&reqs[0], "x-goog-api-key"), Some("secret-gem"));
            assert!(header_value(&reqs[0], "authorization").is_none());
            assert_eq!(reqs[0].body["input"], "Login timeout");
            assert!(reqs[0].body.get("state").is_none());
        }
        gem_handle.abort();

        // 4. Omitted api_key sends no auth header
        let (noauth_url, noauth_cap, noauth_handle) =
            spawn_mock_server("/v1/systemone", StatusCode::OK, mock_resp.clone(), 0).await;
        let noauth_client = DecisionClient::new(DecisionApiConfig {
            provider: DecisionApiProvider::Jev,
            endpoint_url: noauth_url,
            api_key: None,
            model: "jev-latest".to_string(),
            timeout_ms: 2000,
            auth_header: "Authorization".to_string(),
            context_field: DecisionContextField::State,
        })
        .expect("noauth client");
        noauth_client
            .evaluate("Local gateway test", &sample_questions())
            .await
            .expect("noauth evaluate should succeed");
        {
            let reqs = noauth_cap.lock().expect("lock");
            assert_eq!(reqs.len(), 1);
            assert!(header_value(&reqs[0], "authorization").is_none());
        }
        noauth_handle.abort();

        // 5. Existing "Bearer " prefix is preserved without double-prefixing
        let (bearer_url, bearer_cap, bearer_handle) =
            spawn_mock_server("/v1/systemone", StatusCode::OK, mock_resp, 0).await;
        let bearer_client = DecisionClient::new(DecisionApiConfig {
            provider: DecisionApiProvider::Jev,
            endpoint_url: bearer_url,
            api_key: Some("Bearer already-prefixed-token".to_string()),
            model: "jev-latest".to_string(),
            timeout_ms: 2000,
            auth_header: "Authorization".to_string(),
            context_field: DecisionContextField::State,
        })
        .expect("bearer client");
        assert!(!format!("{bearer_client:?}").contains("already-prefixed-token"));
        bearer_client
            .evaluate("Pre-prefixed token", &sample_questions())
            .await
            .expect("bearer evaluate should succeed");
        {
            let reqs = bearer_cap.lock().expect("lock");
            assert_eq!(
                header_value(&reqs[0], "authorization"),
                Some("Bearer already-prefixed-token")
            );
        }
        bearer_handle.abort();
    }

    #[tokio::test]
    async fn client_maps_timeout_and_upstream_errors() {
        // 1. Slow mock handler exceeding timeout_ms: 150 -> Timeout -> GatewayTimeout
        let ok_body = serde_json::to_vec(&json!({ "answers": {} })).expect("serialize ok");
        let (slow_url, _, slow_handle) =
            spawn_mock_server("/v1/systemone", StatusCode::OK, ok_body, 500).await;
        let slow_client = DecisionClient::new(DecisionApiConfig {
            provider: DecisionApiProvider::Jev,
            endpoint_url: slow_url,
            api_key: None,
            model: "jev-latest".to_string(),
            timeout_ms: 150,
            auth_header: "Authorization".to_string(),
            context_field: DecisionContextField::State,
        })
        .expect("slow client");
        let timeout_err = slow_client
            .evaluate("Slow request", &sample_questions())
            .await
            .expect_err("slow response must time out");
        assert!(matches!(timeout_err, DecisionClientError::Timeout));
        let api_err: ApiError = timeout_err.into();
        assert!(matches!(api_err, ApiError::GatewayTimeout(_)));
        slow_handle.abort();

        // 2. HTTP 500 mock handler -> UpstreamStatus(500) -> BadGateway
        let (err_url, _, err_handle) = spawn_mock_server(
            "/v1/systemone",
            StatusCode::INTERNAL_SERVER_ERROR,
            b"upstream failure".to_vec(),
            0,
        )
        .await;
        let err_client = DecisionClient::new(DecisionApiConfig {
            provider: DecisionApiProvider::Jev,
            endpoint_url: err_url,
            api_key: None,
            model: "jev-latest".to_string(),
            timeout_ms: 2000,
            auth_header: "Authorization".to_string(),
            context_field: DecisionContextField::State,
        })
        .expect("err client");
        let status_err = err_client
            .evaluate("500 request", &sample_questions())
            .await
            .expect_err("500 response must fail");
        assert!(matches!(
            status_err,
            DecisionClientError::UpstreamStatus(500)
        ));
        let api_err: ApiError = status_err.into();
        assert!(matches!(api_err, ApiError::BadGateway(_)));
        err_handle.abort();

        // 3. Malformed JSON -> InvalidResponse(_) -> BadGateway
        let (bad_json_url, _, bad_json_handle) = spawn_mock_server(
            "/v1/systemone",
            StatusCode::OK,
            b"{not valid json".to_vec(),
            0,
        )
        .await;
        let bad_json_client = DecisionClient::new(DecisionApiConfig {
            provider: DecisionApiProvider::Jev,
            endpoint_url: bad_json_url,
            api_key: None,
            model: "jev-latest".to_string(),
            timeout_ms: 2000,
            auth_header: "Authorization".to_string(),
            context_field: DecisionContextField::State,
        })
        .expect("bad json client");
        let parse_err = bad_json_client
            .evaluate("Malformed JSON request", &sample_questions())
            .await
            .expect_err("malformed json must fail");
        assert!(matches!(parse_err, DecisionClientError::InvalidResponse(_)));
        let api_err: ApiError = parse_err.into();
        assert!(matches!(api_err, ApiError::BadGateway(_)));
        bad_json_handle.abort();
    }

    #[test]
    fn redact_endpoint_query_strips_query_strings() {
        assert_eq!(
            redact_endpoint_query("https://api.example.com/v1/systemone?key=secret&v=1"),
            "https://api.example.com/v1/systemone"
        );
        assert_eq!(
            redact_endpoint_query("https://api.example.com/v1/systemone"),
            "https://api.example.com/v1/systemone"
        );
    }

    #[tokio::test]
    async fn client_does_not_follow_redirects_and_returns_upstream_status_302() {
        let ok_body = serde_json::to_vec(&json!({ "answers": {} })).expect("serialize ok");
        let (target_url, target_cap, target_handle) =
            spawn_mock_server("/redirect-target", StatusCode::OK, ok_body, 0).await;

        let redirect_captured = Arc::new(Mutex::new(Vec::<String>::new()));
        let redirect_captured_clone = Arc::clone(&redirect_captured);
        let location_header = HeaderValue::from_str(&target_url).expect("valid redirect url");
        let redirect_app = Router::new().route(
            "/v1/systemone",
            post(move |uri: Uri| {
                let captured = Arc::clone(&redirect_captured_clone);
                let location = location_header.clone();
                async move {
                    captured.lock().expect("lock").push(uri.to_string());
                    (
                        StatusCode::FOUND,
                        [(axum::http::header::LOCATION, location)],
                    )
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind redirect server");
        let redirect_addr = listener.local_addr().expect("local addr");
        let redirect_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, redirect_app).await;
        });

        let client = DecisionClient::new(DecisionApiConfig {
            provider: DecisionApiProvider::Jev,
            endpoint_url: format!("http://{redirect_addr}/v1/systemone?key=super-secret"),
            api_key: Some("secret-token".to_string()),
            model: "jev-latest".to_string(),
            timeout_ms: 2000,
            auth_header: "Authorization".to_string(),
            context_field: DecisionContextField::State,
        })
        .expect("redirect test client");

        let err = client
            .evaluate("Redirect safety check", &sample_questions())
            .await
            .expect_err("302 redirect must not be followed");
        assert!(matches!(err, DecisionClientError::UpstreamStatus(302)));
        assert_eq!(
            redirect_captured.lock().expect("lock").as_slice(),
            ["/v1/systemone?key=super-secret"]
        );
        assert!(
            target_cap.lock().expect("lock").is_empty(),
            "redirect target must never receive forwarded auth headers or context"
        );

        redirect_handle.abort();
        target_handle.abort();
    }

    #[tokio::test]
    async fn client_rejects_oversized_response_by_content_length_and_streaming() {
        // 1. Response with Content-Length > MAX_DECISION_RESPONSE_BYTES -> InvalidResponse
        let oversized_body = vec![b' '; MAX_DECISION_RESPONSE_BYTES + 1];
        let (cl_url, _, cl_handle) =
            spawn_mock_server("/v1/systemone", StatusCode::OK, oversized_body, 0).await;
        let cl_client = DecisionClient::new(DecisionApiConfig {
            provider: DecisionApiProvider::Jev,
            endpoint_url: cl_url,
            api_key: None,
            model: "jev-latest".to_string(),
            timeout_ms: 2000,
            auth_header: "Authorization".to_string(),
            context_field: DecisionContextField::State,
        })
        .expect("cl client");
        let err = cl_client
            .evaluate("Oversized fixed response", &sample_questions())
            .await
            .expect_err("oversized Content-Length response must be rejected");
        assert!(matches!(err, DecisionClientError::InvalidResponse(_)));
        let api_err: ApiError = err.into();
        assert!(matches!(api_err, ApiError::BadGateway(_)));
        cl_handle.abort();

        // 2. Chunked streaming response without Content-Length exceeding MAX_DECISION_RESPONSE_BYTES
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind streaming mock server");
        let stream_addr = listener.local_addr().expect("local addr");
        let stream_handle = tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut req_buf = [0u8; 4096];
                let _ = socket.read(&mut req_buf).await;
                let headers = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n";
                if socket.write_all(headers).await.is_ok() {
                    let chunk = vec![b'a'; 64 * 1024];
                    let chunk_header = format!("{:x}\r\n", chunk.len());
                    // Send 17 * 64 KiB = 1,088 KiB > 1 MiB without Content-Length.
                    for _ in 0..17 {
                        if socket.write_all(chunk_header.as_bytes()).await.is_err()
                            || socket.write_all(&chunk).await.is_err()
                            || socket.write_all(b"\r\n").await.is_err()
                        {
                            break;
                        }
                    }
                    let _ = socket.write_all(b"0\r\n\r\n").await;
                }
            }
        });

        let stream_client = DecisionClient::new(DecisionApiConfig {
            provider: DecisionApiProvider::Jev,
            endpoint_url: format!("http://{stream_addr}/v1/systemone"),
            api_key: None,
            model: "jev-latest".to_string(),
            timeout_ms: 2000,
            auth_header: "Authorization".to_string(),
            context_field: DecisionContextField::State,
        })
        .expect("stream client");
        let stream_err = stream_client
            .evaluate("Oversized chunked response", &sample_questions())
            .await
            .expect_err("oversized streamed response must be rejected");
        assert!(matches!(
            stream_err,
            DecisionClientError::InvalidResponse(_)
        ));
        stream_handle.abort();
    }
}
