//! Resend HTTPS API client and HTTP-to-SMTP status code mapping.

use std::time::Duration;

use reqwest::StatusCode;
use serde::Deserialize;
use tracing::{info, warn};

use crate::mime::ResendEmailRequest;

/// Default Resend transactional email API endpoint (Cloudflare-fronted, IPv6-capable).
pub const DEFAULT_RESEND_API_URL: &str = "https://api.resend.com/emails";

/// Default outbound HTTP timeout in seconds for a single Resend API call.
pub const DEFAULT_HTTP_TIMEOUT_SECS: u64 = 15;

/// Maximum response bytes read from Resend for diagnostic error messages.
const MAX_ERROR_BODY_BYTES: usize = 4096;

/// Maximum sanitized length of the SMTP reply text.
const MAX_SMTP_MESSAGE_CHARS: usize = 200;

/// Structured SMTP reply generated for a delivery outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmtpResponse {
    /// Three-digit SMTP reply code (e.g. `250`, `451`, `550`).
    pub code: u16,
    /// RFC 3463 enhanced status code (e.g. `"2.0.0"`, `"4.4.1"`, `"5.7.1"`).
    pub enhanced: &'static str,
    /// Single-line human-readable status message (never containing secrets or CR/LF).
    pub message: String,
}

impl SmtpResponse {
    /// Format this reply as a single CRLF-terminated SMTP response line.
    pub fn format_line(&self) -> String {
        let safe = sanitize_smtp_text(&self.message);
        format!("{} {} {}\r\n", self.code, self.enhanced, safe)
    }
}

/// Async HTTP client for forwarding messages to Resend's `/emails` endpoint.
#[derive(Debug, Clone)]
pub struct ResendClient {
    api_url: String,
    http: reqwest::Client,
}

#[derive(Deserialize)]
struct ResendErrorBody {
    message: Option<String>,
}

impl ResendClient {
    /// Construct a new [`ResendClient`] targeting `api_url` with the given request `timeout`.
    pub fn new(api_url: String, timeout: Duration) -> Result<Self, reqwest::Error> {
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .use_rustls_tls()
            .user_agent("kinet-resend-smtp-bridge/0.1")
            .build()?;
        Ok(Self { api_url, http })
    }

    /// Deliver `payload` to Resend using `api_key` as the Bearer token and map the result to SMTP.
    pub async fn send(&self, api_key: &str, payload: &ResendEmailRequest) -> SmtpResponse {
        let response = match self
            .http
            .post(&self.api_url)
            .bearer_auth(api_key)
            .json(payload)
            .send()
            .await
        {
            Ok(resp) => resp,
            Err(err) => {
                let reason = if err.is_timeout() {
                    "Resend API request timed out"
                } else if err.is_connect() {
                    "Failed to connect to Resend API"
                } else {
                    "Resend API transport error"
                };
                warn!(
                    timeout = err.is_timeout(),
                    connect = err.is_connect(),
                    "Resend API request failed"
                );
                return SmtpResponse {
                    code: 451,
                    enhanced: "4.4.1",
                    message: reason.to_string(),
                };
            }
        };

        let status = response.status();
        let body = read_bounded_body(response, MAX_ERROR_BODY_BYTES).await;
        let mapped = map_http_status(status, &body);

        if status.is_success() {
            info!(
                status = status.as_u16(),
                recipients = payload.to.len(),
                "delivered email via Resend API"
            );
        } else {
            warn!(
                status = status.as_u16(),
                smtp_code = mapped.code,
                "Resend API rejected email"
            );
        }

        mapped
    }
}

async fn read_bounded_body(mut response: reqwest::Response, max_bytes: usize) -> String {
    let mut buf = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        let remaining = max_bytes.saturating_sub(buf.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        buf.extend_from_slice(&chunk[..take]);
        if buf.len() >= max_bytes {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// Map a Resend HTTP status code and response body snippet to an [`SmtpResponse`].
pub fn map_http_status(status: StatusCode, body: &str) -> SmtpResponse {
    if status.is_success() {
        return SmtpResponse {
            code: 250,
            enhanced: "2.0.0",
            message: "Message accepted by Resend".to_string(),
        };
    }

    let detail = extract_error_detail(body);

    if status == StatusCode::TOO_MANY_REQUESTS {
        let msg = match detail {
            Some(d) => format!("Resend rate limit exceeded: {d}"),
            None => "Resend rate limit exceeded".to_string(),
        };
        return SmtpResponse {
            code: 451,
            enhanced: "4.7.1",
            message: sanitize_smtp_text(&msg),
        };
    }

    if status.is_server_error() {
        let msg = match detail {
            Some(d) => format!("Resend server error ({}): {d}", status.as_u16()),
            None => format!("Resend server error ({})", status.as_u16()),
        };
        return SmtpResponse {
            code: 451,
            enhanced: "4.4.1",
            message: sanitize_smtp_text(&msg),
        };
    }

    let msg = match detail {
        Some(d) => format!("Resend rejected message ({}): {d}", status.as_u16()),
        None => format!("Resend rejected message ({})", status.as_u16()),
    };
    SmtpResponse {
        code: 550,
        enhanced: "5.7.1",
        message: sanitize_smtp_text(&msg),
    }
}

fn extract_error_detail(body: &str) -> Option<String> {
    if let Ok(parsed) = serde_json::from_str::<ResendErrorBody>(body) {
        if let Some(msg) = parsed.message {
            let clean = sanitize_smtp_text(&msg);
            if !clean.is_empty() {
                return Some(clean);
            }
        }
    }
    let clean = sanitize_smtp_text(body);
    (!clean.is_empty()).then_some(clean)
}

fn sanitize_smtp_text(input: &str) -> String {
    let mut out = String::new();
    let mut last_was_space = false;
    for ch in input.chars() {
        let mapped = if ch.is_control() || ch == '\r' || ch == '\n' {
            ' '
        } else {
            ch
        };
        if mapped == ' ' {
            if !last_was_space && !out.is_empty() {
                out.push(' ');
                last_was_space = true;
            }
        } else {
            out.push(mapped);
            last_was_space = false;
        }
        if out.chars().count() >= MAX_SMTP_MESSAGE_CHARS {
            break;
        }
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    fn sample_payload() -> ResendEmailRequest {
        ResendEmailRequest {
            from: "Kinet Demo <noreply@example.com>".to_string(),
            to: vec!["alice@example.com".to_string()],
            subject: "Hello".to_string(),
            text: Some("Body text".to_string()),
            html: None,
            reply_to: None,
            headers: None,
        }
    }

    #[test]
    fn maps_http_statuses_to_smtp_codes() {
        let ok = map_http_status(StatusCode::OK, r#"{"id":"email_123"}"#);
        assert_eq!(ok.code, 250);
        assert_eq!(ok.enhanced, "2.0.0");

        let created = map_http_status(StatusCode::CREATED, r#"{"id":"email_456"}"#);
        assert_eq!(created.code, 250);

        let limited = map_http_status(
            StatusCode::TOO_MANY_REQUESTS,
            r#"{"message":"Too many requests"}"#,
        );
        assert_eq!(limited.code, 451);
        assert_eq!(limited.enhanced, "4.7.1");
        assert!(limited.message.contains("Too many requests"));

        let server_err = map_http_status(StatusCode::BAD_GATEWAY, "upstream\r\n550 injected");
        assert_eq!(server_err.code, 451);
        assert_eq!(server_err.enhanced, "4.4.1");
        assert!(!server_err.format_line().contains("\r\n550"));

        for status in [
            StatusCode::BAD_REQUEST,
            StatusCode::UNAUTHORIZED,
            StatusCode::FORBIDDEN,
            StatusCode::UNPROCESSABLE_ENTITY,
        ] {
            let perm = map_http_status(status, r#"{"message":"Invalid domain\r\nline2"}"#);
            assert_eq!(perm.code, 550);
            assert_eq!(perm.enhanced, "5.7.1");
            assert!(perm.message.contains("Invalid domain"));
            assert!(!perm.message.contains('\r'));
            assert!(!perm.message.contains('\n'));
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn send_posts_json_with_bearer_token_to_local_mock_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 4096];
            let n = sock.read(&mut buf).await.expect("read");
            let req_text = String::from_utf8_lossy(&buf[..n]).to_string();
            sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 14\r\n\r\n{\"id\":\"e_123\"}",
            )
            .await
            .expect("write");
            req_text
        });

        let client = ResendClient::new(format!("http://{addr}/emails"), Duration::from_secs(5))
            .expect("client");
        let resp = client.send("re_test_key", &sample_payload()).await;

        assert_eq!(resp.code, 250);
        let raw_req = server.await.expect("server join");
        let lower = raw_req.to_ascii_lowercase();
        assert!(raw_req.starts_with("POST /emails HTTP/1.1\r\n"));
        assert!(lower.contains("authorization: bearer re_test_key\r\n"));
        assert!(lower.contains("content-type: application/json\r\n"));
        assert!(raw_req.contains(r#""from":"Kinet Demo <noreply@example.com>""#));
        assert!(raw_req.contains(r#""to":["alice@example.com"]"#));
        assert!(raw_req.contains(r#""subject":"Hello""#));
        assert!(raw_req.contains(r#""text":"Body text""#));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn send_returns_451_on_connection_refused() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        drop(listener);

        let client = ResendClient::new(format!("http://{addr}/emails"), Duration::from_secs(2))
            .expect("client");
        let resp = client
            .send("re_secret_should_not_leak", &sample_payload())
            .await;

        assert_eq!(resp.code, 451);
        assert_eq!(resp.enhanced, "4.4.1");
        assert!(!resp.message.contains("re_secret_should_not_leak"));
    }
}
