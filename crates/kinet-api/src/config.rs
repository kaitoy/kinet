use std::fmt;
use std::str::FromStr;

use axum::http::{HeaderName, HeaderValue};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("missing required environment variable: {0}")]
    MissingEnv(&'static str),
    #[error("invalid value for environment variable {name}: {reason}")]
    InvalidValue { name: &'static str, reason: String },
}

/// Runtime configuration loaded from environment variables.
#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    pub host: String,
    pub port: u16,
    pub jwt_issuer: String,
    pub jwt_access_ttl_secs: u64,
    pub refresh_ttl_days: i64,
    pub jwt_private_key_pem: Option<String>,
    pub jwt_public_key_pem: Option<String>,
    pub jwt_secondary_public_key_pem: Option<String>,
    pub cookie_secure: bool,
    pub archive_after_days: i64,
    pub cors_allowed_origins: Vec<String>,
    /// Optional Jev-compatible Decision API configuration (`None` when disabled).
    pub decision_api: Option<DecisionApiConfig>,
    /// Optional S3-compatible attachment storage configuration (`None` disables attachments).
    pub storage: Option<StorageConfig>,
    /// Maximum accepted attachment size in bytes (`ATTACHMENT_MAX_BYTES`, default 1 GiB).
    pub attachment_max_bytes: u64,
    /// Fixed part size in bytes used for chunked multipart attachment uploads (5 MiB).
    pub attachment_part_bytes: u64,
    /// Maximum number of concurrent attachment upload requests (`ATTACHMENT_UPLOAD_CONCURRENCY`, default 4).
    pub attachment_upload_concurrency: usize,
}

/// S3-compatible object storage settings (AWS S3, MinIO, Cloudflare R2, ...) for attachments.
#[derive(Clone, PartialEq, Eq)]
pub struct StorageConfig {
    /// Custom endpoint URL (`STORAGE_ENDPOINT`); `None` uses the AWS S3 regional endpoint.
    pub endpoint: Option<String>,
    /// Bucket name (`STORAGE_BUCKET`).
    pub bucket: String,
    /// Region (`STORAGE_REGION`, default `us-east-1`).
    pub region: String,
    /// Access key ID (`STORAGE_ACCESS_KEY_ID`); `None` falls back to the AWS credential chain.
    pub access_key_id: Option<String>,
    /// Secret access key (`STORAGE_SECRET_ACCESS_KEY`, redacted in `Debug` output).
    pub secret_access_key: Option<String>,
}

impl fmt::Debug for StorageConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StorageConfig")
            .field("endpoint", &self.endpoint)
            .field("bucket", &self.bucket)
            .field("region", &self.region)
            .field("access_key_id", &self.access_key_id)
            .field(
                "secret_access_key",
                &self.secret_access_key.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Default maximum attachment size (1 GiB).
pub const DEFAULT_ATTACHMENT_MAX_BYTES: u64 = 1_073_741_824;

/// Fixed part size for chunked multipart attachment uploads (5 MiB, S3 minimum).
pub const ATTACHMENT_PART_BYTES: u64 = 5 * 1024 * 1024;

/// Maximum number of parts allowed per S3-compatible multipart upload.
pub const ATTACHMENT_MAX_PARTS: u64 = 10_000;

/// Default maximum number of concurrent attachment upload requests.
pub const DEFAULT_ATTACHMENT_UPLOAD_CONCURRENCY: usize = 4;

/// Supported Jev-compatible Decision API providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionApiProvider {
    /// TypeSafe AI Jev Decision API.
    Jev,
    /// Microsoft Decision 1.1 on Azure / Microsoft Foundry.
    Microsoft,
    /// Google Gemini Decision 1 API.
    Gemini,
}

/// JSON property name used to carry the formatted evaluation context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionContextField {
    /// Use `"state"` (default for Jev and Microsoft Decision 1.1).
    State,
    /// Use `"input"` (default for Gemini Decision 1).
    Input,
}

impl DecisionContextField {
    /// Return the wire JSON field name corresponding to this context field.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::State => "state",
            Self::Input => "input",
        }
    }
}

/// Configuration for the Jev-compatible Decision API client.
#[derive(Clone, PartialEq, Eq)]
pub struct DecisionApiConfig {
    /// Selected or inferred Decision API provider preset.
    pub provider: DecisionApiProvider,
    /// Fully resolved Decision API endpoint URL.
    pub endpoint_url: String,
    /// Optional API key or bearer token (redacted in `Debug` output).
    pub api_key: Option<String>,
    /// Model identifier sent in Decision API requests.
    pub model: String,
    /// Upstream HTTP request timeout in milliseconds (`100..=60000`).
    pub timeout_ms: u64,
    /// HTTP header name used to transmit `api_key`.
    pub auth_header: String,
    /// JSON property name carrying the context string (`"state"` or `"input"`).
    pub context_field: DecisionContextField,
}

impl fmt::Debug for DecisionApiConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecisionApiConfig")
            .field("provider", &self.provider)
            .field("endpoint_url", &self.endpoint_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("model", &self.model)
            .field("timeout_ms", &self.timeout_ms)
            .field("auth_header", &self.auth_header)
            .field("context_field", &self.context_field)
            .finish()
    }
}

struct ProviderPreset {
    default_base_url: Option<&'static str>,
    default_path: &'static str,
    default_model: &'static str,
    default_auth_header: &'static str,
    default_context_field: DecisionContextField,
}

impl DecisionApiProvider {
    const fn preset(self) -> ProviderPreset {
        match self {
            Self::Jev => ProviderPreset {
                default_base_url: Some("https://api.typesafe.ai"),
                default_path: "/v1/systemone",
                default_model: "jev-latest",
                default_auth_header: "Authorization",
                default_context_field: DecisionContextField::State,
            },
            Self::Microsoft => ProviderPreset {
                default_base_url: None,
                default_path: "/providers/microsoft/v1/systemone",
                default_model: "Decision-1.1",
                default_auth_header: "api-key",
                default_context_field: DecisionContextField::State,
            },
            Self::Gemini => ProviderPreset {
                default_base_url: Some("https://generativelanguage.googleapis.com"),
                default_path: "/v1beta/decisions",
                default_model: "gemini-decision-1",
                default_auth_header: "x-goog-api-key",
                default_context_field: DecisionContextField::Input,
            },
        }
    }
}

impl Config {
    /// Load configuration from process environment variables.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Load configuration from a custom lookup function (useful in deterministic tests).
    pub fn from_lookup<F>(lookup: F) -> Result<Self, ConfigError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let database_url = required_non_empty(&lookup, "DATABASE_URL")?;
        let host = optional_non_empty(&lookup, "HOST").unwrap_or_else(|| "0.0.0.0".to_string());
        let port = parse_or_default(&lookup, "PORT", 8080_u16)?;
        let jwt_issuer =
            optional_non_empty(&lookup, "JWT_ISSUER").unwrap_or_else(|| "kinet-api".to_string());
        let jwt_access_ttl_secs = parse_or_default(&lookup, "JWT_ACCESS_TTL_SECS", 900_u64)?;
        if jwt_access_ttl_secs == 0 || jwt_access_ttl_secs > 900 {
            return Err(ConfigError::InvalidValue {
                name: "JWT_ACCESS_TTL_SECS",
                reason: "must be between 1 and 900 seconds".to_string(),
            });
        }

        let refresh_ttl_days = parse_or_default(&lookup, "REFRESH_TTL_DAYS", 30_i64)?;
        if refresh_ttl_days < 1 {
            return Err(ConfigError::InvalidValue {
                name: "REFRESH_TTL_DAYS",
                reason: "must be at least 1 day".to_string(),
            });
        }

        let archive_after_days = parse_or_default(&lookup, "ARCHIVE_AFTER_DAYS", 90_i64)?;
        if archive_after_days < 1 {
            return Err(ConfigError::InvalidValue {
                name: "ARCHIVE_AFTER_DAYS",
                reason: "must be at least 1 day".to_string(),
            });
        }

        let cookie_secure = parse_or_default(&lookup, "COOKIE_SECURE", false)?;
        let cors_allowed_origins = parse_cors_origins(&lookup)?;
        let decision_api = parse_decision_api(&lookup)?;
        let storage = optional_non_empty(&lookup, "STORAGE_BUCKET").map(|bucket| StorageConfig {
            endpoint: optional_non_empty(&lookup, "STORAGE_ENDPOINT"),
            bucket,
            region: optional_non_empty(&lookup, "STORAGE_REGION")
                .unwrap_or_else(|| "us-east-1".to_string()),
            access_key_id: optional_non_empty(&lookup, "STORAGE_ACCESS_KEY_ID"),
            secret_access_key: optional_non_empty(&lookup, "STORAGE_SECRET_ACCESS_KEY"),
        });
        let attachment_part_bytes = ATTACHMENT_PART_BYTES;
        let attachment_max_bytes = parse_or_default(
            &lookup,
            "ATTACHMENT_MAX_BYTES",
            DEFAULT_ATTACHMENT_MAX_BYTES,
        )?;
        let max_allowed_attachment_bytes =
            attachment_part_bytes.saturating_mul(ATTACHMENT_MAX_PARTS);
        if attachment_max_bytes == 0 || attachment_max_bytes > max_allowed_attachment_bytes {
            return Err(ConfigError::InvalidValue {
                name: "ATTACHMENT_MAX_BYTES",
                reason: format!("must be between 1 and {max_allowed_attachment_bytes} bytes"),
            });
        }
        let attachment_upload_concurrency = parse_or_default(
            &lookup,
            "ATTACHMENT_UPLOAD_CONCURRENCY",
            DEFAULT_ATTACHMENT_UPLOAD_CONCURRENCY,
        )?;
        if !(1..=32).contains(&attachment_upload_concurrency) {
            return Err(ConfigError::InvalidValue {
                name: "ATTACHMENT_UPLOAD_CONCURRENCY",
                reason: "must be between 1 and 32".to_string(),
            });
        }

        Ok(Self {
            database_url,
            host,
            port,
            jwt_issuer,
            jwt_access_ttl_secs,
            refresh_ttl_days,
            jwt_private_key_pem: optional_non_empty(&lookup, "JWT_PRIVATE_KEY_PEM"),
            jwt_public_key_pem: optional_non_empty(&lookup, "JWT_PUBLIC_KEY_PEM"),
            jwt_secondary_public_key_pem: optional_non_empty(
                &lookup,
                "JWT_SECONDARY_PUBLIC_KEY_PEM",
            ),
            cookie_secure,
            archive_after_days,
            cors_allowed_origins,
            decision_api,
            storage,
            attachment_max_bytes,
            attachment_part_bytes,
            attachment_upload_concurrency,
        })
    }

    /// Construct a default configuration for tests using the supplied database URL.
    pub fn for_test(database_url: impl Into<String>) -> Self {
        Self {
            database_url: database_url.into(),
            host: "127.0.0.1".to_string(),
            port: 0,
            jwt_issuer: "kinet-api".to_string(),
            jwt_access_ttl_secs: 900,
            refresh_ttl_days: 30,
            jwt_private_key_pem: None,
            jwt_public_key_pem: None,
            jwt_secondary_public_key_pem: None,
            cookie_secure: false,
            archive_after_days: 90,
            cors_allowed_origins: Vec::new(),
            decision_api: None,
            storage: None,
            attachment_max_bytes: DEFAULT_ATTACHMENT_MAX_BYTES,
            attachment_part_bytes: ATTACHMENT_PART_BYTES,
            attachment_upload_concurrency: DEFAULT_ATTACHMENT_UPLOAD_CONCURRENCY,
        }
    }
}

fn required_non_empty<F>(lookup: &F, name: &'static str) -> Result<String, ConfigError>
where
    F: Fn(&str) -> Option<String>,
{
    optional_non_empty(lookup, name).ok_or(ConfigError::MissingEnv(name))
}

fn optional_non_empty<F>(lookup: &F, name: &str) -> Option<String>
where
    F: Fn(&str) -> Option<String>,
{
    lookup(name).and_then(|val| {
        let trimmed = val.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

fn parse_or_default<F, T>(lookup: &F, name: &'static str, default: T) -> Result<T, ConfigError>
where
    F: Fn(&str) -> Option<String>,
    T: FromStr,
    T::Err: std::fmt::Display,
{
    match optional_non_empty(lookup, name) {
        Some(raw) => raw.parse::<T>().map_err(|err| ConfigError::InvalidValue {
            name,
            reason: err.to_string(),
        }),
        None => Ok(default),
    }
}

fn parse_cors_origins<F>(lookup: &F) -> Result<Vec<String>, ConfigError>
where
    F: Fn(&str) -> Option<String>,
{
    let Some(raw) = optional_non_empty(lookup, "CORS_ALLOWED_ORIGINS") else {
        return Ok(Vec::new());
    };

    let mut origins = Vec::new();
    for entry in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if entry == "*" {
            return Err(ConfigError::InvalidValue {
                name: "CORS_ALLOWED_ORIGINS",
                reason: "wildcard '*' is not permitted when CORS credentials are enabled"
                    .to_string(),
            });
        }
        entry
            .parse::<HeaderValue>()
            .map_err(|err| ConfigError::InvalidValue {
                name: "CORS_ALLOWED_ORIGINS",
                reason: format!("invalid origin header value '{entry}': {err}"),
            })?;
        origins.push(entry.to_string());
    }

    Ok(origins)
}

fn parse_decision_api<F>(lookup: &F) -> Result<Option<DecisionApiConfig>, ConfigError>
where
    F: Fn(&str) -> Option<String>,
{
    let provider_raw = optional_non_empty(lookup, "DECISION_API_PROVIDER");
    let base_url_raw = optional_non_empty(lookup, "DECISION_API_BASE_URL");
    if provider_raw.is_none() && base_url_raw.is_none() {
        return Ok(None);
    }

    let explicit_model = optional_non_empty(lookup, "DECISION_API_MODEL");
    let provider = match provider_raw.as_deref() {
        Some(raw) => parse_decision_provider(raw)?,
        None => infer_decision_provider(
            base_url_raw.as_deref().unwrap_or_default(),
            explicit_model.as_deref(),
        ),
    };
    let preset = provider.preset();

    let base_url = match base_url_raw {
        Some(url) => url,
        None => preset
            .default_base_url
            .map(str::to_string)
            .ok_or(ConfigError::MissingEnv("DECISION_API_BASE_URL"))?,
    };
    let rest = base_url
        .strip_prefix("https://")
        .or_else(|| base_url.strip_prefix("http://"));
    if rest.is_none_or(|r| {
        let before_query = r.split('?').next().unwrap_or(r);
        before_query.trim_matches('/').is_empty()
    }) {
        return Err(ConfigError::InvalidValue {
            name: "DECISION_API_BASE_URL",
            reason: "must start with http:// or https://".to_string(),
        });
    }

    let explicit_path = optional_non_empty(lookup, "DECISION_API_PATH");
    let endpoint_url =
        resolve_endpoint_url(&base_url, explicit_path.as_deref(), preset.default_path);

    let api_key = optional_non_empty(lookup, "DECISION_API_KEY");
    let model = explicit_model.unwrap_or_else(|| preset.default_model.to_string());
    let timeout_ms = parse_or_default(lookup, "DECISION_API_TIMEOUT_MS", 5000_u64)?;
    if !(100..=60000).contains(&timeout_ms) {
        return Err(ConfigError::InvalidValue {
            name: "DECISION_API_TIMEOUT_MS",
            reason: "must be between 100 and 60000 milliseconds".to_string(),
        });
    }

    let auth_header = optional_non_empty(lookup, "DECISION_API_AUTH_HEADER")
        .unwrap_or_else(|| preset.default_auth_header.to_string());
    auth_header
        .parse::<HeaderName>()
        .map_err(|err| ConfigError::InvalidValue {
            name: "DECISION_API_AUTH_HEADER",
            reason: format!("invalid HTTP header name '{auth_header}': {err}"),
        })?;

    let context_field = match optional_non_empty(lookup, "DECISION_API_CONTEXT_FIELD") {
        Some(raw) => parse_decision_context_field(&raw)?,
        None => preset.default_context_field,
    };

    Ok(Some(DecisionApiConfig {
        provider,
        endpoint_url,
        api_key,
        model,
        timeout_ms,
        auth_header,
        context_field,
    }))
}

fn resolve_endpoint_url(base_url: &str, explicit_path: Option<&str>, default_path: &str) -> String {
    let (base_part, query_part) = match base_url.find('?') {
        Some(idx) => (&base_url[..idx], Some(&base_url[idx..])),
        None => (base_url, None),
    };
    let trimmed_base = base_part.trim_end_matches('/');

    let resolved_path = match explicit_path {
        Some(path) => {
            let trimmed_path = path.trim_start_matches('/');
            if trimmed_path.is_empty() {
                trimmed_base.to_string()
            } else {
                format!("{trimmed_base}/{trimmed_path}")
            }
        }
        None => {
            if trimmed_base.ends_with("/systemone") || trimmed_base.ends_with("/decisions") {
                trimmed_base.to_string()
            } else {
                format!("{trimmed_base}{default_path}")
            }
        }
    };

    match query_part {
        Some(query) => {
            if resolved_path.contains('?') {
                let suffix = query.trim_start_matches('?');
                if suffix.is_empty() {
                    resolved_path
                } else {
                    format!("{resolved_path}&{suffix}")
                }
            } else {
                format!("{resolved_path}{query}")
            }
        }
        None => resolved_path,
    }
}

fn parse_decision_provider(raw: &str) -> Result<DecisionApiProvider, ConfigError> {
    match raw.to_ascii_lowercase().as_str() {
        "jev" => Ok(DecisionApiProvider::Jev),
        "microsoft" => Ok(DecisionApiProvider::Microsoft),
        "gemini" => Ok(DecisionApiProvider::Gemini),
        _ => Err(ConfigError::InvalidValue {
            name: "DECISION_API_PROVIDER",
            reason: format!("unsupported provider '{raw}' (expected jev, microsoft, or gemini)"),
        }),
    }
}

fn infer_decision_provider(base_url: &str, model: Option<&str>) -> DecisionApiProvider {
    let base_part = base_url.split('?').next().unwrap_or(base_url);
    let url_lower = base_part.to_ascii_lowercase();
    let model_is_gemini = model.is_some_and(|m| m.to_ascii_lowercase().starts_with("gemini-"));

    if url_lower.contains("generativelanguage.googleapis.com") || model_is_gemini {
        DecisionApiProvider::Gemini
    } else if url_lower.contains("/providers/microsoft/")
        || url_lower.contains("services.ai.azure.com")
        || url_lower.contains("cognitiveservices.azure.com")
    {
        DecisionApiProvider::Microsoft
    } else {
        DecisionApiProvider::Jev
    }
}

fn parse_decision_context_field(raw: &str) -> Result<DecisionContextField, ConfigError> {
    match raw.to_ascii_lowercase().as_str() {
        "state" => Ok(DecisionContextField::State),
        "input" => Ok(DecisionContextField::Input),
        _ => Err(ConfigError::InvalidValue {
            name: "DECISION_API_CONTEXT_FIELD",
            reason: format!("unsupported context field '{raw}' (expected state or input)"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn lookup_from(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let mut map: HashMap<String, String> = HashMap::new();
        map.insert(
            "DATABASE_URL".to_string(),
            "postgres://kinet:kinet@localhost:5432/kinet".to_string(),
        );
        for (k, v) in pairs {
            map.insert((*k).to_string(), (*v).to_string());
        }
        move |key: &str| map.get(key).cloned()
    }

    #[test]
    fn decision_api_disabled_when_env_unset() {
        let cfg = Config::from_lookup(lookup_from(&[])).expect("config should load");
        assert!(cfg.decision_api.is_none());

        let test_cfg = Config::for_test("postgres://localhost/test");
        assert!(test_cfg.decision_api.is_none());
    }

    #[test]
    fn decision_api_provider_presets_resolve_defaults() {
        let jev = Config::from_lookup(lookup_from(&[("DECISION_API_PROVIDER", "jev")]))
            .expect("jev preset should load")
            .decision_api
            .expect("decision_api should be enabled");
        assert_eq!(jev.provider, DecisionApiProvider::Jev);
        assert_eq!(jev.endpoint_url, "https://api.typesafe.ai/v1/systemone");
        assert_eq!(jev.model, "jev-latest");
        assert_eq!(jev.auth_header, "Authorization");
        assert_eq!(jev.context_field, DecisionContextField::State);
        assert_eq!(jev.timeout_ms, 5000);
        assert!(jev.api_key.is_none());

        let gemini = Config::from_lookup(lookup_from(&[("DECISION_API_PROVIDER", "GeMiNi")]))
            .expect("gemini preset should load")
            .decision_api
            .expect("decision_api should be enabled");
        assert_eq!(gemini.provider, DecisionApiProvider::Gemini);
        assert_eq!(
            gemini.endpoint_url,
            "https://generativelanguage.googleapis.com/v1beta/decisions"
        );
        assert_eq!(gemini.model, "gemini-decision-1");
        assert_eq!(gemini.auth_header, "x-goog-api-key");
        assert_eq!(gemini.context_field, DecisionContextField::Input);
        assert_eq!(gemini.timeout_ms, 5000);

        let ms_err = Config::from_lookup(lookup_from(&[("DECISION_API_PROVIDER", "microsoft")]))
            .expect_err("microsoft without base url must fail");
        assert!(matches!(
            ms_err,
            ConfigError::MissingEnv("DECISION_API_BASE_URL")
        ));

        let ms = Config::from_lookup(lookup_from(&[
            ("DECISION_API_PROVIDER", "microsoft"),
            ("DECISION_API_BASE_URL", "https://my.services.ai.azure.com"),
        ]))
        .expect("microsoft preset with base url should load")
        .decision_api
        .expect("decision_api should be enabled");
        assert_eq!(ms.provider, DecisionApiProvider::Microsoft);
        assert_eq!(
            ms.endpoint_url,
            "https://my.services.ai.azure.com/providers/microsoft/v1/systemone"
        );
        assert_eq!(ms.model, "Decision-1.1");
        assert_eq!(ms.auth_header, "api-key");
        assert_eq!(ms.context_field, DecisionContextField::State);
    }

    #[test]
    fn decision_api_infers_provider_from_url_and_preserves_full_endpoint() {
        let gemini = Config::from_lookup(lookup_from(&[(
            "DECISION_API_BASE_URL",
            "https://generativelanguage.googleapis.com/v1beta/decisions",
        )]))
        .expect("gemini inference should succeed")
        .decision_api
        .expect("decision_api should be enabled");
        assert_eq!(gemini.provider, DecisionApiProvider::Gemini);
        assert_eq!(
            gemini.endpoint_url,
            "https://generativelanguage.googleapis.com/v1beta/decisions"
        );

        let ms = Config::from_lookup(lookup_from(&[(
            "DECISION_API_BASE_URL",
            "https://foo.services.ai.azure.com/providers/microsoft/v1/systemone/",
        )]))
        .expect("microsoft inference should succeed")
        .decision_api
        .expect("decision_api should be enabled");
        assert_eq!(ms.provider, DecisionApiProvider::Microsoft);
        assert_eq!(
            ms.endpoint_url,
            "https://foo.services.ai.azure.com/providers/microsoft/v1/systemone"
        );

        let jev_local = Config::from_lookup(lookup_from(&[(
            "DECISION_API_BASE_URL",
            "http://127.0.0.1:9999",
        )]))
        .expect("local jev inference should succeed")
        .decision_api
        .expect("decision_api should be enabled");
        assert_eq!(jev_local.provider, DecisionApiProvider::Jev);
        assert_eq!(jev_local.endpoint_url, "http://127.0.0.1:9999/v1/systemone");

        let gemini_by_model = Config::from_lookup(lookup_from(&[
            ("DECISION_API_BASE_URL", "http://127.0.0.1:9999"),
            ("DECISION_API_MODEL", "gemini-decision-1-exp"),
        ]))
        .expect("gemini inference by model should succeed")
        .decision_api
        .expect("decision_api should be enabled");
        assert_eq!(gemini_by_model.provider, DecisionApiProvider::Gemini);
        assert_eq!(
            gemini_by_model.endpoint_url,
            "http://127.0.0.1:9999/v1beta/decisions"
        );
    }

    #[test]
    fn decision_api_supports_explicit_overrides_and_validates_bounds() {
        let cfg = Config::from_lookup(lookup_from(&[
            ("DECISION_API_PROVIDER", "jev"),
            ("DECISION_API_BASE_URL", "https://gateway.example.com/"),
            ("DECISION_API_PATH", "/custom/eval"),
            ("DECISION_API_KEY", "secret-token"),
            ("DECISION_API_MODEL", "custom-model"),
            ("DECISION_API_TIMEOUT_MS", "12500"),
            ("DECISION_API_AUTH_HEADER", "X-Custom-Key"),
            ("DECISION_API_CONTEXT_FIELD", "input"),
        ]))
        .expect("overrides should load")
        .decision_api
        .expect("decision_api should be enabled");
        assert_eq!(cfg.provider, DecisionApiProvider::Jev);
        assert_eq!(cfg.endpoint_url, "https://gateway.example.com/custom/eval");
        assert_eq!(cfg.api_key.as_deref(), Some("secret-token"));
        assert_eq!(cfg.model, "custom-model");
        assert_eq!(cfg.timeout_ms, 12500);
        assert_eq!(cfg.auth_header, "X-Custom-Key");
        assert_eq!(cfg.context_field, DecisionContextField::Input);
        assert_eq!(cfg.context_field.as_str(), "input");
        assert_eq!(DecisionContextField::State.as_str(), "state");

        // Invalid base URL (missing http:// or https://)
        let bad_url = Config::from_lookup(lookup_from(&[("DECISION_API_BASE_URL", "ftp://host")]))
            .expect_err("non-http url should fail");
        assert!(matches!(
            bad_url,
            ConfigError::InvalidValue {
                name: "DECISION_API_BASE_URL",
                ..
            }
        ));

        // Invalid provider
        let bad_provider = Config::from_lookup(lookup_from(&[("DECISION_API_PROVIDER", "openai")]))
            .expect_err("unknown provider should fail");
        assert!(matches!(
            bad_provider,
            ConfigError::InvalidValue {
                name: "DECISION_API_PROVIDER",
                ..
            }
        ));

        // Invalid context field
        let bad_ctx = Config::from_lookup(lookup_from(&[
            ("DECISION_API_PROVIDER", "jev"),
            ("DECISION_API_CONTEXT_FIELD", "prompt"),
        ]))
        .expect_err("unknown context field should fail");
        assert!(matches!(
            bad_ctx,
            ConfigError::InvalidValue {
                name: "DECISION_API_CONTEXT_FIELD",
                ..
            }
        ));

        // Invalid auth header name
        let bad_header = Config::from_lookup(lookup_from(&[
            ("DECISION_API_PROVIDER", "jev"),
            ("DECISION_API_AUTH_HEADER", "bad header\nname"),
        ]))
        .expect_err("invalid header name should fail");
        assert!(matches!(
            bad_header,
            ConfigError::InvalidValue {
                name: "DECISION_API_AUTH_HEADER",
                ..
            }
        ));

        // Timeout below 100ms
        let low_timeout = Config::from_lookup(lookup_from(&[
            ("DECISION_API_PROVIDER", "jev"),
            ("DECISION_API_TIMEOUT_MS", "99"),
        ]))
        .expect_err("timeout < 100ms should fail");
        assert!(matches!(
            low_timeout,
            ConfigError::InvalidValue {
                name: "DECISION_API_TIMEOUT_MS",
                ..
            }
        ));

        // Timeout above 60000ms
        let high_timeout = Config::from_lookup(lookup_from(&[
            ("DECISION_API_PROVIDER", "jev"),
            ("DECISION_API_TIMEOUT_MS", "60001"),
        ]))
        .expect_err("timeout > 60000ms should fail");
        assert!(matches!(
            high_timeout,
            ConfigError::InvalidValue {
                name: "DECISION_API_TIMEOUT_MS",
                ..
            }
        ));
    }

    #[test]
    fn storage_config_loads_from_env_and_redacts_secret() {
        let disabled = Config::from_lookup(lookup_from(&[])).expect("config should load");
        assert!(disabled.storage.is_none());
        assert_eq!(DEFAULT_ATTACHMENT_MAX_BYTES, 1_073_741_824);
        assert_eq!(disabled.attachment_max_bytes, DEFAULT_ATTACHMENT_MAX_BYTES);
        assert_eq!(disabled.attachment_part_bytes, 5 * 1024 * 1024);
        assert_eq!(disabled.attachment_upload_concurrency, 4);

        let cfg = Config::from_lookup(lookup_from(&[
            ("STORAGE_BUCKET", "kinet-attachments"),
            ("STORAGE_ENDPOINT", "http://minio:9000"),
            ("STORAGE_SECRET_ACCESS_KEY", "very-secret"),
            ("ATTACHMENT_MAX_BYTES", "1024"),
            ("ATTACHMENT_UPLOAD_CONCURRENCY", "8"),
        ]))
        .expect("storage config should load");
        let storage = cfg.storage.expect("storage should be enabled");
        assert_eq!(storage.bucket, "kinet-attachments");
        assert_eq!(storage.endpoint.as_deref(), Some("http://minio:9000"));
        assert_eq!(storage.region, "us-east-1");
        assert_eq!(cfg.attachment_max_bytes, 1024);
        assert_eq!(cfg.attachment_upload_concurrency, 8);
        assert!(!format!("{storage:?}").contains("very-secret"));

        let zero = Config::from_lookup(lookup_from(&[("ATTACHMENT_MAX_BYTES", "0")]))
            .expect_err("zero max bytes should fail");
        assert!(matches!(
            zero,
            ConfigError::InvalidValue {
                name: "ATTACHMENT_MAX_BYTES",
                ..
            }
        ));

        let too_large = Config::from_lookup(lookup_from(&[(
            "ATTACHMENT_MAX_BYTES",
            &(ATTACHMENT_PART_BYTES * 10_000 + 1).to_string(),
        )]))
        .expect_err("max bytes above part_bytes * 10_000 should fail");
        assert!(matches!(
            too_large,
            ConfigError::InvalidValue {
                name: "ATTACHMENT_MAX_BYTES",
                ..
            }
        ));

        for invalid_concurrency in ["0", "33"] {
            let err = Config::from_lookup(lookup_from(&[(
                "ATTACHMENT_UPLOAD_CONCURRENCY",
                invalid_concurrency,
            )]))
            .expect_err("out-of-range upload concurrency should fail");
            assert!(matches!(
                err,
                ConfigError::InvalidValue {
                    name: "ATTACHMENT_UPLOAD_CONCURRENCY",
                    ..
                }
            ));
        }
    }

    #[test]
    fn decision_api_debug_redacts_api_key() {
        let cfg = Config::from_lookup(lookup_from(&[
            ("DECISION_API_PROVIDER", "jev"),
            ("DECISION_API_KEY", "super-secret-api-key-12345"),
        ]))
        .expect("config should load")
        .decision_api
        .expect("decision_api should be enabled");

        let formatted = format!("{cfg:?}");
        assert!(
            !formatted.contains("super-secret-api-key-12345"),
            "Debug output must not leak api_key: {formatted}"
        );
        assert!(
            formatted.contains("[REDACTED]"),
            "Debug output must contain [REDACTED]: {formatted}"
        );
    }

    #[test]
    fn decision_api_resolves_endpoint_path_before_query_string() {
        let ms = Config::from_lookup(lookup_from(&[(
            "DECISION_API_BASE_URL",
            "https://my.services.ai.azure.com?api-version=2026-01-01",
        )]))
        .expect("microsoft base url with query string should load")
        .decision_api
        .expect("decision_api should be enabled");
        assert_eq!(ms.provider, DecisionApiProvider::Microsoft);
        assert_eq!(
            ms.endpoint_url,
            "https://my.services.ai.azure.com/providers/microsoft/v1/systemone?api-version=2026-01-01"
        );

        let ms_trailing_slash = Config::from_lookup(lookup_from(&[(
            "DECISION_API_BASE_URL",
            "https://my.services.ai.azure.com/?api-version=2026-01-01",
        )]))
        .expect("microsoft base url with trailing slash and query string should load")
        .decision_api
        .expect("decision_api should be enabled");
        assert_eq!(
            ms_trailing_slash.endpoint_url,
            "https://my.services.ai.azure.com/providers/microsoft/v1/systemone?api-version=2026-01-01"
        );

        let ms_full = Config::from_lookup(lookup_from(&[(
            "DECISION_API_BASE_URL",
            "https://my.services.ai.azure.com/providers/microsoft/v1/systemone?api-version=2026-01-01",
        )]))
        .expect("full microsoft url with query string should preserve verbatim")
        .decision_api
        .expect("decision_api should be enabled");
        assert_eq!(
            ms_full.endpoint_url,
            "https://my.services.ai.azure.com/providers/microsoft/v1/systemone?api-version=2026-01-01"
        );

        let gemini_full = Config::from_lookup(lookup_from(&[(
            "DECISION_API_BASE_URL",
            "https://generativelanguage.googleapis.com/v1beta/decisions?alt=json",
        )]))
        .expect("full gemini url with query string should preserve verbatim")
        .decision_api
        .expect("decision_api should be enabled");
        assert_eq!(gemini_full.provider, DecisionApiProvider::Gemini);
        assert_eq!(
            gemini_full.endpoint_url,
            "https://generativelanguage.googleapis.com/v1beta/decisions?alt=json"
        );

        let custom_path = Config::from_lookup(lookup_from(&[
            ("DECISION_API_PROVIDER", "jev"),
            (
                "DECISION_API_BASE_URL",
                "https://gateway.example.com?api-version=2026-01-01",
            ),
            ("DECISION_API_PATH", "/custom/eval"),
        ]))
        .expect("explicit path with query string should insert path before query")
        .decision_api
        .expect("decision_api should be enabled");
        assert_eq!(
            custom_path.endpoint_url,
            "https://gateway.example.com/custom/eval?api-version=2026-01-01"
        );
    }
}
