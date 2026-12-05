use std::str::FromStr;

use axum::http::HeaderValue;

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
