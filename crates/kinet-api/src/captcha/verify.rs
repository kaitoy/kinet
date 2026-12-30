//! Server-side HTTP verification adapters for Cloudflare Turnstile, hCaptcha, and Google Cloud
//! reCAPTCHA Enterprise.

use std::fmt::Write;
use std::time::Duration;

use reqwest::header::CONTENT_TYPE;
use reqwest::Client;
use serde::{Deserialize, Serialize};

use crate::captcha::{
    CaptchaProvider, CaptchaVerifier, CaptchaVerifyError, RecaptchaMode, ResolvedCaptchaConfig,
};
use crate::notifications::smtp::BoxFuture;

/// Default per-request HTTP timeout for upstream CAPTCHA verification calls.
pub const DEFAULT_CAPTCHA_VERIFY_TIMEOUT: Duration = Duration::from_secs(10);

/// Default Cloudflare Turnstile `siteverify` endpoint.
pub const TURNSTILE_VERIFY_URL: &str = "https://challenges.cloudflare.com/turnstile/v0/siteverify";

/// Default hCaptcha `siteverify` endpoint.
pub const HCAPTCHA_VERIFY_URL: &str = "https://api.hcaptcha.com/siteverify";

/// Default Google Cloud reCAPTCHA Enterprise API base URL.
pub const RECAPTCHA_ENTERPRISE_BASE_URL: &str = "https://recaptchaenterprise.googleapis.com";

/// Expected action name enforced for score-based reCAPTCHA Enterprise sign-up assessments.
pub const SIGNUP_CAPTCHA_ACTION: &str = "signup";

/// Production [`CaptchaVerifier`] backed by `reqwest` and `rustls`.
#[derive(Debug, Clone)]
pub struct ReqwestCaptchaVerifier {
    client: Client,
    turnstile_url: String,
    hcaptcha_url: String,
    recaptcha_base_url: String,
}

impl ReqwestCaptchaVerifier {
    /// Create a verifier targeting the official production CAPTCHA provider endpoints.
    pub fn new() -> Result<Self, reqwest::Error> {
        Self::with_endpoints(
            TURNSTILE_VERIFY_URL,
            HCAPTCHA_VERIFY_URL,
            RECAPTCHA_ENTERPRISE_BASE_URL,
            DEFAULT_CAPTCHA_VERIFY_TIMEOUT,
        )
    }

    /// Create a verifier with custom provider base URLs and timeout (primarily for tests).
    pub fn with_endpoints(
        turnstile_url: impl Into<String>,
        hcaptcha_url: impl Into<String>,
        recaptcha_base_url: impl Into<String>,
        timeout: Duration,
    ) -> Result<Self, reqwest::Error> {
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(timeout)
            .build()?;
        Ok(Self {
            client,
            turnstile_url: turnstile_url.into(),
            hcaptcha_url: hcaptcha_url.into(),
            recaptcha_base_url: recaptcha_base_url.into().trim_end_matches('/').to_string(),
        })
    }

    async fn verify_siteverify(
        &self,
        provider_name: &'static str,
        url: &str,
        pairs: &[(&str, &str)],
    ) -> Result<(), CaptchaVerifyError> {
        let body = encode_form_urlencoded(pairs);
        let resp = self
            .client
            .post(url)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await
            .map_err(|err| map_reqwest_error(provider_name, err))?;

        let status = resp.status();
        if !status.is_success() {
            tracing::warn!(
                provider = provider_name,
                status = %status,
                "CAPTCHA provider returned non-success HTTP status"
            );
            return Err(CaptchaVerifyError::UpstreamError);
        }

        let payload: SiteverifyResponse = resp.json().await.map_err(|err| {
            tracing::warn!(
                provider = provider_name,
                error = %err,
                "failed to decode CAPTCHA siteverify response"
            );
            CaptchaVerifyError::UpstreamError
        })?;

        if payload.success {
            Ok(())
        } else {
            tracing::debug!(
                provider = provider_name,
                error_codes = ?payload.error_codes,
                "CAPTCHA siteverify rejected token"
            );
            Err(CaptchaVerifyError::Rejected)
        }
    }

    async fn verify_recaptcha_enterprise(
        &self,
        config: &ResolvedCaptchaConfig,
        token: &str,
        client_ip: Option<&str>,
    ) -> Result<(), CaptchaVerifyError> {
        let Some(project_id) = config.project_id.as_deref() else {
            return Err(CaptchaVerifyError::UpstreamError);
        };
        let url = format!(
            "{}/v1/projects/{project_id}/assessments",
            self.recaptcha_base_url
        );
        let expected_action = match config.recaptcha_mode {
            RecaptchaMode::Checkbox => None,
            RecaptchaMode::Score => Some(SIGNUP_CAPTCHA_ACTION),
        };
        let request_body = RecaptchaAssessmentRequest {
            event: RecaptchaAssessmentEvent {
                token,
                site_key: &config.site_key,
                expected_action,
                user_ip_address: client_ip,
            },
        };

        let resp = self
            .client
            .post(&url)
            .header("x-goog-api-key", &config.secret_key)
            .json(&request_body)
            .send()
            .await
            .map_err(|err| map_reqwest_error("recaptcha_enterprise", err))?;

        let status = resp.status();
        if !status.is_success() {
            tracing::warn!(
                provider = "recaptcha_enterprise",
                status = %status,
                "reCAPTCHA Enterprise CreateAssessment returned non-success HTTP status"
            );
            return Err(CaptchaVerifyError::UpstreamError);
        }

        let payload: RecaptchaAssessmentResponse = resp.json().await.map_err(|err| {
            tracing::warn!(
                provider = "recaptcha_enterprise",
                error = %err,
                "failed to decode reCAPTCHA Enterprise CreateAssessment response"
            );
            CaptchaVerifyError::UpstreamError
        })?;

        let Some(props) = payload.token_properties else {
            tracing::warn!(
                provider = "recaptcha_enterprise",
                "reCAPTCHA Enterprise response missing tokenProperties"
            );
            return Err(CaptchaVerifyError::Rejected);
        };
        if !props.valid {
            tracing::debug!(
                provider = "recaptcha_enterprise",
                invalid_reason = ?props.invalid_reason,
                "reCAPTCHA Enterprise token marked invalid"
            );
            return Err(CaptchaVerifyError::Rejected);
        }

        if config.recaptcha_mode == RecaptchaMode::Score {
            if props.action.as_deref() != Some(SIGNUP_CAPTCHA_ACTION) {
                tracing::debug!(
                    provider = "recaptcha_enterprise",
                    action = ?props.action,
                    expected = SIGNUP_CAPTCHA_ACTION,
                    "reCAPTCHA Enterprise action mismatch"
                );
                return Err(CaptchaVerifyError::Rejected);
            }
            let score = payload
                .risk_analysis
                .and_then(|analysis| analysis.score)
                .filter(|value| value.is_finite());
            match score {
                Some(value) if value >= config.min_score => {}
                other => {
                    tracing::debug!(
                        provider = "recaptcha_enterprise",
                        score = ?other,
                        min_score = config.min_score,
                        "reCAPTCHA Enterprise score below threshold or missing"
                    );
                    return Err(CaptchaVerifyError::Rejected);
                }
            }
        }

        Ok(())
    }
}

#[derive(Debug, Deserialize)]
struct SiteverifyResponse {
    success: bool,
    #[serde(rename = "error-codes", default)]
    error_codes: Vec<String>,
}

#[derive(Serialize)]
struct RecaptchaAssessmentRequest<'a> {
    event: RecaptchaAssessmentEvent<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecaptchaAssessmentEvent<'a> {
    token: &'a str,
    site_key: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    expected_action: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_ip_address: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecaptchaAssessmentResponse {
    token_properties: Option<RecaptchaTokenProperties>,
    risk_analysis: Option<RecaptchaRiskAnalysis>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecaptchaTokenProperties {
    #[serde(default)]
    valid: bool,
    action: Option<String>,
    invalid_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RecaptchaRiskAnalysis {
    score: Option<f64>,
}

fn map_reqwest_error(provider_name: &'static str, err: reqwest::Error) -> CaptchaVerifyError {
    if err.is_timeout() || err.is_connect() {
        tracing::warn!(
            provider = provider_name,
            timed_out = err.is_timeout(),
            "CAPTCHA provider request timed out or failed to connect"
        );
        CaptchaVerifyError::Timeout
    } else {
        tracing::warn!(
            provider = provider_name,
            "CAPTCHA provider HTTP request failed"
        );
        CaptchaVerifyError::UpstreamError
    }
}

/// Encode key/value pairs into an `application/x-www-form-urlencoded` body.
pub fn encode_form_urlencoded(pairs: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (idx, (key, value)) in pairs.iter().enumerate() {
        if idx > 0 {
            out.push('&');
        }
        push_form_component(&mut out, key);
        out.push('=');
        push_form_component(&mut out, value);
    }
    out
}

fn push_form_component(out: &mut String, input: &str) {
    for &byte in input.as_bytes() {
        match byte {
            b'*' | b'-' | b'.' | b'_' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            other => {
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
}

impl CaptchaVerifier for ReqwestCaptchaVerifier {
    fn verify<'a>(
        &'a self,
        config: &'a ResolvedCaptchaConfig,
        token: &'a str,
        client_ip: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), CaptchaVerifyError>> {
        Box::pin(async move {
            match config.provider {
                CaptchaProvider::None => Ok(()),
                CaptchaProvider::Turnstile => {
                    let mut pairs =
                        vec![("secret", config.secret_key.as_str()), ("response", token)];
                    if let Some(ip) = client_ip {
                        pairs.push(("remoteip", ip));
                    }
                    self.verify_siteverify("turnstile", &self.turnstile_url, &pairs)
                        .await
                }
                CaptchaProvider::Hcaptcha => {
                    let mut pairs = vec![
                        ("secret", config.secret_key.as_str()),
                        ("response", token),
                        ("sitekey", config.site_key.as_str()),
                    ];
                    if let Some(ip) = client_ip {
                        pairs.push(("remoteip", ip));
                    }
                    self.verify_siteverify("hcaptcha", &self.hcaptcha_url, &pairs)
                        .await
                }
                CaptchaProvider::RecaptchaEnterprise => {
                    self.verify_recaptcha_enterprise(config, token, client_ip)
                        .await
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::extract::{Path, Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::post;
    use axum::{Json, Router};
    use serde_json::{json, Value};
    use tokio::net::TcpListener;

    use super::*;
    use crate::captcha::{CaptchaProvider, RecaptchaMode};

    #[derive(Debug, Default)]
    struct RecordedRequest {
        path: String,
        query: String,
        content_type: Option<String>,
        api_key_header: Option<String>,
        body: String,
    }

    async fn spawn_mock_server(app: Router) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}")
    }

    #[test]
    fn encodes_form_urlencoded_special_characters() {
        let encoded = encode_form_urlencoded(&[
            ("secret", "a+b=c&d%e"),
            ("response", "tok en/123"),
            ("remoteip", "2001:db8::1"),
        ]);
        assert_eq!(
            encoded,
            "secret=a%2Bb%3Dc%26d%25e&response=tok+en%2F123&remoteip=2001%3Adb8%3A%3A1"
        );
    }

    #[tokio::test]
    async fn turnstile_verifies_success_rejection_and_upstream_error() {
        let recorded = Arc::new(Mutex::new(Vec::<RecordedRequest>::new()));
        let rec_clone = Arc::clone(&recorded);
        let app = Router::new().route(
            "/turnstile",
            post(
                |State(rec): State<Arc<Mutex<Vec<RecordedRequest>>>>,
                 headers: HeaderMap,
                 body: String| async move {
                    let ct = headers
                        .get("content-type")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    rec.lock().unwrap().push(RecordedRequest {
                        path: "/turnstile".to_string(),
                        query: String::new(),
                        content_type: ct,
                        api_key_header: None,
                        body: body.clone(),
                    });
                    if body.contains("response=good-tok") {
                        (StatusCode::OK, Json(json!({ "success": true })))
                    } else if body.contains("response=bad-tok") {
                        (
                            StatusCode::OK,
                            Json(json!({ "success": false, "error-codes": ["invalid-input-response"] })),
                        )
                    } else {
                        (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "boom" })))
                    }
                },
            ),
        )
        .with_state(rec_clone);

        let base = spawn_mock_server(app).await;
        let verifier = ReqwestCaptchaVerifier::with_endpoints(
            format!("{base}/turnstile"),
            format!("{base}/hcaptcha"),
            base.clone(),
            Duration::from_secs(5),
        )
        .unwrap();

        let cfg = ResolvedCaptchaConfig {
            provider: CaptchaProvider::Turnstile,
            site_key: "ts-site".to_string(),
            secret_key: "ts-secret+1".to_string(),
            project_id: None,
            recaptcha_mode: RecaptchaMode::Checkbox,
            min_score: 0.5,
        };

        verifier
            .verify(&cfg, "good-tok", Some("198.51.100.7"))
            .await
            .expect("valid turnstile token must pass");
        assert_eq!(
            verifier.verify(&cfg, "bad-tok", None).await,
            Err(CaptchaVerifyError::Rejected)
        );
        assert_eq!(
            verifier.verify(&cfg, "err-tok", None).await,
            Err(CaptchaVerifyError::UpstreamError)
        );

        let reqs = recorded.lock().unwrap();
        assert_eq!(reqs.len(), 3);
        assert_eq!(
            reqs[0].content_type.as_deref(),
            Some("application/x-www-form-urlencoded")
        );
        assert!(reqs[0].body.contains("secret=ts-secret%2B1"));
        assert!(reqs[0].body.contains("response=good-tok"));
        assert!(reqs[0].body.contains("remoteip=198.51.100.7"));
        assert!(!reqs[1].body.contains("remoteip="));
    }

    #[tokio::test]
    async fn hcaptcha_verifies_sitekey_secret_and_ip() {
        let recorded = Arc::new(Mutex::new(Vec::<RecordedRequest>::new()));
        let rec_clone = Arc::clone(&recorded);
        let app = Router::new()
            .route(
                "/hcaptcha",
                post(
                    |State(rec): State<Arc<Mutex<Vec<RecordedRequest>>>>,
                     headers: HeaderMap,
                     body: String| async move {
                        let ct = headers
                            .get("content-type")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_string);
                        rec.lock().unwrap().push(RecordedRequest {
                            path: "/hcaptcha".to_string(),
                            query: String::new(),
                            content_type: ct,
                            api_key_header: None,
                            body: body.clone(),
                        });
                        if body.contains("response=ok") && body.contains("sitekey=hc-site") {
                            (StatusCode::OK, Json(json!({ "success": true })))
                        } else if body.contains("response=nope") {
                            (StatusCode::OK, Json(json!({ "success": false })))
                        } else {
                            (StatusCode::BAD_GATEWAY, Json(json!({})))
                        }
                    },
                ),
            )
            .with_state(rec_clone);

        let base = spawn_mock_server(app).await;
        let verifier = ReqwestCaptchaVerifier::with_endpoints(
            format!("{base}/turnstile"),
            format!("{base}/hcaptcha"),
            base.clone(),
            Duration::from_secs(5),
        )
        .unwrap();

        let cfg = ResolvedCaptchaConfig {
            provider: CaptchaProvider::Hcaptcha,
            site_key: "hc-site".to_string(),
            secret_key: "hc-secret".to_string(),
            project_id: None,
            recaptcha_mode: RecaptchaMode::Checkbox,
            min_score: 0.5,
        };

        verifier
            .verify(&cfg, "ok", Some("203.0.113.9"))
            .await
            .expect("valid hcaptcha token must pass");
        assert_eq!(
            verifier.verify(&cfg, "nope", None).await,
            Err(CaptchaVerifyError::Rejected)
        );
        assert_eq!(
            verifier.verify(&cfg, "502", None).await,
            Err(CaptchaVerifyError::UpstreamError)
        );

        let reqs = recorded.lock().unwrap();
        assert!(reqs[0].body.contains("sitekey=hc-site"));
        assert!(reqs[0].body.contains("secret=hc-secret"));
        assert!(reqs[0].body.contains("remoteip=203.0.113.9"));
    }

    #[tokio::test]
    async fn recaptcha_enterprise_checkbox_and_score_modes_enforce_header_action_and_score() {
        let recorded = Arc::new(Mutex::new(Vec::<RecordedRequest>::new()));
        let rec_clone = Arc::clone(&recorded);
        let app = Router::new()
            .route(
                "/v1/projects/{project_id}/assessments",
                post(
                    |State(rec): State<Arc<Mutex<Vec<RecordedRequest>>>>,
                     Path(project_id): Path<String>,
                     Query(query): Query<std::collections::HashMap<String, String>>,
                     headers: HeaderMap,
                     Json(body): Json<Value>| async move {
                        let api_key = headers
                            .get("x-goog-api-key")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_string);
                        rec.lock().unwrap().push(RecordedRequest {
                            path: format!("/v1/projects/{project_id}/assessments"),
                            query: format!("{query:?}"),
                            content_type: headers
                                .get("content-type")
                                .and_then(|v| v.to_str().ok())
                                .map(str::to_string),
                            api_key_header: api_key,
                            body: body.to_string(),
                        });
                        let token = body["event"]["token"].as_str().unwrap_or_default();
                        match token {
                            "checkbox-ok" => (
                                StatusCode::OK,
                                Json(json!({ "tokenProperties": { "valid": true } })),
                            ),
                            "checkbox-invalid" => (
                                StatusCode::OK,
                                Json(json!({ "tokenProperties": { "valid": false, "invalidReason": "EXPIRED" } })),
                            ),
                            "score-ok" => (
                                StatusCode::OK,
                                Json(json!({
                                    "tokenProperties": { "valid": true, "action": "signup" },
                                    "riskAnalysis": { "score": 0.8 }
                                })),
                            ),
                            "score-low" => (
                                StatusCode::OK,
                                Json(json!({
                                    "tokenProperties": { "valid": true, "action": "signup" },
                                    "riskAnalysis": { "score": 0.4 }
                                })),
                            ),
                            "score-wrong-action" => (
                                StatusCode::OK,
                                Json(json!({
                                    "tokenProperties": { "valid": true, "action": "login" },
                                    "riskAnalysis": { "score": 0.9 }
                                })),
                            ),
                            "score-missing" => (
                                StatusCode::OK,
                                Json(json!({
                                    "tokenProperties": { "valid": true, "action": "signup" },
                                    "riskAnalysis": {}
                                })),
                            ),
                            _ => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({}))),
                        }
                    },
                ),
            )
            .with_state(rec_clone);

        let base = spawn_mock_server(app).await;
        let verifier = ReqwestCaptchaVerifier::with_endpoints(
            format!("{base}/turnstile"),
            format!("{base}/hcaptcha"),
            base.clone(),
            Duration::from_secs(5),
        )
        .unwrap();

        let checkbox_cfg = ResolvedCaptchaConfig {
            provider: CaptchaProvider::RecaptchaEnterprise,
            site_key: "rc-site".to_string(),
            secret_key: "gcp-api-key-secret".to_string(),
            project_id: Some("my-proj".to_string()),
            recaptcha_mode: RecaptchaMode::Checkbox,
            min_score: 0.5,
        };
        verifier
            .verify(&checkbox_cfg, "checkbox-ok", Some("198.51.100.1"))
            .await
            .expect("checkbox valid token must pass");
        assert_eq!(
            verifier
                .verify(&checkbox_cfg, "checkbox-invalid", None)
                .await,
            Err(CaptchaVerifyError::Rejected)
        );

        let score_cfg = ResolvedCaptchaConfig {
            recaptcha_mode: RecaptchaMode::Score,
            min_score: 0.6,
            ..checkbox_cfg
        };
        verifier
            .verify(&score_cfg, "score-ok", Some("198.51.100.2"))
            .await
            .expect("high-score signup token must pass");
        assert_eq!(
            verifier.verify(&score_cfg, "score-low", None).await,
            Err(CaptchaVerifyError::Rejected)
        );
        assert_eq!(
            verifier
                .verify(&score_cfg, "score-wrong-action", None)
                .await,
            Err(CaptchaVerifyError::Rejected)
        );
        assert_eq!(
            verifier.verify(&score_cfg, "score-missing", None).await,
            Err(CaptchaVerifyError::Rejected)
        );
        assert_eq!(
            verifier.verify(&score_cfg, "503", None).await,
            Err(CaptchaVerifyError::UpstreamError)
        );

        let reqs = recorded.lock().unwrap();
        assert_eq!(reqs[0].path, "/v1/projects/my-proj/assessments");
        assert_eq!(reqs[0].query, "{}");
        assert_eq!(
            reqs[0].api_key_header.as_deref(),
            Some("gcp-api-key-secret")
        );
        let first_body: Value = serde_json::from_str(&reqs[0].body).unwrap();
        assert_eq!(first_body["event"]["siteKey"], "rc-site");
        assert_eq!(first_body["event"]["userIpAddress"], "198.51.100.1");
        assert!(first_body["event"].get("expectedAction").is_none());

        let score_body: Value = serde_json::from_str(&reqs[2].body).unwrap();
        assert_eq!(score_body["event"]["expectedAction"], "signup");
    }

    #[tokio::test]
    async fn times_out_fail_closed_on_slow_upstream() {
        let app = Router::new().route(
            "/turnstile",
            post(|| async {
                tokio::time::sleep(Duration::from_millis(250)).await;
                (StatusCode::OK, Json(json!({ "success": true })))
            }),
        );
        let base = spawn_mock_server(app).await;
        let verifier = ReqwestCaptchaVerifier::with_endpoints(
            format!("{base}/turnstile"),
            format!("{base}/hcaptcha"),
            base,
            Duration::from_millis(40),
        )
        .unwrap();
        let cfg = ResolvedCaptchaConfig {
            provider: CaptchaProvider::Turnstile,
            site_key: "ts-site".to_string(),
            secret_key: "ts-secret".to_string(),
            project_id: None,
            recaptcha_mode: RecaptchaMode::Checkbox,
            min_score: 0.5,
        };
        assert_eq!(
            verifier.verify(&cfg, "tok", None).await,
            Err(CaptchaVerifyError::Timeout)
        );
    }

    #[tokio::test]
    async fn does_not_follow_http_redirects_to_prevent_credential_forwarding() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let redirect_target_hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = Arc::clone(&redirect_target_hits);

        let app = Router::new()
            .route(
                "/v1/projects/{project_id}/assessments",
                post(|| async {
                    (
                        StatusCode::TEMPORARY_REDIRECT,
                        [(axum::http::header::LOCATION, "/leaked")],
                    )
                }),
            )
            .route(
                "/leaked",
                post(move || {
                    let hits = Arc::clone(&hits_clone);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            Json(json!({ "tokenProperties": { "valid": true } })),
                        )
                    }
                }),
            );

        let base = spawn_mock_server(app).await;
        let verifier = ReqwestCaptchaVerifier::with_endpoints(
            format!("{base}/turnstile"),
            format!("{base}/hcaptcha"),
            base,
            Duration::from_secs(5),
        )
        .unwrap();
        let cfg = ResolvedCaptchaConfig {
            provider: CaptchaProvider::RecaptchaEnterprise,
            site_key: "rc-site".to_string(),
            secret_key: "gcp-secret".to_string(),
            project_id: Some("my-proj".to_string()),
            recaptcha_mode: RecaptchaMode::Checkbox,
            min_score: 0.5,
        };

        assert_eq!(
            verifier.verify(&cfg, "tok", None).await,
            Err(CaptchaVerifyError::UpstreamError)
        );
        assert_eq!(
            redirect_target_hits.load(Ordering::SeqCst),
            0,
            "verifier must never follow HTTP redirects"
        );
    }
}
