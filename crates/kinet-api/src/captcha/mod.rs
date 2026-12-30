//! Platform-scoped CAPTCHA settings, secret encryption/rotation, env overrides, and verification contract.

pub mod routes;
pub mod verify;

/// Build the router containing the platform CAPTCHA administration endpoints.
pub fn router() -> axum::Router<crate::AppState> {
    routes::router()
}

use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::config::CaptchaEnvOverrides;
use crate::crypto::SecretCipher;
use crate::error::ApiError;
use crate::notifications::smtp::{BoxFuture, PatchField};

/// Fixed singleton primary key for the `captcha_settings` configuration row.
pub const CAPTCHA_SETTINGS_SINGLETON_ID: Uuid = Uuid::from_u128(1);

/// Default minimum score threshold for score-based Google Cloud reCAPTCHA Enterprise.
pub const DEFAULT_RECAPTCHA_MIN_SCORE: f64 = 0.5;

/// Maximum accepted CAPTCHA response token length in bytes.
pub const MAX_CAPTCHA_TOKEN_BYTES: usize = 16_384;

const MAX_SITE_KEY_CHARS: usize = 512;
const MAX_SECRET_KEY_CHARS: usize = 4_096;
const MAX_PROJECT_ID_CHARS: usize = 256;

/// Supported CAPTCHA providers protecting self-service sign-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaptchaProvider {
    /// CAPTCHA verification is disabled.
    None,
    /// Cloudflare Turnstile (`siteverify`).
    Turnstile,
    /// hCaptcha (`siteverify`).
    Hcaptcha,
    /// Google Cloud reCAPTCHA Enterprise (`CreateAssessment`).
    RecaptchaEnterprise,
}

impl CaptchaProvider {
    /// Parse a provider identifier string (case-insensitive after trimming).
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Self::None),
            "turnstile" => Ok(Self::Turnstile),
            "hcaptcha" => Ok(Self::Hcaptcha),
            "recaptcha_enterprise" => Ok(Self::RecaptchaEnterprise),
            other => Err(ApiError::Validation(format!(
                "invalid captcha provider '{other}' (expected none, turnstile, hcaptcha, or recaptcha_enterprise)"
            ))),
        }
    }

    /// Return the snake_case database and wire representation of this provider.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Turnstile => "turnstile",
            Self::Hcaptcha => "hcaptcha",
            Self::RecaptchaEnterprise => "recaptcha_enterprise",
        }
    }

    /// Return `true` when CAPTCHA verification is enabled.
    pub const fn is_enabled(&self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Widget and verification mode used when [`CaptchaProvider::RecaptchaEnterprise`] is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecaptchaMode {
    /// Visible checkbox challenge widget.
    Checkbox,
    /// Invisible score-based assessment executed on form submission.
    Score,
}

impl RecaptchaMode {
    /// Parse a reCAPTCHA Enterprise mode string (case-insensitive after trimming).
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "checkbox" => Ok(Self::Checkbox),
            "score" => Ok(Self::Score),
            other => Err(ApiError::Validation(format!(
                "invalid recaptcha_mode '{other}' (expected checkbox or score)"
            ))),
        }
    }

    /// Return the snake_case database and wire representation of this mode.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Checkbox => "checkbox",
            Self::Score => "score",
        }
    }
}

/// Non-secret public CAPTCHA configuration embedded in `GET /api/v1/auth/login-options`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct PublicCaptchaConfig {
    /// Active CAPTCHA provider (`turnstile`, `hcaptcha`, or `recaptcha_enterprise`).
    pub provider: CaptchaProvider,
    /// Public site key passed to the browser CAPTCHA widget.
    pub site_key: String,
    /// Widget mode when `provider` is `recaptcha_enterprise`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recaptcha_mode: Option<RecaptchaMode>,
}

/// Platform CAPTCHA configuration returned to super administrators (secret key is never exposed).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CaptchaSettingsResponse {
    /// Active CAPTCHA provider (`none` disables CAPTCHA verification).
    pub provider: CaptchaProvider,
    /// Public site key configured for the provider, if any.
    pub site_key: Option<String>,
    /// Whether an encrypted secret/API key is currently stored (plaintext is never returned).
    pub secret_key_set: bool,
    /// Google Cloud project ID used by reCAPTCHA Enterprise, if any.
    pub project_id: Option<String>,
    /// Widget and verification mode for reCAPTCHA Enterprise (`checkbox` or `score`).
    pub recaptcha_mode: RecaptchaMode,
    /// Minimum accepted score (`0.0..=1.0`) when `recaptcha_mode` is `score`.
    pub min_score: f64,
    /// Timestamp when the singleton CAPTCHA settings row was last updated.
    pub updated_at: DateTime<Utc>,
}

/// Partial `PATCH` request body for updating the singleton CAPTCHA settings.
#[derive(Clone, Default, Deserialize, ToSchema)]
pub struct UpdateCaptchaSettingsRequest {
    /// Optional new CAPTCHA provider.
    #[serde(default)]
    pub provider: Option<CaptchaProvider>,
    /// Optional public site key (`null` or blank string clears it).
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub site_key: PatchField<String>,
    /// Write-only secret/API key (omitted or `""` preserves existing; `null` clears it).
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub secret_key: PatchField<String>,
    /// Optional Google Cloud project ID for reCAPTCHA Enterprise (`null` or blank string clears it).
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub project_id: PatchField<String>,
    /// Optional reCAPTCHA Enterprise mode (`checkbox` or `score`).
    #[serde(default)]
    pub recaptcha_mode: Option<RecaptchaMode>,
    /// Optional minimum score threshold (`0.0..=1.0`) for score-based reCAPTCHA Enterprise.
    #[serde(default)]
    pub min_score: Option<f64>,
}

impl fmt::Debug for UpdateCaptchaSettingsRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let secret_state = match &self.secret_key {
            PatchField::Missing => "Missing",
            PatchField::Null => "Null",
            PatchField::Value(_) => "[REDACTED]",
        };
        f.debug_struct("UpdateCaptchaSettingsRequest")
            .field("provider", &self.provider)
            .field("site_key", &self.site_key)
            .field("secret_key", &secret_state)
            .field("project_id", &self.project_id)
            .field("recaptcha_mode", &self.recaptcha_mode)
            .field("min_score", &self.min_score)
            .finish()
    }
}

/// Decrypted, validated CAPTCHA configuration ready for server-side token verification.
#[derive(Clone, PartialEq)]
pub struct ResolvedCaptchaConfig {
    /// Active CAPTCHA provider (guaranteed not `None`).
    pub provider: CaptchaProvider,
    /// Public site key.
    pub site_key: String,
    /// Decrypted provider secret key or Google Cloud API key (redacted in `Debug` output).
    pub secret_key: String,
    /// Google Cloud project ID (present when `provider == CaptchaProvider::RecaptchaEnterprise`).
    pub project_id: Option<String>,
    /// reCAPTCHA Enterprise verification mode.
    pub recaptcha_mode: RecaptchaMode,
    /// Minimum score threshold for score-based reCAPTCHA Enterprise.
    pub min_score: f64,
}

impl fmt::Debug for ResolvedCaptchaConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedCaptchaConfig")
            .field("provider", &self.provider)
            .field("site_key", &self.site_key)
            .field("secret_key", &"[REDACTED]")
            .field("project_id", &self.project_id)
            .field("recaptcha_mode", &self.recaptcha_mode)
            .field("min_score", &self.min_score)
            .finish()
    }
}

/// Outcome of loading and decrypting the active CAPTCHA configuration from PostgreSQL.
#[derive(Debug, Clone, PartialEq)]
pub enum CaptchaResolveState {
    /// CAPTCHA verification is disabled (`provider = 'none'`).
    Disabled,
    /// A CAPTCHA provider is enabled, but required fields in the database row are missing or invalid.
    Misconfigured,
    /// A CAPTCHA provider is enabled, but the stored secret ciphertext could not be decrypted.
    Undecryptable,
    /// A CAPTCHA provider is enabled and ready to verify sign-up tokens.
    Ready(ResolvedCaptchaConfig),
}

/// Failure category returned when verifying a CAPTCHA token with an upstream provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptchaVerifyError {
    /// The token was invalid, expired, mismatched, or below the configured score threshold.
    Rejected,
    /// The upstream provider returned a non-2xx HTTP status or malformed response payload.
    UpstreamError,
    /// The upstream verification request timed out or encountered a transport/network failure.
    Timeout,
}

impl fmt::Display for CaptchaVerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected => f.write_str("CAPTCHA token rejected"),
            Self::UpstreamError => f.write_str("CAPTCHA provider returned an upstream error"),
            Self::Timeout => f.write_str("CAPTCHA provider verification timed out"),
        }
    }
}

impl std::error::Error for CaptchaVerifyError {}

/// Abstraction over server-side CAPTCHA verification for production HTTP calls and tests.
pub trait CaptchaVerifier: Send + Sync {
    /// Verify `token` against the configured provider, forwarding optional visitor `client_ip`.
    fn verify<'a>(
        &'a self,
        config: &'a ResolvedCaptchaConfig,
        token: &'a str,
        client_ip: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), CaptchaVerifyError>>;
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct CaptchaSettingsRow {
    provider: String,
    site_key: Option<String>,
    secret_key_ciphertext: Option<String>,
    project_id: Option<String>,
    recaptcha_mode: String,
    min_score: f64,
    updated_at: DateTime<Utc>,
}

impl CaptchaSettingsRow {
    fn into_response(self) -> Result<CaptchaSettingsResponse, ApiError> {
        Ok(CaptchaSettingsResponse {
            provider: CaptchaProvider::parse(&self.provider)?,
            site_key: self.site_key,
            secret_key_set: self.secret_key_ciphertext.is_some(),
            project_id: self.project_id,
            recaptcha_mode: RecaptchaMode::parse(&self.recaptcha_mode)?,
            min_score: self.min_score,
            updated_at: self.updated_at,
        })
    }

    fn existing_state(&self) -> ExistingCaptchaState {
        ExistingCaptchaState {
            provider: self.provider.clone(),
            site_key: self.site_key.clone(),
            secret_key_ciphertext: self.secret_key_ciphertext.clone(),
            project_id: self.project_id.clone(),
            recaptcha_mode: self.recaptcha_mode.clone(),
            min_score: self.min_score,
        }
    }
}

/// Fetch the current singleton CAPTCHA settings without exposing any stored secret key.
pub async fn get_captcha_settings(pool: &PgPool) -> Result<CaptchaSettingsResponse, ApiError> {
    let row = sqlx::query_as::<_, CaptchaSettingsRow>(
        "SELECT provider, site_key, secret_key_ciphertext, project_id,
                recaptcha_mode, min_score, updated_at
         FROM captcha_settings
         WHERE id = $1",
    )
    .bind(CAPTCHA_SETTINGS_SINGLETON_ID)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| {
        ApiError::Internal(anyhow::anyhow!("captcha_settings singleton row is missing"))
    })?;

    row.into_response()
}

/// Fetch non-secret public CAPTCHA configuration for `GET /api/v1/auth/login-options`.
///
/// Returns `Ok(None)` when CAPTCHA is disabled (`provider = 'none'`) or lacks a public `site_key`.
pub async fn get_public_captcha_config(
    pool: &PgPool,
) -> Result<Option<PublicCaptchaConfig>, ApiError> {
    let row = sqlx::query_as::<_, CaptchaSettingsRow>(
        "SELECT provider, site_key, secret_key_ciphertext, project_id,
                recaptcha_mode, min_score, updated_at
         FROM captcha_settings
         WHERE id = $1",
    )
    .bind(CAPTCHA_SETTINGS_SINGLETON_ID)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| {
        ApiError::Internal(anyhow::anyhow!("captcha_settings singleton row is missing"))
    })?;

    let provider = CaptchaProvider::parse(&row.provider)?;
    if !provider.is_enabled() {
        return Ok(None);
    }
    let Some(site_key) = non_empty_trimmed(row.site_key.as_deref()) else {
        return Ok(None);
    };
    let recaptcha_mode = match provider {
        CaptchaProvider::RecaptchaEnterprise => Some(RecaptchaMode::parse(&row.recaptcha_mode)?),
        _ => None,
    };

    Ok(Some(PublicCaptchaConfig {
        provider,
        site_key,
        recaptcha_mode,
    }))
}

enum UpdateCaptchaError {
    Validation {
        api_error: ApiError,
        fields: Vec<&'static str>,
    },
    Other(ApiError),
}

async fn apply_captcha_update_inner(
    pool: &PgPool,
    cipher: &SecretCipher,
    req: UpdateCaptchaSettingsRequest,
    updated_by: Option<Uuid>,
) -> Result<CaptchaSettingsResponse, UpdateCaptchaError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| UpdateCaptchaError::Other(err.into()))?;

    let existing_row = sqlx::query_as::<_, CaptchaSettingsRow>(
        "SELECT provider, site_key, secret_key_ciphertext, project_id,
                recaptcha_mode, min_score, updated_at
         FROM captcha_settings
         WHERE id = $1
         FOR UPDATE",
    )
    .bind(CAPTCHA_SETTINGS_SINGLETON_ID)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|err| UpdateCaptchaError::Other(err.into()))?
    .ok_or_else(|| {
        UpdateCaptchaError::Other(ApiError::Internal(anyhow::anyhow!(
            "captcha_settings singleton row is missing"
        )))
    })?;

    let existing_state = existing_row.existing_state();
    let merged = merge_and_validate_captcha(&existing_state, req)
        .map_err(|(api_error, fields)| UpdateCaptchaError::Validation { api_error, fields })?;

    let next_secret_ciphertext = match merged.secret_key_update {
        SecretKeyUpdate::Keep => existing_row.secret_key_ciphertext,
        SecretKeyUpdate::Clear => None,
        SecretKeyUpdate::Set(plaintext) => Some(cipher.encrypt(&plaintext).map_err(|err| {
            UpdateCaptchaError::Other(ApiError::Internal(anyhow::Error::new(err)))
        })?),
    };

    let updated = sqlx::query_as::<_, CaptchaSettingsRow>(
        "UPDATE captcha_settings
         SET provider = $2,
             site_key = $3,
             secret_key_ciphertext = $4,
             project_id = $5,
             recaptcha_mode = $6,
             min_score = $7,
             updated_by = $8,
             updated_at = NOW()
         WHERE id = $1
         RETURNING provider, site_key, secret_key_ciphertext, project_id,
                   recaptcha_mode, min_score, updated_at",
    )
    .bind(CAPTCHA_SETTINGS_SINGLETON_ID)
    .bind(merged.provider.as_str())
    .bind(merged.site_key)
    .bind(next_secret_ciphertext)
    .bind(merged.project_id)
    .bind(merged.recaptcha_mode.as_str())
    .bind(merged.min_score)
    .bind(updated_by)
    .fetch_one(&mut *tx)
    .await
    .map_err(|err| UpdateCaptchaError::Other(err.into()))?;

    tx.commit()
        .await
        .map_err(|err| UpdateCaptchaError::Other(err.into()))?;

    updated.into_response().map_err(UpdateCaptchaError::Other)
}

/// Validate, encrypt any new secret key, and apply a partial update to the singleton CAPTCHA settings.
pub async fn update_captcha_settings(
    pool: &PgPool,
    cipher: &SecretCipher,
    req: UpdateCaptchaSettingsRequest,
    updated_by: Option<Uuid>,
) -> Result<CaptchaSettingsResponse, ApiError> {
    apply_captcha_update_inner(pool, cipher, req, updated_by)
        .await
        .map_err(|err| match err {
            UpdateCaptchaError::Validation { api_error, .. } => api_error,
            UpdateCaptchaError::Other(api_error) => api_error,
        })
}

/// Load and decrypt the active CAPTCHA configuration for fail-closed verification.
///
/// Returns [`CaptchaResolveState::Undecryptable`] or [`CaptchaResolveState::Misconfigured`] instead
/// of falling open when an active provider's secret cannot be decrypted or required fields are absent.
pub async fn resolve_captcha_config(
    pool: &PgPool,
    cipher: &SecretCipher,
) -> Result<CaptchaResolveState, ApiError> {
    let row = sqlx::query_as::<_, CaptchaSettingsRow>(
        "SELECT provider, site_key, secret_key_ciphertext, project_id,
                recaptcha_mode, min_score, updated_at
         FROM captcha_settings
         WHERE id = $1",
    )
    .bind(CAPTCHA_SETTINGS_SINGLETON_ID)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| {
        ApiError::Internal(anyhow::anyhow!("captcha_settings singleton row is missing"))
    })?;

    let Ok(provider) = CaptchaProvider::parse(&row.provider) else {
        tracing::error!("stored CAPTCHA provider value is invalid; failing closed");
        return Ok(CaptchaResolveState::Misconfigured);
    };
    if !provider.is_enabled() {
        return Ok(CaptchaResolveState::Disabled);
    }

    let Some(site_key) = non_empty_trimmed(row.site_key.as_deref()) else {
        tracing::error!(
            provider = provider.as_str(),
            "active CAPTCHA provider is missing site_key; failing closed"
        );
        return Ok(CaptchaResolveState::Misconfigured);
    };

    let Some(ciphertext) = row.secret_key_ciphertext.as_deref() else {
        tracing::error!(
            provider = provider.as_str(),
            "active CAPTCHA provider is missing secret_key; failing closed"
        );
        return Ok(CaptchaResolveState::Misconfigured);
    };

    let project_id = non_empty_trimmed(row.project_id.as_deref());
    if provider == CaptchaProvider::RecaptchaEnterprise {
        match project_id.as_deref() {
            Some(pid) if is_valid_project_id(pid) => {}
            _ => {
                tracing::error!(
                    "reCAPTCHA Enterprise is active with missing or invalid project_id; failing closed"
                );
                return Ok(CaptchaResolveState::Misconfigured);
            }
        }
    }

    let Ok(recaptcha_mode) = RecaptchaMode::parse(&row.recaptcha_mode) else {
        tracing::error!("stored recaptcha_mode value is invalid; failing closed");
        return Ok(CaptchaResolveState::Misconfigured);
    };

    if !is_valid_min_score(row.min_score) {
        tracing::error!("stored min_score value is out of bounds; failing closed");
        return Ok(CaptchaResolveState::Misconfigured);
    }

    let secret_key = match cipher.decrypt(ciphertext) {
        Ok(plaintext) if is_valid_secret_key(&plaintext) => plaintext,
        Ok(_) => {
            tracing::error!("decrypted CAPTCHA secret key is empty or invalid; failing closed");
            return Ok(CaptchaResolveState::Misconfigured);
        }
        Err(_) => {
            tracing::error!("failed to decrypt stored CAPTCHA secret key; failing closed");
            return Ok(CaptchaResolveState::Undecryptable);
        }
    };

    Ok(CaptchaResolveState::Ready(ResolvedCaptchaConfig {
        provider,
        site_key,
        secret_key,
        project_id,
        recaptcha_mode,
        min_score: row.min_score,
    }))
}

/// Apply explicitly set `CAPTCHA_*` environment variable overrides on server startup.
///
/// Logs a warning naming only offending field names (never values) and leaves the database
/// untouched if any override fails parsing or merged validation.
pub async fn apply_captcha_env_overrides(
    pool: &PgPool,
    cipher: &SecretCipher,
    overrides: &CaptchaEnvOverrides,
) {
    let req = match parse_captcha_env_overrides(overrides) {
        Ok(Some(req)) => req,
        Ok(None) => return,
        Err(fields) => {
            tracing::warn!(
                fields = ?fields,
                "ignoring CAPTCHA_* environment overrides due to invalid field values"
            );
            return;
        }
    };

    match apply_captcha_update_inner(pool, cipher, req, None).await {
        Ok(_) => {
            tracing::info!("applied CAPTCHA_* environment overrides to captcha_settings");
        }
        Err(UpdateCaptchaError::Validation { fields, .. }) => {
            tracing::warn!(
                fields = ?fields,
                "ignoring CAPTCHA_* environment overrides because merged CAPTCHA settings are invalid"
            );
        }
        Err(UpdateCaptchaError::Other(err)) => {
            tracing::warn!(error = %err, "failed to apply CAPTCHA_* environment overrides");
        }
    }
}

/// Re-encrypt the stored CAPTCHA secret ciphertext under the primary key if it currently decrypts
/// via a configured fallback key.
///
/// Returns `Ok(true)` when the row was rotated, or `Ok(false)` when no rotation was needed.
pub async fn rotate_captcha_secret_key(
    pool: &PgPool,
    cipher: &SecretCipher,
) -> Result<bool, anyhow::Error> {
    if !cipher.has_fallbacks() {
        return Ok(false);
    }

    let Some(ciphertext): Option<String> =
        sqlx::query_scalar("SELECT secret_key_ciphertext FROM captcha_settings WHERE id = $1")
            .bind(CAPTCHA_SETTINGS_SINGLETON_ID)
            .fetch_optional(pool)
            .await?
            .flatten()
    else {
        return Ok(false);
    };

    let Some(new_ciphertext) = cipher.rotate(&ciphertext)? else {
        return Ok(false);
    };

    let result = sqlx::query(
        "UPDATE captcha_settings
         SET secret_key_ciphertext = $2, updated_at = NOW()
         WHERE id = $1 AND secret_key_ciphertext = $3",
    )
    .bind(CAPTCHA_SETTINGS_SINGLETON_ID)
    .bind(new_ciphertext)
    .bind(ciphertext)
    .execute(pool)
    .await?;

    if result.rows_affected() > 0 {
        tracing::warn!("rotated stored CAPTCHA secret ciphertext to the primary encryption key");
        Ok(true)
    } else {
        Ok(false)
    }
}

fn parse_captcha_env_overrides(
    overrides: &CaptchaEnvOverrides,
) -> Result<Option<UpdateCaptchaSettingsRequest>, Vec<&'static str>> {
    let mut req = UpdateCaptchaSettingsRequest::default();
    let mut any_set = false;
    let mut invalid_fields = Vec::new();

    if let Some(raw) = overrides.provider.as_deref() {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            any_set = true;
            match CaptchaProvider::parse(trimmed) {
                Ok(provider) => req.provider = Some(provider),
                Err(_) => invalid_fields.push("provider"),
            }
        }
    }

    if let Some(raw) = overrides.site_key.as_deref() {
        if contains_crlf(raw) || raw.trim().chars().count() > MAX_SITE_KEY_CHARS {
            any_set = true;
            invalid_fields.push("site_key");
        } else {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                any_set = true;
                req.site_key = PatchField::Value(trimmed.to_string());
            }
        }
    }

    if let Some(raw) = overrides.secret_key.as_deref() {
        if !raw.is_empty() {
            any_set = true;
            if is_valid_secret_key(raw) {
                req.secret_key = PatchField::Value(raw.to_string());
            } else {
                invalid_fields.push("secret_key");
            }
        }
    }

    if let Some(raw) = overrides.project_id.as_deref() {
        if contains_crlf(raw) {
            any_set = true;
            invalid_fields.push("project_id");
        } else {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                any_set = true;
                if is_valid_project_id(trimmed) {
                    req.project_id = PatchField::Value(trimmed.to_string());
                } else {
                    invalid_fields.push("project_id");
                }
            }
        }
    }

    if let Some(raw) = overrides.recaptcha_mode.as_deref() {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            any_set = true;
            match RecaptchaMode::parse(trimmed) {
                Ok(mode) => req.recaptcha_mode = Some(mode),
                Err(_) => invalid_fields.push("recaptcha_mode"),
            }
        }
    }

    if let Some(raw) = overrides.min_score.as_deref() {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            any_set = true;
            match trimmed.parse::<f64>() {
                Ok(score) if is_valid_min_score(score) => req.min_score = Some(score),
                _ => invalid_fields.push("min_score"),
            }
        }
    }

    if !invalid_fields.is_empty() {
        return Err(invalid_fields);
    }

    if any_set {
        Ok(Some(req))
    } else {
        Ok(None)
    }
}

#[derive(Debug, Clone)]
struct ExistingCaptchaState {
    provider: String,
    site_key: Option<String>,
    secret_key_ciphertext: Option<String>,
    project_id: Option<String>,
    recaptcha_mode: String,
    min_score: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SecretKeyUpdate {
    Keep,
    Clear,
    Set(String),
}

#[derive(Debug, Clone)]
struct MergedCaptchaState {
    provider: CaptchaProvider,
    site_key: Option<String>,
    secret_key_update: SecretKeyUpdate,
    project_id: Option<String>,
    recaptcha_mode: RecaptchaMode,
    min_score: f64,
}

fn merge_and_validate_captcha(
    existing: &ExistingCaptchaState,
    req: UpdateCaptchaSettingsRequest,
) -> Result<MergedCaptchaState, (ApiError, Vec<&'static str>)> {
    let mut errors = Vec::new();
    let mut invalid_fields = Vec::new();

    let existing_provider =
        CaptchaProvider::parse(&existing.provider).unwrap_or(CaptchaProvider::None);
    let provider = req.provider.unwrap_or(existing_provider);

    let recaptcha_mode = match req.recaptcha_mode {
        Some(mode) => mode,
        None => match RecaptchaMode::parse(&existing.recaptcha_mode) {
            Ok(mode) => mode,
            Err(err) => {
                errors.push(err.to_string());
                push_unique(&mut invalid_fields, "recaptcha_mode");
                RecaptchaMode::Checkbox
            }
        },
    };

    let min_score = req.min_score.unwrap_or(existing.min_score);
    if !is_valid_min_score(min_score) {
        errors.push("min_score must be a finite number between 0.0 and 1.0".to_string());
        push_unique(&mut invalid_fields, "min_score");
    }

    let site_key = merge_optional_text(
        existing.site_key.as_deref(),
        req.site_key,
        "site_key",
        MAX_SITE_KEY_CHARS,
        &mut errors,
        &mut invalid_fields,
    );

    let project_id = merge_optional_text(
        existing.project_id.as_deref(),
        req.project_id,
        "project_id",
        MAX_PROJECT_ID_CHARS,
        &mut errors,
        &mut invalid_fields,
    );

    if let Some(ref pid) = project_id {
        if !is_valid_project_id(pid) {
            errors.push(
                "project_id may contain only ASCII letters, digits, hyphens, and underscores"
                    .to_string(),
            );
            push_unique(&mut invalid_fields, "project_id");
        }
    }

    let secret_key_update = match req.secret_key {
        PatchField::Missing => SecretKeyUpdate::Keep,
        PatchField::Value(val) if val.is_empty() => SecretKeyUpdate::Keep,
        PatchField::Null => SecretKeyUpdate::Clear,
        PatchField::Value(val) => {
            if val.trim().is_empty() {
                errors.push("secret_key must not be whitespace-only".to_string());
                push_unique(&mut invalid_fields, "secret_key");
                SecretKeyUpdate::Keep
            } else if !val.bytes().all(|b| (0x20..=0x7E).contains(&b)) {
                errors.push("secret_key must contain only printable ASCII characters".to_string());
                push_unique(&mut invalid_fields, "secret_key");
                SecretKeyUpdate::Keep
            } else if val.chars().count() > MAX_SECRET_KEY_CHARS {
                errors.push(format!(
                    "secret_key must be at most {MAX_SECRET_KEY_CHARS} characters"
                ));
                push_unique(&mut invalid_fields, "secret_key");
                SecretKeyUpdate::Keep
            } else {
                SecretKeyUpdate::Set(val)
            }
        }
    };

    // Guard against cross-provider or cross-project credential forwarding (including two-step
    // `active -> none -> other active` or `project-a -> none (project-b)` detours): when a secret
    // is stored and would be preserved, enabling a different provider or changing `project_id`
    // requires entering a new secret key (or explicitly clearing it when disabling).
    let existing_project_id = non_empty_trimmed(existing.project_id.as_deref());
    let enabling_different_provider = provider.is_enabled() && existing_provider != provider;
    let changing_project_id = existing_project_id != project_id;

    if existing.secret_key_ciphertext.is_some()
        && secret_key_update == SecretKeyUpdate::Keep
        && (enabling_different_provider || changing_project_id)
    {
        errors.push(
            "enabling a different CAPTCHA provider or changing the reCAPTCHA project ID requires entering a new secret_key"
                .to_string(),
        );
        push_unique(&mut invalid_fields, "secret_key");
    }

    let has_secret_key = match secret_key_update {
        SecretKeyUpdate::Keep => existing.secret_key_ciphertext.is_some(),
        SecretKeyUpdate::Clear => false,
        SecretKeyUpdate::Set(_) => true,
    };

    if provider.is_enabled() {
        if site_key.is_none() {
            errors.push("site_key is required when a CAPTCHA provider is enabled".to_string());
            push_unique(&mut invalid_fields, "site_key");
        }
        if !has_secret_key {
            errors.push("secret_key is required when a CAPTCHA provider is enabled".to_string());
            push_unique(&mut invalid_fields, "secret_key");
        }
        if provider == CaptchaProvider::RecaptchaEnterprise && project_id.is_none() {
            errors.push("project_id is required when recaptcha_enterprise is enabled".to_string());
            push_unique(&mut invalid_fields, "project_id");
        }
    }

    if !errors.is_empty() {
        return Err((ApiError::Validation(errors.join("; ")), invalid_fields));
    }

    Ok(MergedCaptchaState {
        provider,
        site_key,
        secret_key_update,
        project_id,
        recaptcha_mode,
        min_score,
    })
}

fn merge_optional_text(
    existing: Option<&str>,
    patch: PatchField<String>,
    field_name: &'static str,
    max_chars: usize,
    errors: &mut Vec<String>,
    invalid_fields: &mut Vec<&'static str>,
) -> Option<String> {
    match patch {
        PatchField::Missing => non_empty_trimmed(existing),
        PatchField::Null => None,
        PatchField::Value(raw) => {
            if contains_crlf(&raw) {
                errors.push(format!("{field_name} must not contain CR or LF characters"));
                push_unique(invalid_fields, field_name);
                return None;
            }
            let trimmed = non_empty_trimmed(Some(&raw));
            if let Some(ref val) = trimmed {
                if val.chars().count() > max_chars {
                    errors.push(format!(
                        "{field_name} must be at most {max_chars} characters"
                    ));
                    push_unique(invalid_fields, field_name);
                    return None;
                }
            }
            trimmed
        }
    }
}

fn non_empty_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn contains_crlf(raw: &str) -> bool {
    raw.contains(['\r', '\n'])
}

fn is_valid_secret_key(raw: &str) -> bool {
    !raw.trim().is_empty()
        && raw.chars().count() <= MAX_SECRET_KEY_CHARS
        && raw.bytes().all(|b| (0x20..=0x7E).contains(&b))
}

fn is_valid_project_id(pid: &str) -> bool {
    !pid.is_empty()
        && pid.len() <= MAX_PROJECT_ID_CHARS
        && pid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn is_valid_min_score(score: f64) -> bool {
    score.is_finite() && (0.0..=1.0).contains(&score)
}

fn push_unique(fields: &mut Vec<&'static str>, name: &'static str) {
    if !fields.contains(&name) {
        fields.push(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_secret_keys() {
        let req = UpdateCaptchaSettingsRequest {
            provider: Some(CaptchaProvider::Turnstile),
            site_key: PatchField::Value("site-abc".to_string()),
            secret_key: PatchField::Value("raw-secret-xyz".to_string()),
            ..Default::default()
        };
        let req_dbg = format!("{req:?}");
        assert!(!req_dbg.contains("raw-secret-xyz"));
        assert!(req_dbg.contains("[REDACTED]"));

        let resolved = ResolvedCaptchaConfig {
            provider: CaptchaProvider::Turnstile,
            site_key: "site-abc".to_string(),
            secret_key: "raw-secret-xyz".to_string(),
            project_id: None,
            recaptcha_mode: RecaptchaMode::Checkbox,
            min_score: 0.5,
        };
        let res_dbg = format!("{resolved:?}");
        assert!(!res_dbg.contains("raw-secret-xyz"));
        assert!(res_dbg.contains("[REDACTED]"));
    }
}
