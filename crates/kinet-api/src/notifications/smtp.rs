//! SMTP settings repository, startup environment overrides, key rotation, and `lettre` transport adapter.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use chrono::{DateTime, Utc};
use lettre::message::header::ContentType;
use lettre::message::{Mailbox, Message};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::transport::smtp::PoolConfig;
use lettre::{Address, AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::config::SmtpEnvOverrides;
use crate::crypto::SecretCipher;
use crate::error::ApiError;

/// Fixed singleton primary key for the `smtp_settings` configuration row.
pub const SMTP_SETTINGS_SINGLETON_ID: Uuid = Uuid::from_u128(1);

/// Default socket/session timeout in seconds for outbound SMTP connections.
pub const DEFAULT_SMTP_TIMEOUT_SECS: u64 = 30;

/// Transport security mode used when connecting to the configured SMTP relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmtpSecurity {
    /// Plaintext SMTP without TLS.
    None,
    /// Upgrade the connection with `STARTTLS` (required TLS verification).
    Starttls,
    /// Wrap the connection in implicit TLS (SMTPS).
    Ssl,
}

impl SmtpSecurity {
    /// Parse a transport security mode string (case-insensitive after trimming).
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Self::None),
            "starttls" => Ok(Self::Starttls),
            "ssl" => Ok(Self::Ssl),
            other => Err(ApiError::Validation(format!(
                "invalid smtp security '{other}' (expected none, starttls, or ssl)"
            ))),
        }
    }

    /// Return the snake_case database and wire representation of this security mode.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Starttls => "starttls",
            Self::Ssl => "ssl",
        }
    }

    /// Return the relative transport security strength (`none = 0`, `starttls = 1`, `ssl = 2`).
    pub const fn security_rank(&self) -> u8 {
        match self {
            Self::None => 0,
            Self::Starttls => 1,
            Self::Ssl => 2,
        }
    }
}

/// Three-state PATCH field distinguishing omitted keys, explicit JSON `null`, and concrete values.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PatchField<T> {
    /// Key was omitted from the JSON object; preserve the existing stored value.
    #[default]
    Missing,
    /// Key was explicitly set to JSON `null`; clear the stored value.
    Null,
    /// Key was explicitly provided with a non-null value.
    Value(T),
}

impl<'de, T> Deserialize<'de> for PatchField<T>
where
    T: Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        match Option::<T>::deserialize(deserializer)? {
            None => Ok(Self::Null),
            Some(val) => Ok(Self::Value(val)),
        }
    }
}

/// Public representation of the singleton SMTP configuration returned to administrators.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SmtpSettingsResponse {
    /// Master switch enabling outbound email delivery and outbox enqueueing.
    pub enabled: bool,
    /// Configured SMTP relay hostname or IP address, if any.
    pub host: Option<String>,
    /// Configured SMTP relay TCP port (`1..=65535`).
    pub port: i32,
    /// Configured transport security mode.
    pub security: SmtpSecurity,
    /// Optional SMTP AUTH username.
    pub username: Option<String>,
    /// Whether an encrypted SMTP AUTH password is currently stored (plaintext is never returned).
    pub password_set: bool,
    /// Sender email address used in the `From` header.
    pub from_email: Option<String>,
    /// Optional sender display name used in the `From` header.
    pub from_name: Option<String>,
    /// Whether `APP_BASE_URL` is configured on the server for deep links in notification emails.
    pub app_base_url_configured: bool,
    /// Timestamp when the singleton SMTP settings row was last updated.
    pub updated_at: DateTime<Utc>,
}

/// Partial `PATCH` request body for updating the singleton SMTP settings.
#[derive(Clone, Default, Deserialize, ToSchema)]
pub struct UpdateSmtpSettingsRequest {
    /// Optional new master enabled flag.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Optional SMTP relay hostname (`null` or blank string clears it).
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub host: PatchField<String>,
    /// Optional SMTP relay TCP port (`1..=65535`).
    #[serde(default)]
    pub port: Option<i32>,
    /// Optional transport security mode.
    #[serde(default)]
    pub security: Option<SmtpSecurity>,
    /// Optional SMTP AUTH username (`null` or blank string clears it).
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub username: PatchField<String>,
    /// Write-only SMTP AUTH password (omitted or `""` preserves existing; `null` clears it).
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub password: PatchField<String>,
    /// Optional sender email address (`null` or blank string clears it).
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub from_email: PatchField<String>,
    /// Optional sender display name (`null` or blank string clears it).
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub from_name: PatchField<String>,
}

impl fmt::Debug for UpdateSmtpSettingsRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let password_state = match &self.password {
            PatchField::Missing => "Missing",
            PatchField::Null => "Null",
            PatchField::Value(_) => "[REDACTED]",
        };
        f.debug_struct("UpdateSmtpSettingsRequest")
            .field("enabled", &self.enabled)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("security", &self.security)
            .field("username", &self.username)
            .field("password", &password_state)
            .field("from_email", &self.from_email)
            .field("from_name", &self.from_name)
            .finish()
    }
}

/// Decrypted, validated SMTP configuration ready to open a transport session.
#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedSmtpConfig {
    /// SMTP relay hostname or IP address.
    pub host: String,
    /// SMTP relay TCP port (`1..=65535`).
    pub port: u16,
    /// Transport security mode.
    pub security: SmtpSecurity,
    /// Optional SMTP AUTH username.
    pub username: Option<String>,
    /// Optional decrypted SMTP AUTH password (redacted in `Debug` output).
    pub password: Option<String>,
    /// Sender email address used in the `From` header.
    pub from_email: String,
    /// Optional sender display name used in the `From` header.
    pub from_name: Option<String>,
}

impl fmt::Debug for ResolvedSmtpConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedSmtpConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("security", &self.security)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("from_email", &self.from_email)
            .field("from_name", &self.from_name)
            .finish()
    }
}

/// Outcome of loading and decrypting the active SMTP configuration from PostgreSQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SmtpResolveState {
    /// Outbound email delivery is disabled or missing required relay settings.
    Disabled,
    /// Outbound email is enabled, but the stored password ciphertext could not be decrypted.
    Undecryptable,
    /// Outbound email is enabled and ready to deliver using the resolved configuration.
    Ready(ResolvedSmtpConfig),
}

/// Plain-text outbound email message passed to an [`EmailSession`] or [`EmailSender`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundEmailMessage {
    /// Recipient email address.
    pub to: String,
    /// Message subject line.
    pub subject: String,
    /// Plain-text message body.
    pub body: String,
    /// Optional RFC 5322 `Message-ID` header value (for example `<notif-...@example.com>`).
    pub message_id: Option<String>,
    /// Optional RFC 5322 `In-Reply-To` header value.
    pub in_reply_to: Option<String>,
    /// Optional RFC 5322 `References` message IDs in thread order.
    pub references: Vec<String>,
}

/// Error returned when constructing or delivering an outbound email message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailSendError {
    /// Concise human-readable description of the failure (must not contain secrets).
    pub reason: String,
    /// Whether the failure is permanent (do not retry) or transient (eligible for retry).
    pub permanent: bool,
}

impl fmt::Display for EmailSendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for EmailSendError {}

/// Heap-allocated `Send` future returned by object-safe email transport traits.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Reusable SMTP session opened for delivering a batch of messages over one pooled transport.
pub trait EmailSession: Send + Sync {
    /// Send a single outbound email message through this session.
    fn send<'a>(
        &'a self,
        message: &'a OutboundEmailMessage,
    ) -> BoxFuture<'a, Result<(), EmailSendError>>;
}

/// Abstraction over outbound email transport construction for production `lettre` delivery and tests.
pub trait EmailSender: Send + Sync {
    /// Open a reusable transport session bound to `config`.
    fn open_session<'a>(
        &'a self,
        config: &'a ResolvedSmtpConfig,
    ) -> BoxFuture<'a, Result<Box<dyn EmailSession>, EmailSendError>>;

    /// Send a single message using a short-lived session bound to `config`.
    fn send_one<'a>(
        &'a self,
        config: &'a ResolvedSmtpConfig,
        message: &'a OutboundEmailMessage,
    ) -> BoxFuture<'a, Result<(), EmailSendError>>;
}

/// Production [`EmailSender`] backed by `lettre`'s pooled `AsyncSmtpTransport` and `rustls`.
#[derive(Debug, Clone, Default)]
pub struct LettreEmailSender;

struct LettreEmailSession {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    config: ResolvedSmtpConfig,
    send_timeout: Duration,
}

impl LettreEmailSession {
    fn open(config: &ResolvedSmtpConfig, send_timeout: Duration) -> Result<Self, EmailSendError> {
        let tls = match config.security {
            SmtpSecurity::None => Tls::None,
            SmtpSecurity::Starttls => {
                let params =
                    TlsParameters::new(config.host.clone()).map_err(|err| EmailSendError {
                        reason: format!("failed to configure STARTTLS: {err}"),
                        permanent: false,
                    })?;
                Tls::Required(params)
            }
            SmtpSecurity::Ssl => {
                let params =
                    TlsParameters::new(config.host.clone()).map_err(|err| EmailSendError {
                        reason: format!("failed to configure SSL/TLS: {err}"),
                        permanent: false,
                    })?;
                Tls::Wrapper(params)
            }
        };

        let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&config.host)
            .port(config.port)
            .tls(tls)
            .timeout(Some(send_timeout))
            .pool_config(PoolConfig::new());

        if let Some(username) = non_empty_trimmed(config.username.as_deref()) {
            let password = config.password.as_deref().ok_or_else(|| EmailSendError {
                reason: "SMTP username is configured without a password".to_string(),
                permanent: false,
            })?;
            builder = builder.credentials(Credentials::new(username, password.to_string()));
        }

        Ok(Self {
            transport: builder.build(),
            config: config.clone(),
            send_timeout,
        })
    }
}

impl EmailSession for LettreEmailSession {
    fn send<'a>(
        &'a self,
        message: &'a OutboundEmailMessage,
    ) -> BoxFuture<'a, Result<(), EmailSendError>> {
        Box::pin(async move {
            let email = build_lettre_message(&self.config, message)?;
            let timeout = self.send_timeout;
            // `lettre`'s `AsyncSmtpTransport::timeout` only bounds each per-IP TCP connect
            // attempt and does not time out SMTP command/response I/O. Bound the whole send
            // so unreachable multi-IP relays or stalled peers fail cleanly before proxy timeouts.
            match tokio::time::timeout(timeout, self.transport.send(email)).await {
                Ok(Ok(_)) => Ok(()),
                Ok(Err(err)) => Err(map_smtp_transport_error(err)),
                Err(_) => Err(EmailSendError {
                    reason: format!(
                        "SMTP delivery timed out after {}s",
                        timeout.as_secs().max(1)
                    ),
                    permanent: false,
                }),
            }
        })
    }
}

impl EmailSender for LettreEmailSender {
    fn open_session<'a>(
        &'a self,
        config: &'a ResolvedSmtpConfig,
    ) -> BoxFuture<'a, Result<Box<dyn EmailSession>, EmailSendError>> {
        Box::pin(async move {
            let session: Box<dyn EmailSession> = Box::new(LettreEmailSession::open(
                config,
                Duration::from_secs(DEFAULT_SMTP_TIMEOUT_SECS),
            )?);
            Ok(session)
        })
    }

    fn send_one<'a>(
        &'a self,
        config: &'a ResolvedSmtpConfig,
        message: &'a OutboundEmailMessage,
    ) -> BoxFuture<'a, Result<(), EmailSendError>> {
        Box::pin(async move {
            let session = self.open_session(config).await?;
            session.send(message).await
        })
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct SmtpSettingsRow {
    enabled: bool,
    host: Option<String>,
    port: i32,
    security: String,
    username: Option<String>,
    password_ciphertext: Option<String>,
    from_email: Option<String>,
    from_name: Option<String>,
    updated_at: DateTime<Utc>,
}

impl SmtpSettingsRow {
    fn into_response(
        self,
        app_base_url_configured: bool,
    ) -> Result<SmtpSettingsResponse, ApiError> {
        Ok(SmtpSettingsResponse {
            enabled: self.enabled,
            host: self.host,
            port: self.port,
            security: SmtpSecurity::parse(&self.security)?,
            username: self.username,
            password_set: self.password_ciphertext.is_some(),
            from_email: self.from_email,
            from_name: self.from_name,
            app_base_url_configured,
            updated_at: self.updated_at,
        })
    }

    fn existing_state(&self) -> ExistingSmtpState {
        ExistingSmtpState {
            enabled: self.enabled,
            host: self.host.clone(),
            port: self.port,
            security: self.security.clone(),
            username: self.username.clone(),
            password_ciphertext: self.password_ciphertext.clone(),
            from_email: self.from_email.clone(),
            from_name: self.from_name.clone(),
        }
    }
}

/// Fetch the current singleton SMTP configuration without exposing any stored password.
pub async fn get_smtp_settings(
    pool: &PgPool,
    app_base_url_configured: bool,
) -> Result<SmtpSettingsResponse, ApiError> {
    let row = sqlx::query_as::<_, SmtpSettingsRow>(
        "SELECT enabled, host, port, security, username, password_ciphertext,
                from_email, from_name, updated_at
         FROM smtp_settings
         WHERE id = $1",
    )
    .bind(SMTP_SETTINGS_SINGLETON_ID)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("smtp_settings singleton row is missing")))?;

    row.into_response(app_base_url_configured)
}

enum UpdateSmtpError {
    Validation {
        api_error: ApiError,
        fields: Vec<&'static str>,
    },
    Other(ApiError),
}

async fn apply_smtp_update_inner(
    pool: &PgPool,
    cipher: &SecretCipher,
    req: UpdateSmtpSettingsRequest,
    updated_by: Option<Uuid>,
    app_base_url_configured: bool,
) -> Result<SmtpSettingsResponse, UpdateSmtpError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| UpdateSmtpError::Other(err.into()))?;

    let existing_row = sqlx::query_as::<_, SmtpSettingsRow>(
        "SELECT enabled, host, port, security, username, password_ciphertext,
                from_email, from_name, updated_at
         FROM smtp_settings
         WHERE id = $1
         FOR UPDATE",
    )
    .bind(SMTP_SETTINGS_SINGLETON_ID)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|err| UpdateSmtpError::Other(err.into()))?
    .ok_or_else(|| {
        UpdateSmtpError::Other(ApiError::Internal(anyhow::anyhow!(
            "smtp_settings singleton row is missing"
        )))
    })?;

    let existing_state = existing_row.existing_state();
    let merged = merge_and_validate_smtp(&existing_state, req)
        .map_err(|(api_error, fields)| UpdateSmtpError::Validation { api_error, fields })?;

    let next_password_ciphertext =
        match merged.password_update {
            PasswordUpdate::Keep => existing_row.password_ciphertext,
            PasswordUpdate::Clear => None,
            PasswordUpdate::Set(plaintext) => Some(cipher.encrypt(&plaintext).map_err(|err| {
                UpdateSmtpError::Other(ApiError::Internal(anyhow::Error::new(err)))
            })?),
        };

    let updated = sqlx::query_as::<_, SmtpSettingsRow>(
        "UPDATE smtp_settings
         SET enabled = $2,
             host = $3,
             port = $4,
             security = $5,
             username = $6,
             password_ciphertext = $7,
             from_email = $8,
             from_name = $9,
             updated_by = $10,
             updated_at = NOW()
         WHERE id = $1
         RETURNING enabled, host, port, security, username, password_ciphertext,
                   from_email, from_name, updated_at",
    )
    .bind(SMTP_SETTINGS_SINGLETON_ID)
    .bind(merged.enabled)
    .bind(merged.host)
    .bind(merged.port)
    .bind(merged.security.as_str())
    .bind(merged.username)
    .bind(next_password_ciphertext)
    .bind(merged.from_email)
    .bind(merged.from_name)
    .bind(updated_by)
    .fetch_one(&mut *tx)
    .await
    .map_err(|err| UpdateSmtpError::Other(err.into()))?;

    tx.commit()
        .await
        .map_err(|err| UpdateSmtpError::Other(err.into()))?;

    updated
        .into_response(app_base_url_configured)
        .map_err(UpdateSmtpError::Other)
}

/// Validate, encrypt any new password, and apply a partial update to the singleton SMTP settings.
pub async fn update_smtp_settings(
    pool: &PgPool,
    cipher: &SecretCipher,
    req: UpdateSmtpSettingsRequest,
    updated_by: Option<Uuid>,
    app_base_url_configured: bool,
) -> Result<SmtpSettingsResponse, ApiError> {
    apply_smtp_update_inner(pool, cipher, req, updated_by, app_base_url_configured)
        .await
        .map_err(|err| match err {
            UpdateSmtpError::Validation { api_error, .. } => api_error,
            UpdateSmtpError::Other(api_error) => api_error,
        })
}

/// Load and decrypt the active SMTP configuration, returning [`SmtpResolveState::Undecryptable`]
/// instead of an error if the stored password cannot be decrypted.
pub async fn resolve_smtp_config(
    pool: &PgPool,
    cipher: &SecretCipher,
) -> Result<SmtpResolveState, ApiError> {
    let row = sqlx::query_as::<_, SmtpSettingsRow>(
        "SELECT enabled, host, port, security, username, password_ciphertext,
                from_email, from_name, updated_at
         FROM smtp_settings
         WHERE id = $1",
    )
    .bind(SMTP_SETTINGS_SINGLETON_ID)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("smtp_settings singleton row is missing")))?;

    if !row.enabled {
        return Ok(SmtpResolveState::Disabled);
    }

    let Some(host) = non_empty_trimmed(row.host.as_deref()) else {
        return Ok(SmtpResolveState::Disabled);
    };
    let Some(from_email) = non_empty_trimmed(row.from_email.as_deref()) else {
        return Ok(SmtpResolveState::Disabled);
    };

    let port = u16::try_from(row.port)
        .ok()
        .filter(|p| *p >= 1)
        .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("stored SMTP port is out of range")))?;
    let security = SmtpSecurity::parse(&row.security)?;
    let username = non_empty_trimmed(row.username.as_deref());
    let from_name = non_empty_trimmed(row.from_name.as_deref());

    let password = match row.password_ciphertext.as_deref() {
        Some(ciphertext) => match cipher.decrypt(ciphertext) {
            Ok(plaintext) => Some(plaintext),
            Err(err) => {
                tracing::error!(error = %err, "failed to decrypt stored SMTP password");
                return Ok(SmtpResolveState::Undecryptable);
            }
        },
        None => {
            if username.is_some() {
                tracing::warn!(
                    "SMTP is enabled with a username but no stored password; treating as disabled"
                );
                return Ok(SmtpResolveState::Disabled);
            }
            None
        }
    };

    Ok(SmtpResolveState::Ready(ResolvedSmtpConfig {
        host,
        port,
        security,
        username,
        password,
        from_email,
        from_name,
    }))
}

/// Apply explicitly set `SMTP_*` environment variable overrides on server startup.
///
/// Logs a warning naming only offending field names (never values) and leaves the database
/// untouched if any override fails parsing or merged validation.
pub async fn apply_smtp_env_overrides(
    pool: &PgPool,
    cipher: &SecretCipher,
    overrides: &SmtpEnvOverrides,
) {
    let req = match parse_smtp_env_overrides(overrides) {
        Ok(Some(req)) => req,
        Ok(None) => return,
        Err(fields) => {
            tracing::warn!(
                fields = ?fields,
                "ignoring SMTP_* environment overrides due to invalid field values"
            );
            return;
        }
    };

    match apply_smtp_update_inner(pool, cipher, req, None, false).await {
        Ok(_) => {
            tracing::info!("applied SMTP_* environment overrides to smtp_settings");
        }
        Err(UpdateSmtpError::Validation { fields, .. }) => {
            tracing::warn!(
                fields = ?fields,
                "ignoring SMTP_* environment overrides because merged SMTP settings are invalid"
            );
        }
        Err(UpdateSmtpError::Other(err)) => {
            tracing::warn!(error = %err, "failed to apply SMTP_* environment overrides");
        }
    }
}

/// Re-encrypt the stored SMTP password ciphertext under the primary key if it currently decrypts
/// via a configured fallback key.
///
/// Returns `Ok(true)` when the row was rotated, or `Ok(false)` when no rotation was needed.
pub async fn rotate_smtp_password_key(
    pool: &PgPool,
    cipher: &SecretCipher,
) -> Result<bool, anyhow::Error> {
    if !cipher.has_fallbacks() {
        return Ok(false);
    }

    let Some(ciphertext): Option<String> =
        sqlx::query_scalar("SELECT password_ciphertext FROM smtp_settings WHERE id = $1")
            .bind(SMTP_SETTINGS_SINGLETON_ID)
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
        "UPDATE smtp_settings
         SET password_ciphertext = $2, updated_at = NOW()
         WHERE id = $1 AND password_ciphertext = $3",
    )
    .bind(SMTP_SETTINGS_SINGLETON_ID)
    .bind(new_ciphertext)
    .bind(ciphertext)
    .execute(pool)
    .await?;

    if result.rows_affected() > 0 {
        tracing::warn!("rotated stored SMTP password ciphertext to the primary encryption key");
        Ok(true)
    } else {
        Ok(false)
    }
}

fn parse_smtp_env_overrides(
    overrides: &SmtpEnvOverrides,
) -> Result<Option<UpdateSmtpSettingsRequest>, Vec<&'static str>> {
    let mut req = UpdateSmtpSettingsRequest::default();
    let mut any_set = false;
    let mut invalid_fields = Vec::new();

    if let Some(raw) = overrides.enabled.as_deref() {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            any_set = true;
            match trimmed.to_ascii_lowercase().parse::<bool>() {
                Ok(val) => req.enabled = Some(val),
                Err(_) => invalid_fields.push("enabled"),
            }
        }
    }

    if let Some(raw) = overrides.host.as_deref() {
        if contains_crlf(raw) {
            any_set = true;
            invalid_fields.push("host");
        } else {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                any_set = true;
                req.host = PatchField::Value(trimmed.to_string());
            }
        }
    }

    if let Some(raw) = overrides.port.as_deref() {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            any_set = true;
            match trimmed.parse::<u16>().ok().filter(|p| *p >= 1) {
                Some(port) => req.port = Some(i32::from(port)),
                None => invalid_fields.push("port"),
            }
        }
    }

    if let Some(raw) = overrides.security.as_deref() {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            any_set = true;
            match SmtpSecurity::parse(trimmed) {
                Ok(security) => req.security = Some(security),
                Err(_) => invalid_fields.push("security"),
            }
        }
    }

    if let Some(raw) = overrides.username.as_deref() {
        if contains_crlf(raw) {
            any_set = true;
            invalid_fields.push("username");
        } else {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                any_set = true;
                req.username = PatchField::Value(trimmed.to_string());
            }
        }
    }

    if let Some(raw) = overrides.password.as_deref() {
        if !raw.is_empty() {
            any_set = true;
            req.password = PatchField::Value(raw.to_string());
        }
    }

    if let Some(raw) = overrides.from_email.as_deref() {
        if contains_crlf(raw) {
            any_set = true;
            invalid_fields.push("from_email");
        } else {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                any_set = true;
                if trimmed.parse::<Address>().is_ok() {
                    req.from_email = PatchField::Value(trimmed.to_string());
                } else {
                    invalid_fields.push("from_email");
                }
            }
        }
    }

    if let Some(raw) = overrides.from_name.as_deref() {
        if contains_crlf(raw) {
            any_set = true;
            invalid_fields.push("from_name");
        } else {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                any_set = true;
                req.from_name = PatchField::Value(trimmed.to_string());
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
struct ExistingSmtpState {
    enabled: bool,
    host: Option<String>,
    port: i32,
    security: String,
    username: Option<String>,
    password_ciphertext: Option<String>,
    from_email: Option<String>,
    from_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PasswordUpdate {
    Keep,
    Clear,
    Set(String),
}

#[derive(Debug, Clone)]
struct MergedSmtpState {
    enabled: bool,
    host: Option<String>,
    port: i32,
    security: SmtpSecurity,
    username: Option<String>,
    password_update: PasswordUpdate,
    from_email: Option<String>,
    from_name: Option<String>,
}

fn merge_and_validate_smtp(
    existing: &ExistingSmtpState,
    req: UpdateSmtpSettingsRequest,
) -> Result<MergedSmtpState, (ApiError, Vec<&'static str>)> {
    let mut errors = Vec::new();
    let mut invalid_fields = Vec::new();

    let enabled = req.enabled.unwrap_or(existing.enabled);
    let port = req.port.unwrap_or(existing.port);
    if !(1..=65535).contains(&port) {
        errors.push("port must be between 1 and 65535".to_string());
        push_unique(&mut invalid_fields, "port");
    }

    let security = match req.security {
        Some(sec) => sec,
        None => match SmtpSecurity::parse(&existing.security) {
            Ok(sec) => sec,
            Err(err) => {
                errors.push(err.to_string());
                push_unique(&mut invalid_fields, "security");
                SmtpSecurity::Starttls
            }
        },
    };

    let host = merge_optional_text(
        existing.host.as_deref(),
        req.host,
        "host",
        &mut errors,
        &mut invalid_fields,
    );
    let username = merge_optional_text(
        existing.username.as_deref(),
        req.username,
        "username",
        &mut errors,
        &mut invalid_fields,
    );
    let from_email = merge_optional_text(
        existing.from_email.as_deref(),
        req.from_email,
        "from_email",
        &mut errors,
        &mut invalid_fields,
    );
    let from_name = merge_optional_text(
        existing.from_name.as_deref(),
        req.from_name,
        "from_name",
        &mut errors,
        &mut invalid_fields,
    );

    if let Some(ref addr) = from_email {
        if addr.parse::<Address>().is_err() {
            errors.push("from_email must be a valid email address".to_string());
            push_unique(&mut invalid_fields, "from_email");
        }
    }

    let password_update = match req.password {
        PatchField::Missing => PasswordUpdate::Keep,
        PatchField::Value(val) if val.is_empty() => PasswordUpdate::Keep,
        PatchField::Null => PasswordUpdate::Clear,
        PatchField::Value(val) => PasswordUpdate::Set(val),
    };

    // Guard against credential exfiltration (F40): if a password is stored and would be preserved,
    // changing the relay target (host, port, username) or weakening transport security requires
    // re-entering or explicitly clearing the password.
    let existing_host = non_empty_trimmed(existing.host.as_deref());
    let existing_username = non_empty_trimmed(existing.username.as_deref());
    let existing_security = SmtpSecurity::parse(&existing.security).ok();
    let host_changed = existing_host != host;
    let port_changed = existing.port != port;
    let username_changed = existing_username != username;
    let security_weakened =
        existing_security.is_some_and(|prev| security.security_rank() < prev.security_rank());

    if existing.password_ciphertext.is_some()
        && password_update == PasswordUpdate::Keep
        && (host_changed || port_changed || username_changed || security_weakened)
    {
        errors.push(
            "changing SMTP host, port, username, or weakening transport security requires re-entering or clearing the SMTP password"
                .to_string(),
        );
        push_unique(&mut invalid_fields, "password");
    }

    let has_password = match password_update {
        PasswordUpdate::Keep => existing.password_ciphertext.is_some(),
        PasswordUpdate::Clear => false,
        PasswordUpdate::Set(_) => true,
    };

    if enabled {
        if host.is_none() {
            errors.push("host is required when SMTP is enabled".to_string());
            push_unique(&mut invalid_fields, "host");
        }
        if from_email.is_none() {
            errors.push("from_email is required when SMTP is enabled".to_string());
            push_unique(&mut invalid_fields, "from_email");
        }
        if username.is_some() && !has_password {
            errors.push("password is required when SMTP username is set".to_string());
            push_unique(&mut invalid_fields, "password");
        }
    }

    if !errors.is_empty() {
        return Err((ApiError::Validation(errors.join("; ")), invalid_fields));
    }

    Ok(MergedSmtpState {
        enabled,
        host,
        port,
        security,
        username,
        password_update,
        from_email,
        from_name,
    })
}

fn merge_optional_text(
    existing: Option<&str>,
    patch: PatchField<String>,
    field_name: &'static str,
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
            non_empty_trimmed(Some(&raw))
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

fn sanitize_header_value(raw: &str) -> String {
    raw.chars().filter(|&c| c != '\r' && c != '\n').collect()
}

fn push_unique(fields: &mut Vec<&'static str>, name: &'static str) {
    if !fields.contains(&name) {
        fields.push(name);
    }
}

fn is_permanent_smtp_code(code: u16) -> bool {
    matches!(code, 500..=599) && !matches!(code, 530 | 534 | 535)
}

fn classify_smtp_error_code(code: Option<u16>) -> bool {
    code.is_some_and(is_permanent_smtp_code)
}

fn map_smtp_transport_error(err: lettre::transport::smtp::Error) -> EmailSendError {
    let code = err.status().and_then(|c| c.to_string().parse::<u16>().ok());
    let permanent = classify_smtp_error_code(code);
    EmailSendError {
        reason: err.to_string(),
        permanent,
    }
}

fn build_lettre_message(
    config: &ResolvedSmtpConfig,
    message: &OutboundEmailMessage,
) -> Result<Message, EmailSendError> {
    let from_addr = config
        .from_email
        .trim()
        .parse::<Address>()
        .map_err(|err| EmailSendError {
            reason: format!("invalid from_email address: {err}"),
            permanent: true,
        })?;
    let from_name = config
        .from_name
        .as_deref()
        .map(sanitize_header_value)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let to_addr = message
        .to
        .trim()
        .parse::<Address>()
        .map_err(|err| EmailSendError {
            reason: format!("invalid recipient email address: {err}"),
            permanent: true,
        })?;

    let subject = sanitize_header_value(&message.subject);

    let mut builder = Message::builder()
        .from(Mailbox::new(from_name, from_addr))
        .to(Mailbox::new(None, to_addr))
        .subject(subject);

    if let Some(mid) = message
        .message_id
        .as_deref()
        .map(sanitize_header_value)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        builder = builder.message_id(Some(mid));
    }

    if let Some(in_reply_to) = message
        .in_reply_to
        .as_deref()
        .map(sanitize_header_value)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        builder = builder.in_reply_to(in_reply_to);
    }

    let references = message
        .references
        .iter()
        .map(|entry| sanitize_header_value(entry))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if !references.is_empty() {
        builder = builder.references(references);
    }

    builder
        .header(ContentType::TEXT_PLAIN)
        .body(message.body.clone())
        .map_err(|err| EmailSendError {
            reason: format!("failed to build email message: {err}"),
            permanent: true,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_existing() -> ExistingSmtpState {
        ExistingSmtpState {
            enabled: false,
            host: Some("smtp.example.com".to_string()),
            port: 587,
            security: "starttls".to_string(),
            username: Some("mailer".to_string()),
            password_ciphertext: Some("v1:existing-ciphertext".to_string()),
            from_email: Some("noreply@example.com".to_string()),
            from_name: Some("kinet ITSM".to_string()),
        }
    }

    #[test]
    fn patch_field_distinguishes_missing_null_and_value() {
        let missing: UpdateSmtpSettingsRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(missing.password, PatchField::Missing);
        assert_eq!(missing.host, PatchField::Missing);

        let null_pw: UpdateSmtpSettingsRequest =
            serde_json::from_str(r#"{"password": null}"#).unwrap();
        assert_eq!(null_pw.password, PatchField::Null);

        let empty_pw: UpdateSmtpSettingsRequest =
            serde_json::from_str(r#"{"password": ""}"#).unwrap();
        assert_eq!(empty_pw.password, PatchField::Value(String::new()));

        let set_pw: UpdateSmtpSettingsRequest =
            serde_json::from_str(r#"{"password": "abc"}"#).unwrap();
        assert_eq!(set_pw.password, PatchField::Value("abc".to_string()));

        let debug_repr = format!("{set_pw:?}");
        assert!(!debug_repr.contains("abc"));
        assert!(debug_repr.contains("[REDACTED]"));
    }

    #[test]
    fn classifies_permanent_vs_transient_smtp_codes() {
        for code in [550_u16, 551, 552, 554] {
            assert!(
                is_permanent_smtp_code(code),
                "expected SMTP {code} to be permanent"
            );
            assert!(classify_smtp_error_code(Some(code)));
        }

        for code in [530_u16, 534, 535] {
            assert!(
                !is_permanent_smtp_code(code),
                "expected auth error SMTP {code} to be transient"
            );
            assert!(!classify_smtp_error_code(Some(code)));
        }

        for code in [421_u16, 450, 451, 452] {
            assert!(
                !is_permanent_smtp_code(code),
                "expected SMTP {code} to be transient"
            );
            assert!(!classify_smtp_error_code(Some(code)));
        }

        // Connection / DNS / TLS / timeout errors carry no SMTP status code.
        assert!(!classify_smtp_error_code(None));
    }

    #[test]
    fn build_lettre_message_sets_threading_headers_and_sanitizes_newlines() {
        let config = ResolvedSmtpConfig {
            host: "smtp.example.com".to_string(),
            port: 587,
            security: SmtpSecurity::Starttls,
            username: Some("mailer".to_string()),
            password: Some("super-secret-password".to_string()),
            from_email: "noreply@example.com".to_string(),
            from_name: Some("kinet\r\nITSM".to_string()),
        };

        let debug_cfg = format!("{config:?}");
        assert!(!debug_cfg.contains("super-secret-password"));
        assert!(debug_cfg.contains("[REDACTED]"));

        let message = OutboundEmailMessage {
            to: "user@example.com".to_string(),
            subject: "[INQ-1] Hello\r\nInjected: evil".to_string(),
            body: "Line one\nLine two".to_string(),
            message_id: Some("<notif-1@example.com>\r\n".to_string()),
            in_reply_to: Some("<ticket-1@example.com>\r\n".to_string()),
            references: vec![
                "<root-1@example.com>\r\n".to_string(),
                "<ticket-1@example.com>".to_string(),
            ],
        };

        let built = build_lettre_message(&config, &message).expect("message should build");
        let raw = String::from_utf8(built.formatted()).expect("UTF-8 formatted message");

        assert!(raw.contains("From: kinetITSM <noreply@example.com>"));
        assert!(raw.contains("To: user@example.com"));
        assert!(raw.contains("Subject: [INQ-1] HelloInjected: evil"));
        assert!(raw.contains("Message-ID: <notif-1@example.com>"));
        assert!(raw.contains("In-Reply-To: <ticket-1@example.com>"));
        assert!(raw.contains("References: <root-1@example.com> <ticket-1@example.com>"));
        assert!(!raw.contains("\r\nInjected:"));
        assert!(raw.contains("Line one\r\nLine two") || raw.contains("Line one\nLine two"));
    }

    #[test]
    fn merged_smtp_validation_rules() {
        // Missing host while enabling fails.
        let mut no_host = sample_existing();
        no_host.host = None;
        let err = merge_and_validate_smtp(
            &no_host,
            UpdateSmtpSettingsRequest {
                enabled: Some(true),
                ..Default::default()
            },
        )
        .expect_err("enabled without host must fail");
        assert!(matches!(err.0, ApiError::Validation(_)));
        assert!(err.1.contains(&"host"));

        // Missing from_email while enabling fails.
        let mut no_from = sample_existing();
        no_from.from_email = None;
        let err = merge_and_validate_smtp(
            &no_from,
            UpdateSmtpSettingsRequest {
                enabled: Some(true),
                ..Default::default()
            },
        )
        .expect_err("enabled without from_email must fail");
        assert!(matches!(err.0, ApiError::Validation(_)));
        assert!(err.1.contains(&"from_email"));

        // Username without password while enabling fails.
        let mut no_pw = sample_existing();
        no_pw.password_ciphertext = None;
        let err = merge_and_validate_smtp(
            &no_pw,
            UpdateSmtpSettingsRequest {
                enabled: Some(true),
                ..Default::default()
            },
        )
        .expect_err("enabled with username and no password must fail");
        assert!(matches!(err.0, ApiError::Validation(_)));
        assert!(err.1.contains(&"password"));

        // Staging host/username/password while disabled succeeds even without from_email.
        let empty = ExistingSmtpState {
            enabled: false,
            host: None,
            port: 587,
            security: "starttls".to_string(),
            username: None,
            password_ciphertext: None,
            from_email: None,
            from_name: None,
        };
        let staged = merge_and_validate_smtp(
            &empty,
            UpdateSmtpSettingsRequest {
                enabled: Some(false),
                host: PatchField::Value("  relay.internal  ".to_string()),
                username: PatchField::Value("  user1  ".to_string()),
                password: PatchField::Value("secret".to_string()),
                ..Default::default()
            },
        )
        .expect("staging while disabled should succeed");
        assert!(!staged.enabled);
        assert_eq!(staged.host.as_deref(), Some("relay.internal"));
        assert_eq!(staged.username.as_deref(), Some("user1"));
        assert_eq!(
            staged.password_update,
            PasswordUpdate::Set("secret".to_string())
        );

        // Password Missing and Value("") preserve existing ciphertext; Null clears it.
        let existing = sample_existing();
        let keep_missing = merge_and_validate_smtp(
            &existing,
            UpdateSmtpSettingsRequest {
                password: PatchField::Missing,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(keep_missing.password_update, PasswordUpdate::Keep);

        let keep_empty = merge_and_validate_smtp(
            &existing,
            UpdateSmtpSettingsRequest {
                password: PatchField::Value(String::new()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(keep_empty.password_update, PasswordUpdate::Keep);

        let cleared = merge_and_validate_smtp(
            &existing,
            UpdateSmtpSettingsRequest {
                password: PatchField::Null,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(cleared.password_update, PasswordUpdate::Clear);

        // Clearing password while enabled with username fails.
        let mut enabled_existing = sample_existing();
        enabled_existing.enabled = true;
        let err = merge_and_validate_smtp(
            &enabled_existing,
            UpdateSmtpSettingsRequest {
                password: PatchField::Null,
                ..Default::default()
            },
        )
        .expect_err("clearing password while enabled with username must fail");
        assert!(matches!(err.0, ApiError::Validation(_)));
        assert!(err.1.contains(&"password"));

        // Invalid port and CR/LF in header fields fail.
        let err = merge_and_validate_smtp(
            &existing,
            UpdateSmtpSettingsRequest {
                port: Some(70_000),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.1.contains(&"port"));

        let err = merge_and_validate_smtp(
            &existing,
            UpdateSmtpSettingsRequest {
                from_name: PatchField::Value("bad\r\nname".to_string()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.1.contains(&"from_name"));

        // Blank string on non-password field clears it; invalid email fails.
        let cleared_name = merge_and_validate_smtp(
            &existing,
            UpdateSmtpSettingsRequest {
                from_name: PatchField::Value("   ".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(cleared_name.from_name, None);

        let err = merge_and_validate_smtp(
            &existing,
            UpdateSmtpSettingsRequest {
                from_email: PatchField::Value("not-an-email".to_string()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.1.contains(&"from_email"));

        assert_eq!(
            SMTP_SETTINGS_SINGLETON_ID.to_string(),
            "00000000-0000-0000-0000-000000000001"
        );
    }

    #[test]
    fn changing_smtp_target_or_weakening_security_requires_password_reentry_or_clear() {
        let mut existing = sample_existing();
        existing.security = "ssl".to_string();
        existing.port = 465;

        // Changing host while keeping stored password fails.
        let err = merge_and_validate_smtp(
            &existing,
            UpdateSmtpSettingsRequest {
                host: PatchField::Value("attacker.example".to_string()),
                ..Default::default()
            },
        )
        .expect_err("changing host with PasswordUpdate::Keep must fail");
        assert!(matches!(err.0, ApiError::Validation(_)));
        assert!(err.1.contains(&"password"));

        // Changing port while keeping stored password fails.
        let err = merge_and_validate_smtp(
            &existing,
            UpdateSmtpSettingsRequest {
                port: Some(2525),
                ..Default::default()
            },
        )
        .expect_err("changing port with PasswordUpdate::Keep must fail");
        assert!(err.1.contains(&"password"));

        // Changing username while keeping stored password fails.
        let err = merge_and_validate_smtp(
            &existing,
            UpdateSmtpSettingsRequest {
                username: PatchField::Value("other-user".to_string()),
                ..Default::default()
            },
        )
        .expect_err("changing username with PasswordUpdate::Keep must fail");
        assert!(err.1.contains(&"password"));

        // Weakening security (ssl -> starttls, ssl -> none, starttls -> none) fails.
        for weaker in [SmtpSecurity::Starttls, SmtpSecurity::None] {
            let err = merge_and_validate_smtp(
                &existing,
                UpdateSmtpSettingsRequest {
                    security: Some(weaker),
                    ..Default::default()
                },
            )
            .expect_err("weakening security with PasswordUpdate::Keep must fail");
            assert!(err.1.contains(&"password"));
        }

        // Strengthening security (starttls -> ssl) with same host/port/username is allowed.
        let starttls_existing = sample_existing();
        let strengthened = merge_and_validate_smtp(
            &starttls_existing,
            UpdateSmtpSettingsRequest {
                security: Some(SmtpSecurity::Ssl),
                ..Default::default()
            },
        )
        .expect("strengthening security without target change should succeed");
        assert_eq!(strengthened.security, SmtpSecurity::Ssl);
        assert_eq!(strengthened.password_update, PasswordUpdate::Keep);

        // Changing host + supplying a fresh password succeeds.
        let reentered = merge_and_validate_smtp(
            &existing,
            UpdateSmtpSettingsRequest {
                host: PatchField::Value("new-relay.example.com".to_string()),
                port: Some(587),
                security: Some(SmtpSecurity::Starttls),
                username: PatchField::Value("new-mailer".to_string()),
                password: PatchField::Value("fresh-password".to_string()),
                ..Default::default()
            },
        )
        .expect("changing target with fresh password should succeed");
        assert_eq!(reentered.host.as_deref(), Some("new-relay.example.com"));
        assert_eq!(
            reentered.password_update,
            PasswordUpdate::Set("fresh-password".to_string())
        );

        // Changing host + explicitly clearing password (while disabled or clearing username) succeeds.
        let cleared = merge_and_validate_smtp(
            &existing,
            UpdateSmtpSettingsRequest {
                host: PatchField::Value("open-relay.internal".to_string()),
                port: Some(25),
                security: Some(SmtpSecurity::None),
                username: PatchField::Null,
                password: PatchField::Null,
                ..Default::default()
            },
        )
        .expect("changing target while clearing password should succeed");
        assert_eq!(cleared.password_update, PasswordUpdate::Clear);

        // When no password is stored, changing host/port/security succeeds without password.
        let mut no_pw = existing.clone();
        no_pw.password_ciphertext = None;
        no_pw.username = None;
        let ok_no_pw = merge_and_validate_smtp(
            &no_pw,
            UpdateSmtpSettingsRequest {
                host: PatchField::Value("other.example.com".to_string()),
                port: Some(25),
                security: Some(SmtpSecurity::None),
                ..Default::default()
            },
        )
        .expect("changing target with no stored password should succeed");
        assert_eq!(ok_no_pw.host.as_deref(), Some("other.example.com"));
    }

    #[tokio::test]
    async fn lettre_email_sender_opens_all_security_modes() {
        let sender = LettreEmailSender;
        for (security, port) in [
            (SmtpSecurity::None, 25),
            (SmtpSecurity::Starttls, 587),
            (SmtpSecurity::Ssl, 465),
        ] {
            let config = ResolvedSmtpConfig {
                host: "smtp.example.com".to_string(),
                port,
                security,
                username: Some("mailer".to_string()),
                password: Some("secret".to_string()),
                from_email: "noreply@example.com".to_string(),
                from_name: None,
            };
            sender
                .open_session(&config)
                .await
                .unwrap_or_else(|err| panic!("open_session failed for {security:?}: {err}"));
        }
    }

    #[tokio::test]
    async fn lettre_session_times_out_on_stalled_server() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind stalled listener");
        let port = listener.local_addr().expect("listener addr").port();

        // Accept the TCP connection and keep it open without sending a 220 SMTP banner.
        let _server = tokio::spawn(async move {
            if let Ok((_sock, _)) = listener.accept().await {
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
        });

        let config = ResolvedSmtpConfig {
            host: "127.0.0.1".to_string(),
            port,
            security: SmtpSecurity::None,
            username: None,
            password: None,
            from_email: "noreply@example.com".to_string(),
            from_name: None,
        };
        let session =
            LettreEmailSession::open(&config, Duration::from_millis(150)).expect("open session");
        let message = OutboundEmailMessage {
            to: "user@example.com".to_string(),
            subject: "Timeout check".to_string(),
            body: "Body".to_string(),
            message_id: None,
            in_reply_to: None,
            references: Vec::new(),
        };

        let err = tokio::time::timeout(Duration::from_secs(1), session.send(&message))
            .await
            .expect("session.send must respect send_timeout instead of hanging")
            .expect_err("stalled server must return an error");
        assert!(!err.permanent, "timeout error must be transient: {err:?}");
        assert!(
            err.reason.contains("timed out"),
            "expected timeout reason, got: {}",
            err.reason
        );
    }
}
