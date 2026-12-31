use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use axum::http::{HeaderName, HeaderValue, Uri};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("missing required environment variable: {0}")]
    MissingEnv(&'static str),
    #[error("invalid value for environment variable {name}: {reason}")]
    InvalidValue { name: &'static str, reason: String },
}

/// Runtime configuration loaded from environment variables.
#[derive(Clone)]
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
    /// Maximum Decision API suggestion evaluations per tenant per minute (`SUGGESTIONS_MAX_PER_TENANT_PER_MINUTE`, default `30`).
    pub suggestions_max_per_tenant_per_minute: usize,
    /// Optional S3-compatible attachment storage configuration (`None` disables attachments).
    pub storage: Option<StorageConfig>,
    /// Maximum accepted attachment size in bytes (`ATTACHMENT_MAX_BYTES`, default 1 GiB).
    pub attachment_max_bytes: u64,
    /// Fixed part size in bytes used for chunked multipart attachment uploads (5 MiB).
    pub attachment_part_bytes: u64,
    /// Maximum number of concurrent attachment upload requests (`ATTACHMENT_UPLOAD_CONCURRENCY`, default 4).
    pub attachment_upload_concurrency: usize,
    /// Maximum number of concurrent attachment upload requests per user (`ATTACHMENT_UPLOAD_PER_USER_CONCURRENCY`, default 2).
    pub attachment_upload_per_user_concurrency: usize,
    /// Maximum number of concurrent attachment upload requests per tenant (`ATTACHMENT_UPLOAD_PER_TENANT_CONCURRENCY`, default 2).
    pub attachment_upload_per_tenant_concurrency: usize,
    /// Maximum idle gap between consecutive chunks of an attachment upload body (`ATTACHMENT_UPLOAD_IDLE_TIMEOUT_SECS`, default 15s).
    pub attachment_upload_idle_timeout: Duration,
    /// Maximum total duration for reading an attachment upload body (`ATTACHMENT_UPLOAD_TOTAL_TIMEOUT_SECS`, default 120s).
    pub attachment_upload_total_timeout: Duration,
    /// Per-tenant stored attachment byte quota across saved attachments and active upload sessions (`TENANT_MAX_ATTACHMENT_BYTES`, default 5 GiB).
    pub tenant_max_attachment_bytes: u64,
    /// Maximum number of active open multipart upload sessions per user (`MAX_OPEN_UPLOAD_SESSIONS_PER_USER`, default 5).
    pub max_open_upload_sessions_per_user: i64,
    /// Maximum number of concurrent Argon2id password hash/verify operations (`PASSWORD_HASH_MAX_CONCURRENT`, default 4).
    pub password_hash_max_concurrent: usize,
    /// Maximum wait in milliseconds to acquire a password hashing concurrency permit (`PASSWORD_HASH_ACQUIRE_TIMEOUT_MS`, default 3000).
    pub password_hash_acquire_timeout_ms: u64,
    /// Failed login attempt tracking, progressive lockout, and proxy IP extraction settings.
    pub login_rate_limit: LoginRateLimitConfig,
    /// Optional application origin used to build deep links and `Message-ID` domains, and whose
    /// subdomains are the tenants' own addresses (`APP_BASE_URL`).
    ///
    /// Also the OAuth issuer and the origin of the MCP endpoint, which is off without it.
    pub app_base_url: Option<String>,
    /// Hosts whose OAuth client metadata documents are trusted, i.e. which MCP clients may connect
    /// (`MCP_CLIENT_HOSTS`, comma-separated, default `claude.ai`).
    pub mcp_client_hosts: Vec<String>,
    /// Whether visitors may create their own tenant (`SIGNUP_ENABLED`, default `false`). Also
    /// needs `app_base_url` and working SMTP settings.
    pub signup_enabled: bool,
    /// Most tenants the deployment may hold, counting inactive ones and the default one
    /// (`MAX_TENANTS`, `None` is no limit).
    pub max_tenants: Option<i64>,
    /// Maximum sign-up confirmation emails sent across the deployment per hour
    /// (`SIGNUP_MAX_EMAILS_PER_HOUR`, default `60`).
    pub signup_max_emails_per_hour: i64,
    /// Maximum sign-up confirmation emails sent per client IP per hour
    /// (`SIGNUP_MAX_PER_IP_PER_HOUR`, default `10`).
    pub signup_max_per_ip_per_hour: i64,
    /// Maximum completed self-service sign-ups per canonical email address per 24 hours
    /// (`SIGNUP_MAX_COMPLETED_PER_EMAIL_PER_DAY`, default `3`).
    pub signup_max_completed_per_email_per_day: i64,
    /// Optional primary AES-256-GCM key from `SECRET_ENCRYPTION_KEY` (redacted in `Debug` output).
    pub secret_encryption_key: Option<String>,
    /// Path to the persistent master key file (`SECRET_KEY_FILE`, default `.secret_key`).
    pub secret_key_file: PathBuf,
    /// Optional previous AES-256-GCM keys from `SECRET_ENCRYPTION_KEY_FALLBACKS` (redacted in `Debug` output).
    pub secret_encryption_key_fallbacks: Vec<String>,
    /// Raw trimmed startup overrides parsed from `SMTP_*` environment variables.
    pub smtp_overrides: SmtpEnvOverrides,
    /// Raw trimmed startup overrides parsed from `CAPTCHA_*` environment variables.
    pub captcha_overrides: CaptchaEnvOverrides,
    /// Background email outbox delivery worker tunables.
    pub email_worker: EmailWorkerConfig,
    /// Maximum number of CRUD operations accepted in a single `POST /api/v1/sync/upload` batch (`SYNC_MAX_OPS_PER_BATCH`, default `500`).
    pub sync_max_ops_per_batch: usize,
    /// Maximum number of tickets a single tenant may store (`TENANT_MAX_TICKETS`, default `50000`).
    pub tenant_max_tickets: i64,
    /// Maximum number of comments allowed on a single ticket (`TENANT_MAX_COMMENTS_PER_TICKET`, default `2000`).
    pub tenant_max_comments_per_ticket: i64,
    /// Maximum number of user accounts a single tenant may hold (`TENANT_MAX_USERS`, default `1000`).
    pub tenant_max_users: i64,
    /// PostgreSQL `statement_timeout` in milliseconds applied to every pool connection (`DB_STATEMENT_TIMEOUT_MS`, default `15000`; `0` disables).
    pub db_statement_timeout_ms: u64,
    /// Maximum number of recipients notified by a single ticket event (`NOTIFICATION_MAX_RECIPIENTS_PER_EVENT`, default `200`).
    pub notification_max_recipients_per_event: usize,
    /// Days to retain in-app notification rows before scheduled cleanup (`NOTIFICATION_RETENTION_DAYS`, default `90`).
    pub notification_retention_days: i64,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("database_url", &self.database_url)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("jwt_issuer", &self.jwt_issuer)
            .field("jwt_access_ttl_secs", &self.jwt_access_ttl_secs)
            .field("refresh_ttl_days", &self.refresh_ttl_days)
            .field("jwt_private_key_pem", &self.jwt_private_key_pem)
            .field("jwt_public_key_pem", &self.jwt_public_key_pem)
            .field(
                "jwt_secondary_public_key_pem",
                &self.jwt_secondary_public_key_pem,
            )
            .field("cookie_secure", &self.cookie_secure)
            .field("archive_after_days", &self.archive_after_days)
            .field("cors_allowed_origins", &self.cors_allowed_origins)
            .field("decision_api", &self.decision_api)
            .field(
                "suggestions_max_per_tenant_per_minute",
                &self.suggestions_max_per_tenant_per_minute,
            )
            .field("storage", &self.storage)
            .field("attachment_max_bytes", &self.attachment_max_bytes)
            .field("attachment_part_bytes", &self.attachment_part_bytes)
            .field(
                "attachment_upload_concurrency",
                &self.attachment_upload_concurrency,
            )
            .field(
                "attachment_upload_per_user_concurrency",
                &self.attachment_upload_per_user_concurrency,
            )
            .field(
                "attachment_upload_per_tenant_concurrency",
                &self.attachment_upload_per_tenant_concurrency,
            )
            .field(
                "attachment_upload_idle_timeout",
                &self.attachment_upload_idle_timeout,
            )
            .field(
                "attachment_upload_total_timeout",
                &self.attachment_upload_total_timeout,
            )
            .field(
                "tenant_max_attachment_bytes",
                &self.tenant_max_attachment_bytes,
            )
            .field(
                "max_open_upload_sessions_per_user",
                &self.max_open_upload_sessions_per_user,
            )
            .field(
                "password_hash_max_concurrent",
                &self.password_hash_max_concurrent,
            )
            .field(
                "password_hash_acquire_timeout_ms",
                &self.password_hash_acquire_timeout_ms,
            )
            .field("login_rate_limit", &self.login_rate_limit)
            .field("app_base_url", &self.app_base_url)
            .field("mcp_client_hosts", &self.mcp_client_hosts)
            .field("signup_enabled", &self.signup_enabled)
            .field("max_tenants", &self.max_tenants)
            .field(
                "signup_max_emails_per_hour",
                &self.signup_max_emails_per_hour,
            )
            .field(
                "signup_max_per_ip_per_hour",
                &self.signup_max_per_ip_per_hour,
            )
            .field(
                "signup_max_completed_per_email_per_day",
                &self.signup_max_completed_per_email_per_day,
            )
            .field(
                "secret_encryption_key",
                &self.secret_encryption_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("secret_key_file", &self.secret_key_file)
            .field(
                "secret_encryption_key_fallbacks",
                &if self.secret_encryption_key_fallbacks.is_empty() {
                    "[]".to_string()
                } else {
                    format!("[REDACTED; {}]", self.secret_encryption_key_fallbacks.len())
                },
            )
            .field("smtp_overrides", &self.smtp_overrides)
            .field("captcha_overrides", &self.captcha_overrides)
            .field("email_worker", &self.email_worker)
            .field("sync_max_ops_per_batch", &self.sync_max_ops_per_batch)
            .field("tenant_max_tickets", &self.tenant_max_tickets)
            .field(
                "tenant_max_comments_per_ticket",
                &self.tenant_max_comments_per_ticket,
            )
            .field("tenant_max_users", &self.tenant_max_users)
            .field("db_statement_timeout_ms", &self.db_statement_timeout_ms)
            .field(
                "notification_max_recipients_per_event",
                &self.notification_max_recipients_per_event,
            )
            .field(
                "notification_retention_days",
                &self.notification_retention_days,
            )
            .finish()
    }
}

/// Raw trimmed startup overrides read from `SMTP_*` environment variables.
///
/// Values are kept unparsed so startup application can validate and log field names gracefully
/// without crashing server boot.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SmtpEnvOverrides {
    /// Raw `SMTP_ENABLED` value.
    pub enabled: Option<String>,
    /// Raw `SMTP_HOST` value.
    pub host: Option<String>,
    /// Raw `SMTP_PORT` value.
    pub port: Option<String>,
    /// Raw `SMTP_SECURITY` value.
    pub security: Option<String>,
    /// Raw `SMTP_USERNAME` value.
    pub username: Option<String>,
    /// Raw `SMTP_PASSWORD` value (redacted in `Debug` output).
    pub password: Option<String>,
    /// Raw `SMTP_FROM_EMAIL` value.
    pub from_email: Option<String>,
    /// Raw `SMTP_FROM_NAME` value.
    pub from_name: Option<String>,
}

impl fmt::Debug for SmtpEnvOverrides {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SmtpEnvOverrides")
            .field("enabled", &self.enabled)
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

/// Raw trimmed startup overrides read from `CAPTCHA_*` environment variables.
///
/// Values are kept unparsed so startup application can validate and log field names gracefully
/// without crashing server boot.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CaptchaEnvOverrides {
    /// Raw `CAPTCHA_PROVIDER` value.
    pub provider: Option<String>,
    /// Raw `CAPTCHA_SITE_KEY` value.
    pub site_key: Option<String>,
    /// Raw `CAPTCHA_SECRET_KEY` value (redacted in `Debug` output).
    pub secret_key: Option<String>,
    /// Raw `CAPTCHA_PROJECT_ID` value.
    pub project_id: Option<String>,
    /// Raw `CAPTCHA_RECAPTCHA_MODE` value.
    pub recaptcha_mode: Option<String>,
    /// Raw `CAPTCHA_MIN_SCORE` value.
    pub min_score: Option<String>,
}

impl fmt::Debug for CaptchaEnvOverrides {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CaptchaEnvOverrides")
            .field("provider", &self.provider)
            .field("site_key", &self.site_key)
            .field(
                "secret_key",
                &self.secret_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("project_id", &self.project_id)
            .field("recaptcha_mode", &self.recaptcha_mode)
            .field("min_score", &self.min_score)
            .finish()
    }
}

/// Runtime tunables for the HA-safe outbound email delivery worker and enqueue quotas.
#[derive(Debug, Clone, PartialEq)]
pub struct EmailWorkerConfig {
    /// Run the email delivery worker inside `kinet-api serve` (`EMAIL_WORKER_IN_PROCESS`, default `true`).
    pub in_process: bool,
    /// Maximum messages per second sent to the SMTP relay (`EMAIL_SEND_RATE_PER_SECOND`, `0.05..=100.0`).
    pub rate_per_second: f64,
    /// Maximum outbox rows claimed per drain pass (`EMAIL_QUEUE_BATCH_SIZE`, `1..=500`).
    pub batch_size: i64,
    /// Sleep interval in seconds between drain passes and advisory-lock retries (`EMAIL_QUEUE_POLL_INTERVAL_SECONDS`, `0.5..=300.0`).
    pub poll_interval_secs: f64,
    /// Delivery attempts before transient failures become dead letters (`EMAIL_MAX_ATTEMPTS`, `1..=50`).
    pub max_attempts: i32,
    /// Days to retain `sent` outbox rows before auto-purge (`EMAIL_SENT_RETENTION_DAYS`, `1..=3650`).
    pub sent_retention_days: i32,
    /// Maximum outbound emails enqueued per tenant in a rolling 24-hour window (`EMAIL_MAX_PER_TENANT_PER_DAY`, `1..=1000000`, default `500`).
    pub max_per_tenant_per_day: i64,
    /// Maximum outbound emails enqueued per recipient address in a rolling 24-hour window (`EMAIL_MAX_PER_RECIPIENT_PER_DAY`, `1..=100000`, default `50`).
    pub max_per_recipient_per_day: i64,
    /// Maximum `pending` outbox rows allowed per tenant at any time (`EMAIL_MAX_PENDING_PER_TENANT`, `1..=1000000`, default `500`).
    pub max_pending_per_tenant: i64,
}

impl Default for EmailWorkerConfig {
    fn default() -> Self {
        Self {
            in_process: DEFAULT_EMAIL_WORKER_IN_PROCESS,
            rate_per_second: DEFAULT_EMAIL_SEND_RATE_PER_SECOND,
            batch_size: DEFAULT_EMAIL_QUEUE_BATCH_SIZE,
            poll_interval_secs: DEFAULT_EMAIL_QUEUE_POLL_INTERVAL_SECONDS,
            max_attempts: DEFAULT_EMAIL_MAX_ATTEMPTS,
            sent_retention_days: DEFAULT_EMAIL_SENT_RETENTION_DAYS,
            max_per_tenant_per_day: DEFAULT_EMAIL_MAX_PER_TENANT_PER_DAY,
            max_per_recipient_per_day: DEFAULT_EMAIL_MAX_PER_RECIPIENT_PER_DAY,
            max_pending_per_tenant: DEFAULT_EMAIL_MAX_PENDING_PER_TENANT,
        }
    }
}

/// Default path for the persistent secret encryption key file.
pub const DEFAULT_SECRET_KEY_FILE: &str = ".secret_key";

/// Default flag controlling whether the email worker runs inside `kinet-api serve`.
pub const DEFAULT_EMAIL_WORKER_IN_PROCESS: bool = true;

/// Default SMTP delivery pacing rate in messages per second.
pub const DEFAULT_EMAIL_SEND_RATE_PER_SECOND: f64 = 5.0;

/// Default number of outbox rows claimed per worker drain pass.
pub const DEFAULT_EMAIL_QUEUE_BATCH_SIZE: i64 = 20;

/// Default sleep interval in seconds between email worker drain passes.
pub const DEFAULT_EMAIL_QUEUE_POLL_INTERVAL_SECONDS: f64 = 5.0;

/// Default maximum delivery attempts before marking an outbox row `failed`.
pub const DEFAULT_EMAIL_MAX_ATTEMPTS: i32 = 9;

/// Default retention period in days for delivered (`sent`) outbox rows.
pub const DEFAULT_EMAIL_SENT_RETENTION_DAYS: i32 = 30;

/// Default maximum outbound emails enqueued per tenant in a rolling 24-hour window.
pub const DEFAULT_EMAIL_MAX_PER_TENANT_PER_DAY: i64 = 500;

/// Default maximum outbound emails enqueued per recipient address in a rolling 24-hour window.
pub const DEFAULT_EMAIL_MAX_PER_RECIPIENT_PER_DAY: i64 = 50;

/// Default maximum pending outbox rows allowed per tenant at any time.
pub const DEFAULT_EMAIL_MAX_PENDING_PER_TENANT: i64 = 500;

/// Default maximum operations allowed per `POST /api/v1/sync/upload` batch.
pub const DEFAULT_SYNC_MAX_OPS_PER_BATCH: usize = 500;

/// Default maximum number of tickets allowed per tenant.
pub const DEFAULT_TENANT_MAX_TICKETS: i64 = 50_000;

/// Default maximum number of comments allowed on a single ticket.
pub const DEFAULT_TENANT_MAX_COMMENTS_PER_TICKET: i64 = 2_000;

/// Default maximum number of user accounts allowed per tenant.
pub const DEFAULT_TENANT_MAX_USERS: i64 = 1_000;

/// Default PostgreSQL `statement_timeout` in milliseconds applied to every pool connection.
pub const DEFAULT_DB_STATEMENT_TIMEOUT_MS: u64 = 15_000;

/// Default maximum number of notification recipients fan-out per single ticket event.
pub const DEFAULT_NOTIFICATION_MAX_RECIPIENTS_PER_EVENT: usize = 200;

/// Default retention period in days for in-app `notifications` rows.
pub const DEFAULT_NOTIFICATION_RETENTION_DAYS: i64 = 90;

/// Build PostgreSQL connection options from `database_url`, applying `statement_timeout`
/// (in milliseconds) on every session when `statement_timeout_ms > 0`.
pub fn build_pg_connect_options(
    database_url: &str,
    statement_timeout_ms: u64,
) -> Result<sqlx::postgres::PgConnectOptions, sqlx::Error> {
    let mut opts = sqlx::postgres::PgConnectOptions::from_str(database_url)?;
    if statement_timeout_ms > 0 {
        opts = opts.options([("statement_timeout", statement_timeout_ms.to_string())]);
    }
    Ok(opts)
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

/// Default maximum number of concurrent attachment upload requests held by a single user.
pub const DEFAULT_ATTACHMENT_UPLOAD_PER_USER_CONCURRENCY: usize = 2;

/// Default maximum number of concurrent attachment upload requests held by a single tenant.
pub const DEFAULT_ATTACHMENT_UPLOAD_PER_TENANT_CONCURRENCY: usize = 2;

/// Default per-chunk idle timeout in seconds while receiving an attachment upload body.
pub const DEFAULT_ATTACHMENT_UPLOAD_IDLE_TIMEOUT_SECS: u64 = 15;

/// Default total deadline in seconds for receiving an attachment upload body.
pub const DEFAULT_ATTACHMENT_UPLOAD_TOTAL_TIMEOUT_SECS: u64 = 120;

/// Default per-tenant stored attachment quota in bytes (5 GiB).
pub const DEFAULT_TENANT_MAX_ATTACHMENT_BYTES: u64 = 5 * 1024 * 1024 * 1024;

/// Default maximum number of active open multipart upload sessions per user.
pub const DEFAULT_MAX_OPEN_UPLOAD_SESSIONS_PER_USER: i64 = 5;

/// Default maximum number of concurrent Argon2id password hash/verify operations.
pub const DEFAULT_PASSWORD_HASH_MAX_CONCURRENT: usize = 4;

/// Default wait timeout in milliseconds for acquiring a password hashing concurrency permit.
pub const DEFAULT_PASSWORD_HASH_ACQUIRE_TIMEOUT_MS: u64 = 3_000;

/// Default failed login threshold per account before temporary lockout begins.
pub const DEFAULT_LOGIN_MAX_FAILED_ATTEMPTS: i32 = 5;

/// Default failed login threshold per client IP before temporary lockout begins.
pub const DEFAULT_LOGIN_IP_MAX_FAILED_ATTEMPTS: i32 = 20;

/// Default sliding/reset window in seconds for counting failed login attempts (15 minutes).
pub const DEFAULT_LOGIN_ATTEMPT_WINDOW_SECS: i64 = 900;

/// Default initial lockout duration in seconds upon hitting the failure threshold (1 minute).
pub const DEFAULT_LOGIN_LOCKOUT_BASE_SECS: i64 = 60;

/// Default maximum lockout duration in seconds for progressive exponential backoff (1 hour).
pub const DEFAULT_LOGIN_LOCKOUT_MAX_SECS: i64 = 3_600;

/// Default number of trusted reverse-proxy hops (`0` ignores forwarding headers and uses peer IP).
pub const DEFAULT_TRUSTED_PROXY_HOPS: usize = 0;

/// Runtime tunables for PostgreSQL-backed login brute-force protection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginRateLimitConfig {
    /// Failed login attempts per account before lockout starts (`LOGIN_MAX_FAILED_ATTEMPTS`, `1..=100`).
    pub account_max_attempts: i32,
    /// Failed login attempts per client IP before lockout starts (`LOGIN_IP_MAX_FAILED_ATTEMPTS`, `1..=1000`).
    pub ip_max_attempts: i32,
    /// Window in seconds for tracking failed attempts (`LOGIN_ATTEMPT_WINDOW_SECS`, `60..=86400`).
    pub window_secs: i64,
    /// Initial lockout duration in seconds (`LOGIN_LOCKOUT_BASE_SECS`, `1..=86400`).
    pub lockout_base_secs: i64,
    /// Maximum progressive lockout duration in seconds (`LOGIN_LOCKOUT_MAX_SECS`, `lockout_base_secs..=86400`).
    pub lockout_max_secs: i64,
    /// Number of trusted reverse-proxy hops when extracting client IP (`TRUSTED_PROXY_HOPS`, `0..=10`).
    pub trusted_proxy_hops: usize,
}

impl Default for LoginRateLimitConfig {
    fn default() -> Self {
        Self {
            account_max_attempts: DEFAULT_LOGIN_MAX_FAILED_ATTEMPTS,
            ip_max_attempts: DEFAULT_LOGIN_IP_MAX_FAILED_ATTEMPTS,
            window_secs: DEFAULT_LOGIN_ATTEMPT_WINDOW_SECS,
            lockout_base_secs: DEFAULT_LOGIN_LOCKOUT_BASE_SECS,
            lockout_max_secs: DEFAULT_LOGIN_LOCKOUT_MAX_SECS,
            trusted_proxy_hops: DEFAULT_TRUSTED_PROXY_HOPS,
        }
    }
}

/// Default host of trusted MCP client metadata documents: that of Claude and Claude Code.
const DEFAULT_MCP_CLIENT_HOSTS: &str = "claude.ai";
/// Default maximum sign-up confirmation emails sent across the deployment per hour.
pub const DEFAULT_SIGNUP_MAX_EMAILS_PER_HOUR: i64 = 60;

/// Default maximum sign-up confirmation emails sent per client IP per hour.
pub const DEFAULT_SIGNUP_MAX_PER_IP_PER_HOUR: i64 = 10;

/// Default maximum completed self-service sign-ups per canonical email address per 24 hours.
pub const DEFAULT_SIGNUP_MAX_COMPLETED_PER_EMAIL_PER_DAY: i64 = 3;

/// Default maximum Decision API suggestion requests allowed per tenant per minute.
pub const DEFAULT_SUGGESTIONS_MAX_PER_TENANT_PER_MINUTE: usize = 30;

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
        let suggestions_max_per_tenant_per_minute = parse_or_default(
            &lookup,
            "SUGGESTIONS_MAX_PER_TENANT_PER_MINUTE",
            DEFAULT_SUGGESTIONS_MAX_PER_TENANT_PER_MINUTE,
        )?;
        if !(1..=10_000).contains(&suggestions_max_per_tenant_per_minute) {
            return Err(ConfigError::InvalidValue {
                name: "SUGGESTIONS_MAX_PER_TENANT_PER_MINUTE",
                reason: "must be between 1 and 10000".to_string(),
            });
        }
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
        let attachment_upload_per_user_concurrency = parse_or_default(
            &lookup,
            "ATTACHMENT_UPLOAD_PER_USER_CONCURRENCY",
            DEFAULT_ATTACHMENT_UPLOAD_PER_USER_CONCURRENCY,
        )?;
        if !(1..=32).contains(&attachment_upload_per_user_concurrency) {
            return Err(ConfigError::InvalidValue {
                name: "ATTACHMENT_UPLOAD_PER_USER_CONCURRENCY",
                reason: "must be between 1 and 32".to_string(),
            });
        }
        let attachment_upload_per_tenant_concurrency = parse_or_default(
            &lookup,
            "ATTACHMENT_UPLOAD_PER_TENANT_CONCURRENCY",
            DEFAULT_ATTACHMENT_UPLOAD_PER_TENANT_CONCURRENCY,
        )?;
        if !(1..=32).contains(&attachment_upload_per_tenant_concurrency) {
            return Err(ConfigError::InvalidValue {
                name: "ATTACHMENT_UPLOAD_PER_TENANT_CONCURRENCY",
                reason: "must be between 1 and 32".to_string(),
            });
        }
        let attachment_upload_idle_timeout_secs = parse_or_default(
            &lookup,
            "ATTACHMENT_UPLOAD_IDLE_TIMEOUT_SECS",
            DEFAULT_ATTACHMENT_UPLOAD_IDLE_TIMEOUT_SECS,
        )?;
        if !(1..=600).contains(&attachment_upload_idle_timeout_secs) {
            return Err(ConfigError::InvalidValue {
                name: "ATTACHMENT_UPLOAD_IDLE_TIMEOUT_SECS",
                reason: "must be between 1 and 600 seconds".to_string(),
            });
        }
        let attachment_upload_total_timeout_secs = parse_or_default(
            &lookup,
            "ATTACHMENT_UPLOAD_TOTAL_TIMEOUT_SECS",
            DEFAULT_ATTACHMENT_UPLOAD_TOTAL_TIMEOUT_SECS,
        )?;
        if !(1..=3600).contains(&attachment_upload_total_timeout_secs)
            || attachment_upload_total_timeout_secs < attachment_upload_idle_timeout_secs
        {
            return Err(ConfigError::InvalidValue {
                name: "ATTACHMENT_UPLOAD_TOTAL_TIMEOUT_SECS",
                reason: format!(
                    "must be between {attachment_upload_idle_timeout_secs} and 3600 seconds"
                ),
            });
        }
        let tenant_max_attachment_bytes =
            match parse_optional::<_, u64>(&lookup, "TENANT_MAX_ATTACHMENT_BYTES")? {
                None | Some(0) => DEFAULT_TENANT_MAX_ATTACHMENT_BYTES,
                Some(bytes) if bytes <= i64::MAX as u64 => bytes,
                Some(_) => {
                    return Err(ConfigError::InvalidValue {
                        name: "TENANT_MAX_ATTACHMENT_BYTES",
                        reason: format!("must be at most {} bytes", i64::MAX),
                    });
                }
            };
        let max_open_upload_sessions_per_user = parse_or_default(
            &lookup,
            "MAX_OPEN_UPLOAD_SESSIONS_PER_USER",
            DEFAULT_MAX_OPEN_UPLOAD_SESSIONS_PER_USER,
        )?;
        if !(1..=100).contains(&max_open_upload_sessions_per_user) {
            return Err(ConfigError::InvalidValue {
                name: "MAX_OPEN_UPLOAD_SESSIONS_PER_USER",
                reason: "must be between 1 and 100".to_string(),
            });
        }
        let password_hash_max_concurrent = parse_or_default(
            &lookup,
            "PASSWORD_HASH_MAX_CONCURRENT",
            DEFAULT_PASSWORD_HASH_MAX_CONCURRENT,
        )?;
        if !(1..=32).contains(&password_hash_max_concurrent) {
            return Err(ConfigError::InvalidValue {
                name: "PASSWORD_HASH_MAX_CONCURRENT",
                reason: "must be between 1 and 32".to_string(),
            });
        }
        let password_hash_acquire_timeout_ms = parse_or_default(
            &lookup,
            "PASSWORD_HASH_ACQUIRE_TIMEOUT_MS",
            DEFAULT_PASSWORD_HASH_ACQUIRE_TIMEOUT_MS,
        )?;
        if !(100..=30_000).contains(&password_hash_acquire_timeout_ms) {
            return Err(ConfigError::InvalidValue {
                name: "PASSWORD_HASH_ACQUIRE_TIMEOUT_MS",
                reason: "must be between 100 and 30000 milliseconds".to_string(),
            });
        }
        let login_rate_limit = parse_login_rate_limit(&lookup)?;

        let app_base_url = parse_app_base_url(&lookup)?;
        let mcp_client_hosts = optional_non_empty(&lookup, "MCP_CLIENT_HOSTS")
            .unwrap_or_else(|| DEFAULT_MCP_CLIENT_HOSTS.to_string())
            .split(',')
            .map(|host| host.trim().to_ascii_lowercase())
            .filter(|host| !host.is_empty())
            .collect();
        let signup_enabled = parse_or_default(&lookup, "SIGNUP_ENABLED", false)?;
        let max_tenants: Option<i64> = parse_optional(&lookup, "MAX_TENANTS")?;
        if max_tenants.is_some_and(|limit| limit < 1) {
            return Err(ConfigError::InvalidValue {
                name: "MAX_TENANTS",
                reason: "must be at least 1".to_string(),
            });
        }
        let signup_max_emails_per_hour = parse_or_default(
            &lookup,
            "SIGNUP_MAX_EMAILS_PER_HOUR",
            DEFAULT_SIGNUP_MAX_EMAILS_PER_HOUR,
        )?;
        if signup_max_emails_per_hour < 1 {
            return Err(ConfigError::InvalidValue {
                name: "SIGNUP_MAX_EMAILS_PER_HOUR",
                reason: "must be at least 1".to_string(),
            });
        }
        let signup_max_per_ip_per_hour = parse_or_default(
            &lookup,
            "SIGNUP_MAX_PER_IP_PER_HOUR",
            DEFAULT_SIGNUP_MAX_PER_IP_PER_HOUR,
        )?;
        if signup_max_per_ip_per_hour < 1 {
            return Err(ConfigError::InvalidValue {
                name: "SIGNUP_MAX_PER_IP_PER_HOUR",
                reason: "must be at least 1".to_string(),
            });
        }
        let signup_max_completed_per_email_per_day = parse_or_default(
            &lookup,
            "SIGNUP_MAX_COMPLETED_PER_EMAIL_PER_DAY",
            DEFAULT_SIGNUP_MAX_COMPLETED_PER_EMAIL_PER_DAY,
        )?;
        if signup_max_completed_per_email_per_day < 1 {
            return Err(ConfigError::InvalidValue {
                name: "SIGNUP_MAX_COMPLETED_PER_EMAIL_PER_DAY",
                reason: "must be at least 1".to_string(),
            });
        }
        let secret_encryption_key = optional_non_empty(&lookup, "SECRET_ENCRYPTION_KEY");
        let secret_key_file = optional_non_empty(&lookup, "SECRET_KEY_FILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_SECRET_KEY_FILE));
        let secret_encryption_key_fallbacks =
            optional_non_empty(&lookup, "SECRET_ENCRYPTION_KEY_FALLBACKS")
                .map(|raw| {
                    raw.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
        let smtp_overrides = SmtpEnvOverrides {
            enabled: optional_non_empty(&lookup, "SMTP_ENABLED"),
            host: optional_non_empty(&lookup, "SMTP_HOST"),
            port: optional_non_empty(&lookup, "SMTP_PORT"),
            security: optional_non_empty(&lookup, "SMTP_SECURITY"),
            username: optional_non_empty(&lookup, "SMTP_USERNAME"),
            password: optional_non_blank_untrimmed(&lookup, "SMTP_PASSWORD"),
            from_email: optional_non_empty(&lookup, "SMTP_FROM_EMAIL"),
            from_name: optional_non_empty(&lookup, "SMTP_FROM_NAME"),
        };
        let captcha_overrides = CaptchaEnvOverrides {
            provider: optional_non_empty(&lookup, "CAPTCHA_PROVIDER"),
            site_key: optional_non_empty(&lookup, "CAPTCHA_SITE_KEY"),
            secret_key: optional_non_blank_untrimmed(&lookup, "CAPTCHA_SECRET_KEY"),
            project_id: optional_non_empty(&lookup, "CAPTCHA_PROJECT_ID"),
            recaptcha_mode: optional_non_empty(&lookup, "CAPTCHA_RECAPTCHA_MODE"),
            min_score: optional_non_empty(&lookup, "CAPTCHA_MIN_SCORE"),
        };
        let email_worker = parse_email_worker(&lookup)?;
        let sync_max_ops_per_batch = parse_or_default(
            &lookup,
            "SYNC_MAX_OPS_PER_BATCH",
            DEFAULT_SYNC_MAX_OPS_PER_BATCH,
        )?;
        if !(1..=10_000).contains(&sync_max_ops_per_batch) {
            return Err(ConfigError::InvalidValue {
                name: "SYNC_MAX_OPS_PER_BATCH",
                reason: "must be between 1 and 10000".to_string(),
            });
        }
        let tenant_max_tickets =
            parse_or_default(&lookup, "TENANT_MAX_TICKETS", DEFAULT_TENANT_MAX_TICKETS)?;
        if tenant_max_tickets < 1 {
            return Err(ConfigError::InvalidValue {
                name: "TENANT_MAX_TICKETS",
                reason: "must be at least 1".to_string(),
            });
        }
        let tenant_max_comments_per_ticket = parse_or_default(
            &lookup,
            "TENANT_MAX_COMMENTS_PER_TICKET",
            DEFAULT_TENANT_MAX_COMMENTS_PER_TICKET,
        )?;
        if tenant_max_comments_per_ticket < 1 {
            return Err(ConfigError::InvalidValue {
                name: "TENANT_MAX_COMMENTS_PER_TICKET",
                reason: "must be at least 1".to_string(),
            });
        }
        let tenant_max_users =
            parse_or_default(&lookup, "TENANT_MAX_USERS", DEFAULT_TENANT_MAX_USERS)?;
        if tenant_max_users < 1 {
            return Err(ConfigError::InvalidValue {
                name: "TENANT_MAX_USERS",
                reason: "must be at least 1".to_string(),
            });
        }
        let db_statement_timeout_ms = parse_or_default(
            &lookup,
            "DB_STATEMENT_TIMEOUT_MS",
            DEFAULT_DB_STATEMENT_TIMEOUT_MS,
        )?;
        if db_statement_timeout_ms > 600_000 {
            return Err(ConfigError::InvalidValue {
                name: "DB_STATEMENT_TIMEOUT_MS",
                reason: "must be between 0 and 600000 milliseconds".to_string(),
            });
        }
        let notification_max_recipients_per_event = parse_or_default(
            &lookup,
            "NOTIFICATION_MAX_RECIPIENTS_PER_EVENT",
            DEFAULT_NOTIFICATION_MAX_RECIPIENTS_PER_EVENT,
        )?;
        if !(1..=5_000).contains(&notification_max_recipients_per_event) {
            return Err(ConfigError::InvalidValue {
                name: "NOTIFICATION_MAX_RECIPIENTS_PER_EVENT",
                reason: "must be between 1 and 5000".to_string(),
            });
        }
        let notification_retention_days = parse_or_default(
            &lookup,
            "NOTIFICATION_RETENTION_DAYS",
            DEFAULT_NOTIFICATION_RETENTION_DAYS,
        )?;
        if !(1..=3_650).contains(&notification_retention_days) {
            return Err(ConfigError::InvalidValue {
                name: "NOTIFICATION_RETENTION_DAYS",
                reason: "must be between 1 and 3650".to_string(),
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
            suggestions_max_per_tenant_per_minute,
            storage,
            attachment_max_bytes,
            attachment_part_bytes,
            attachment_upload_concurrency,
            attachment_upload_per_user_concurrency,
            attachment_upload_per_tenant_concurrency,
            attachment_upload_idle_timeout: Duration::from_secs(
                attachment_upload_idle_timeout_secs,
            ),
            attachment_upload_total_timeout: Duration::from_secs(
                attachment_upload_total_timeout_secs,
            ),
            tenant_max_attachment_bytes,
            max_open_upload_sessions_per_user,
            password_hash_max_concurrent,
            password_hash_acquire_timeout_ms,
            login_rate_limit,
            app_base_url,
            mcp_client_hosts,
            signup_enabled,
            max_tenants,
            signup_max_emails_per_hour,
            signup_max_per_ip_per_hour,
            signup_max_completed_per_email_per_day,
            secret_encryption_key,
            secret_key_file,
            secret_encryption_key_fallbacks,
            smtp_overrides,
            captcha_overrides,
            email_worker,
            sync_max_ops_per_batch,
            tenant_max_tickets,
            tenant_max_comments_per_ticket,
            tenant_max_users,
            db_statement_timeout_ms,
            notification_max_recipients_per_event,
            notification_retention_days,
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
            suggestions_max_per_tenant_per_minute: DEFAULT_SUGGESTIONS_MAX_PER_TENANT_PER_MINUTE,
            storage: None,
            attachment_max_bytes: DEFAULT_ATTACHMENT_MAX_BYTES,
            attachment_part_bytes: ATTACHMENT_PART_BYTES,
            attachment_upload_concurrency: DEFAULT_ATTACHMENT_UPLOAD_CONCURRENCY,
            attachment_upload_per_user_concurrency: DEFAULT_ATTACHMENT_UPLOAD_PER_USER_CONCURRENCY,
            attachment_upload_per_tenant_concurrency:
                DEFAULT_ATTACHMENT_UPLOAD_PER_TENANT_CONCURRENCY,
            attachment_upload_idle_timeout: Duration::from_secs(
                DEFAULT_ATTACHMENT_UPLOAD_IDLE_TIMEOUT_SECS,
            ),
            attachment_upload_total_timeout: Duration::from_secs(
                DEFAULT_ATTACHMENT_UPLOAD_TOTAL_TIMEOUT_SECS,
            ),
            tenant_max_attachment_bytes: DEFAULT_TENANT_MAX_ATTACHMENT_BYTES,
            max_open_upload_sessions_per_user: DEFAULT_MAX_OPEN_UPLOAD_SESSIONS_PER_USER,
            password_hash_max_concurrent: DEFAULT_PASSWORD_HASH_MAX_CONCURRENT,
            password_hash_acquire_timeout_ms: DEFAULT_PASSWORD_HASH_ACQUIRE_TIMEOUT_MS,
            login_rate_limit: LoginRateLimitConfig::default(),
            app_base_url: None,
            mcp_client_hosts: vec![DEFAULT_MCP_CLIENT_HOSTS.to_string()],
            signup_enabled: false,
            max_tenants: None,
            signup_max_emails_per_hour: DEFAULT_SIGNUP_MAX_EMAILS_PER_HOUR,
            signup_max_per_ip_per_hour: DEFAULT_SIGNUP_MAX_PER_IP_PER_HOUR,
            signup_max_completed_per_email_per_day: DEFAULT_SIGNUP_MAX_COMPLETED_PER_EMAIL_PER_DAY,
            secret_encryption_key: None,
            secret_key_file: PathBuf::from(DEFAULT_SECRET_KEY_FILE),
            secret_encryption_key_fallbacks: Vec::new(),
            smtp_overrides: SmtpEnvOverrides::default(),
            captcha_overrides: CaptchaEnvOverrides::default(),
            email_worker: EmailWorkerConfig::default(),
            sync_max_ops_per_batch: DEFAULT_SYNC_MAX_OPS_PER_BATCH,
            tenant_max_tickets: DEFAULT_TENANT_MAX_TICKETS,
            tenant_max_comments_per_ticket: DEFAULT_TENANT_MAX_COMMENTS_PER_TICKET,
            tenant_max_users: DEFAULT_TENANT_MAX_USERS,
            db_statement_timeout_ms: DEFAULT_DB_STATEMENT_TIMEOUT_MS,
            notification_max_recipients_per_event: DEFAULT_NOTIFICATION_MAX_RECIPIENTS_PER_EVENT,
            notification_retention_days: DEFAULT_NOTIFICATION_RETENTION_DAYS,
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

fn optional_non_blank_untrimmed<F>(lookup: &F, name: &str) -> Option<String>
where
    F: Fn(&str) -> Option<String>,
{
    lookup(name).filter(|val| !val.trim().is_empty())
}

fn parse_optional<F, T>(lookup: &F, name: &'static str) -> Result<Option<T>, ConfigError>
where
    F: Fn(&str) -> Option<String>,
    T: FromStr,
    T::Err: std::fmt::Display,
{
    optional_non_empty(lookup, name)
        .map(|raw| {
            raw.parse::<T>().map_err(|err| ConfigError::InvalidValue {
                name,
                reason: err.to_string(),
            })
        })
        .transpose()
}

fn parse_or_default<F, T>(lookup: &F, name: &'static str, default: T) -> Result<T, ConfigError>
where
    F: Fn(&str) -> Option<String>,
    T: FromStr,
    T::Err: std::fmt::Display,
{
    Ok(parse_optional(lookup, name)?.unwrap_or(default))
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

fn is_ip_host(host: &str) -> bool {
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
        .is_ok()
}

impl Config {
    /// Return the origin of a tenant's own address, `<scheme>://<slug>.<APP_BASE_URL host>[:<port>]`.
    ///
    /// Returns `None` when `APP_BASE_URL` is unset, its host is an IP literal (which has no
    /// subdomains), or `slug` is not a valid non-reserved tenant slug.
    pub fn tenant_origin(&self, slug: &str) -> Option<String> {
        let slug = crate::tenants::validate_tenant_slug(slug).ok()?;
        let base = self.app_base_url.as_deref()?.parse::<Uri>().ok()?;
        let scheme = base.scheme_str()?;
        let base_host = base.host()?.to_ascii_lowercase();
        if is_ip_host(&base_host) {
            return None;
        }
        match base.port_u16() {
            Some(port) => Some(format!("{scheme}://{slug}.{base_host}:{port}")),
            None => Some(format!("{scheme}://{slug}.{base_host}")),
        }
    }

    /// Return the tenant name of a tenant's own address, `<tenant>.<APP_BASE_URL host>`.
    ///
    /// `host` is a `Host` header value; its port is ignored. The name is returned whether or not
    /// such a tenant exists. `None` means the main address, a reserved name such as `www`, or any
    /// other host.
    pub fn tenant_from_host(&self, host: &str) -> Option<String> {
        let base = self.app_base_url.as_deref()?.parse::<Uri>().ok()?;
        let base_host = base.host()?.to_ascii_lowercase();
        if is_ip_host(&base_host) {
            return None;
        }
        let host = host.to_ascii_lowercase();
        let host = host.split(':').next()?;
        let slug = host.strip_suffix(&base_host)?.strip_suffix('.')?;
        crate::tenants::validate_tenant_slug(slug).ok()
    }
}

fn parse_app_base_url<F>(lookup: &F) -> Result<Option<String>, ConfigError>
where
    F: Fn(&str) -> Option<String>,
{
    let Some(raw) = optional_non_empty(lookup, "APP_BASE_URL") else {
        return Ok(None);
    };

    let normalized = raw.strip_suffix('/').unwrap_or(&raw);
    let Some(rest) = normalized
        .strip_prefix("https://")
        .or_else(|| normalized.strip_prefix("http://"))
    else {
        return Err(ConfigError::InvalidValue {
            name: "APP_BASE_URL",
            reason: "must start with http:// or https://".to_string(),
        });
    };

    if rest.is_empty()
        || rest.contains(['/', '?', '#', '@'])
        || rest.chars().any(char::is_whitespace)
    {
        return Err(ConfigError::InvalidValue {
            name: "APP_BASE_URL",
            reason: "must be an origin only without path, query, fragment, or userinfo".to_string(),
        });
    }

    let uri = normalized
        .parse::<Uri>()
        .map_err(|err| ConfigError::InvalidValue {
            name: "APP_BASE_URL",
            reason: format!("invalid origin URL: {err}"),
        })?;
    if uri.host().is_none_or(str::is_empty) {
        return Err(ConfigError::InvalidValue {
            name: "APP_BASE_URL",
            reason: "must include a host".to_string(),
        });
    }

    Ok(Some(normalized.to_string()))
}

fn parse_email_worker<F>(lookup: &F) -> Result<EmailWorkerConfig, ConfigError>
where
    F: Fn(&str) -> Option<String>,
{
    let in_process = parse_or_default(
        lookup,
        "EMAIL_WORKER_IN_PROCESS",
        DEFAULT_EMAIL_WORKER_IN_PROCESS,
    )?;

    let rate_per_second = parse_or_default(
        lookup,
        "EMAIL_SEND_RATE_PER_SECOND",
        DEFAULT_EMAIL_SEND_RATE_PER_SECOND,
    )?;
    if !rate_per_second.is_finite() || !(0.05..=100.0).contains(&rate_per_second) {
        return Err(ConfigError::InvalidValue {
            name: "EMAIL_SEND_RATE_PER_SECOND",
            reason: "must be a finite number between 0.05 and 100.0".to_string(),
        });
    }

    let batch_size = parse_or_default(
        lookup,
        "EMAIL_QUEUE_BATCH_SIZE",
        DEFAULT_EMAIL_QUEUE_BATCH_SIZE,
    )?;
    if !(1..=500).contains(&batch_size) {
        return Err(ConfigError::InvalidValue {
            name: "EMAIL_QUEUE_BATCH_SIZE",
            reason: "must be between 1 and 500".to_string(),
        });
    }

    let poll_interval_secs = parse_or_default(
        lookup,
        "EMAIL_QUEUE_POLL_INTERVAL_SECONDS",
        DEFAULT_EMAIL_QUEUE_POLL_INTERVAL_SECONDS,
    )?;
    if !poll_interval_secs.is_finite() || !(0.5..=300.0).contains(&poll_interval_secs) {
        return Err(ConfigError::InvalidValue {
            name: "EMAIL_QUEUE_POLL_INTERVAL_SECONDS",
            reason: "must be a finite number between 0.5 and 300.0".to_string(),
        });
    }

    let max_attempts = parse_or_default(lookup, "EMAIL_MAX_ATTEMPTS", DEFAULT_EMAIL_MAX_ATTEMPTS)?;
    if !(1..=50).contains(&max_attempts) {
        return Err(ConfigError::InvalidValue {
            name: "EMAIL_MAX_ATTEMPTS",
            reason: "must be between 1 and 50".to_string(),
        });
    }

    let sent_retention_days = parse_or_default(
        lookup,
        "EMAIL_SENT_RETENTION_DAYS",
        DEFAULT_EMAIL_SENT_RETENTION_DAYS,
    )?;
    if !(1..=3650).contains(&sent_retention_days) {
        return Err(ConfigError::InvalidValue {
            name: "EMAIL_SENT_RETENTION_DAYS",
            reason: "must be between 1 and 3650".to_string(),
        });
    }

    let max_per_tenant_per_day = parse_or_default(
        lookup,
        "EMAIL_MAX_PER_TENANT_PER_DAY",
        DEFAULT_EMAIL_MAX_PER_TENANT_PER_DAY,
    )?;
    if !(1..=1_000_000).contains(&max_per_tenant_per_day) {
        return Err(ConfigError::InvalidValue {
            name: "EMAIL_MAX_PER_TENANT_PER_DAY",
            reason: "must be between 1 and 1000000".to_string(),
        });
    }

    let max_per_recipient_per_day = parse_or_default(
        lookup,
        "EMAIL_MAX_PER_RECIPIENT_PER_DAY",
        DEFAULT_EMAIL_MAX_PER_RECIPIENT_PER_DAY,
    )?;
    if !(1..=100_000).contains(&max_per_recipient_per_day) {
        return Err(ConfigError::InvalidValue {
            name: "EMAIL_MAX_PER_RECIPIENT_PER_DAY",
            reason: "must be between 1 and 100000".to_string(),
        });
    }

    let max_pending_per_tenant = parse_or_default(
        lookup,
        "EMAIL_MAX_PENDING_PER_TENANT",
        DEFAULT_EMAIL_MAX_PENDING_PER_TENANT,
    )?;
    if !(1..=1_000_000).contains(&max_pending_per_tenant) {
        return Err(ConfigError::InvalidValue {
            name: "EMAIL_MAX_PENDING_PER_TENANT",
            reason: "must be between 1 and 1000000".to_string(),
        });
    }

    Ok(EmailWorkerConfig {
        in_process,
        rate_per_second,
        batch_size,
        poll_interval_secs,
        max_attempts,
        sent_retention_days,
        max_per_tenant_per_day,
        max_per_recipient_per_day,
        max_pending_per_tenant,
    })
}

fn parse_login_rate_limit<F>(lookup: &F) -> Result<LoginRateLimitConfig, ConfigError>
where
    F: Fn(&str) -> Option<String>,
{
    let account_max_attempts = parse_or_default(
        lookup,
        "LOGIN_MAX_FAILED_ATTEMPTS",
        DEFAULT_LOGIN_MAX_FAILED_ATTEMPTS,
    )?;
    if !(1..=100).contains(&account_max_attempts) {
        return Err(ConfigError::InvalidValue {
            name: "LOGIN_MAX_FAILED_ATTEMPTS",
            reason: "must be between 1 and 100".to_string(),
        });
    }

    let ip_max_attempts = parse_or_default(
        lookup,
        "LOGIN_IP_MAX_FAILED_ATTEMPTS",
        DEFAULT_LOGIN_IP_MAX_FAILED_ATTEMPTS,
    )?;
    if !(1..=1000).contains(&ip_max_attempts) {
        return Err(ConfigError::InvalidValue {
            name: "LOGIN_IP_MAX_FAILED_ATTEMPTS",
            reason: "must be between 1 and 1000".to_string(),
        });
    }

    let window_secs = parse_or_default(
        lookup,
        "LOGIN_ATTEMPT_WINDOW_SECS",
        DEFAULT_LOGIN_ATTEMPT_WINDOW_SECS,
    )?;
    if !(60..=86_400).contains(&window_secs) {
        return Err(ConfigError::InvalidValue {
            name: "LOGIN_ATTEMPT_WINDOW_SECS",
            reason: "must be between 60 and 86400 seconds".to_string(),
        });
    }

    let lockout_base_secs = parse_or_default(
        lookup,
        "LOGIN_LOCKOUT_BASE_SECS",
        DEFAULT_LOGIN_LOCKOUT_BASE_SECS,
    )?;
    if !(1..=86_400).contains(&lockout_base_secs) {
        return Err(ConfigError::InvalidValue {
            name: "LOGIN_LOCKOUT_BASE_SECS",
            reason: "must be between 1 and 86400 seconds".to_string(),
        });
    }

    let lockout_max_secs = parse_or_default(
        lookup,
        "LOGIN_LOCKOUT_MAX_SECS",
        DEFAULT_LOGIN_LOCKOUT_MAX_SECS,
    )?;
    if !(1..=86_400).contains(&lockout_max_secs) || lockout_max_secs < lockout_base_secs {
        return Err(ConfigError::InvalidValue {
            name: "LOGIN_LOCKOUT_MAX_SECS",
            reason: "must be between LOGIN_LOCKOUT_BASE_SECS and 86400 seconds".to_string(),
        });
    }

    let trusted_proxy_hops =
        parse_or_default(lookup, "TRUSTED_PROXY_HOPS", DEFAULT_TRUSTED_PROXY_HOPS)?;
    if trusted_proxy_hops > 10 {
        return Err(ConfigError::InvalidValue {
            name: "TRUSTED_PROXY_HOPS",
            reason: "must be between 0 and 10".to_string(),
        });
    }

    Ok(LoginRateLimitConfig {
        account_max_attempts,
        ip_max_attempts,
        window_secs,
        lockout_base_secs,
        lockout_max_secs,
        trusted_proxy_hops,
    })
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

        // Defaults for per-user/per-tenant concurrency, timeouts, and quotas.
        assert_eq!(
            disabled.attachment_upload_per_user_concurrency,
            DEFAULT_ATTACHMENT_UPLOAD_PER_USER_CONCURRENCY
        );
        assert_eq!(
            disabled.attachment_upload_per_tenant_concurrency,
            DEFAULT_ATTACHMENT_UPLOAD_PER_TENANT_CONCURRENCY
        );
        assert_eq!(
            disabled.attachment_upload_idle_timeout,
            Duration::from_secs(DEFAULT_ATTACHMENT_UPLOAD_IDLE_TIMEOUT_SECS)
        );
        assert_eq!(
            disabled.attachment_upload_total_timeout,
            Duration::from_secs(DEFAULT_ATTACHMENT_UPLOAD_TOTAL_TIMEOUT_SECS)
        );
        assert_eq!(
            disabled.tenant_max_attachment_bytes,
            DEFAULT_TENANT_MAX_ATTACHMENT_BYTES
        );
        assert_eq!(
            disabled.max_open_upload_sessions_per_user,
            DEFAULT_MAX_OPEN_UPLOAD_SESSIONS_PER_USER
        );

        // Explicit overrides and TENANT_MAX_ATTACHMENT_BYTES=0 falling back to default.
        let custom = Config::from_lookup(lookup_from(&[
            ("ATTACHMENT_UPLOAD_PER_USER_CONCURRENCY", "1"),
            ("ATTACHMENT_UPLOAD_PER_TENANT_CONCURRENCY", "3"),
            ("ATTACHMENT_UPLOAD_IDLE_TIMEOUT_SECS", "5"),
            ("ATTACHMENT_UPLOAD_TOTAL_TIMEOUT_SECS", "60"),
            ("TENANT_MAX_ATTACHMENT_BYTES", "1048576"),
            ("MAX_OPEN_UPLOAD_SESSIONS_PER_USER", "8"),
        ]))
        .expect("custom attachment limits should load");
        assert_eq!(custom.attachment_upload_per_user_concurrency, 1);
        assert_eq!(custom.attachment_upload_per_tenant_concurrency, 3);
        assert_eq!(
            custom.attachment_upload_idle_timeout,
            Duration::from_secs(5)
        );
        assert_eq!(
            custom.attachment_upload_total_timeout,
            Duration::from_secs(60)
        );
        assert_eq!(custom.tenant_max_attachment_bytes, 1_048_576);
        assert_eq!(custom.max_open_upload_sessions_per_user, 8);

        let zero_quota = Config::from_lookup(lookup_from(&[("TENANT_MAX_ATTACHMENT_BYTES", "0")]))
            .expect("zero tenant quota should use default");
        assert_eq!(
            zero_quota.tenant_max_attachment_bytes,
            DEFAULT_TENANT_MAX_ATTACHMENT_BYTES
        );

        // Out-of-range validations.
        let total_lt_idle = Config::from_lookup(lookup_from(&[
            ("ATTACHMENT_UPLOAD_IDLE_TIMEOUT_SECS", "30"),
            ("ATTACHMENT_UPLOAD_TOTAL_TIMEOUT_SECS", "20"),
        ]))
        .expect_err("total timeout below idle timeout must fail");
        assert!(matches!(
            total_lt_idle,
            ConfigError::InvalidValue {
                name: "ATTACHMENT_UPLOAD_TOTAL_TIMEOUT_SECS",
                ..
            }
        ));

        let bad_sessions =
            Config::from_lookup(lookup_from(&[("MAX_OPEN_UPLOAD_SESSIONS_PER_USER", "0")]))
                .expect_err("zero max open sessions must fail");
        assert!(matches!(
            bad_sessions,
            ConfigError::InvalidValue {
                name: "MAX_OPEN_UPLOAD_SESSIONS_PER_USER",
                ..
            }
        ));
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

    #[test]
    fn tenant_from_host_accepts_only_one_label_below_the_base_host() {
        let config = |base: &str| {
            let mut config = Config::for_test("postgres://localhost/kinet");
            config.app_base_url = Some(base.to_string());
            config
        };
        let https = config("https://Kinet.example.com");
        for (host, expected) in [
            ("acme.kinet.example.com", Some("acme")),
            ("ACME.kinet.example.com:8443", Some("acme")),
            ("kinet.example.com", None),
            ("evilkinet.example.com", None),
            ("a.b.kinet.example.com", None),
            ("www.kinet.example.com", None),
            ("WWW.kinet.example.com:8443", None),
            ("-acme.kinet.example.com", None),
            ("acme.kinet.example.com.evil.test", None),
            ("", None),
        ] {
            assert_eq!(https.tenant_from_host(host).as_deref(), expected, "{host}");
        }
        let local = config("http://localhost:3000");
        assert_eq!(
            local.tenant_from_host("acme.localhost:3000").as_deref(),
            Some("acme")
        );
        assert_eq!(
            config("http://10.0.0.1").tenant_from_host("acme.10.0.0.1"),
            None
        );
        assert_eq!(
            config("http://[::1]:3000").tenant_from_host("acme.[::1]:3000"),
            None
        );
        let unset = Config::for_test("postgres://localhost/kinet");
        assert_eq!(unset.tenant_from_host("acme.localhost"), None);
    }

    #[test]
    fn tenant_origin_builds_subdomain_origin_for_valid_slugs_and_non_ip_hosts() {
        let config = |base: &str| {
            let mut config = Config::for_test("postgres://localhost/kinet");
            config.app_base_url = Some(base.to_string());
            config
        };

        let https = config("https://Kinet.example.com");
        assert_eq!(
            https.tenant_origin("acme-3fa9c1").as_deref(),
            Some("https://acme-3fa9c1.kinet.example.com")
        );
        assert_eq!(
            config("https://Kinet.example.com:8443")
                .tenant_origin("acme")
                .as_deref(),
            Some("https://acme.kinet.example.com:8443")
        );
        assert_eq!(
            config("http://localhost:3000")
                .tenant_origin("default")
                .as_deref(),
            Some("http://default.localhost:3000")
        );

        let long_slug = "a".repeat(64);
        for invalid in ["www", "admin", "evil.example/", "-acme", "", &long_slug] {
            assert_eq!(https.tenant_origin(invalid), None, "{invalid}");
        }

        for ip_base in [
            "http://10.0.0.1",
            "http://127.0.0.1:3000",
            "http://[::1]:3000",
        ] {
            assert_eq!(config(ip_base).tenant_origin("acme"), None, "{ip_base}");
        }

        let unset = Config::for_test("postgres://localhost/kinet");
        assert_eq!(unset.tenant_origin("acme"), None);
    }

    #[test]
    fn signup_is_off_and_tenants_unlimited_by_default() {
        let load = |vars: &[(&str, &str)]| Config::from_lookup(lookup_from(vars));
        let config = load(&[("SIGNUP_ENABLED", ""), ("MAX_TENANTS", "")]).unwrap();
        assert!(!config.signup_enabled);
        assert_eq!(config.max_tenants, None);
        assert_eq!(
            config.signup_max_emails_per_hour,
            DEFAULT_SIGNUP_MAX_EMAILS_PER_HOUR
        );
        assert_eq!(
            config.signup_max_per_ip_per_hour,
            DEFAULT_SIGNUP_MAX_PER_IP_PER_HOUR
        );
        assert_eq!(
            config.signup_max_completed_per_email_per_day,
            DEFAULT_SIGNUP_MAX_COMPLETED_PER_EMAIL_PER_DAY
        );

        let config = load(&[
            ("SIGNUP_ENABLED", "true"),
            ("MAX_TENANTS", "50"),
            ("SIGNUP_MAX_EMAILS_PER_HOUR", "120"),
            ("SIGNUP_MAX_PER_IP_PER_HOUR", "5"),
            ("SIGNUP_MAX_COMPLETED_PER_EMAIL_PER_DAY", "2"),
        ])
        .unwrap();
        assert!(config.signup_enabled);
        assert_eq!(config.max_tenants, Some(50));
        assert_eq!(config.signup_max_emails_per_hour, 120);
        assert_eq!(config.signup_max_per_ip_per_hour, 5);
        assert_eq!(config.signup_max_completed_per_email_per_day, 2);

        for name in [
            "MAX_TENANTS",
            "SIGNUP_MAX_EMAILS_PER_HOUR",
            "SIGNUP_MAX_PER_IP_PER_HOUR",
            "SIGNUP_MAX_COMPLETED_PER_EMAIL_PER_DAY",
        ] {
            for bad in ["0", "-1", "many"] {
                assert!(load(&[(name, bad)]).is_err(), "{name}={bad}");
            }
        }
    }

    #[test]
    fn app_base_url_validates_origin_only() {
        let https = Config::from_lookup(lookup_from(&[(
            "APP_BASE_URL",
            "https://kinet.example.com",
        )]))
        .expect("https origin should load");
        assert_eq!(
            https.app_base_url.as_deref(),
            Some("https://kinet.example.com")
        );

        let localhost =
            Config::from_lookup(lookup_from(&[("APP_BASE_URL", "http://localhost:3000/")]))
                .expect("http origin with trailing slash should load");
        assert_eq!(
            localhost.app_base_url.as_deref(),
            Some("http://localhost:3000")
        );

        for invalid in [
            "https://kinet.example.com/subpath",
            "https://kinet.example.com?a=1",
            "https://kinet.example.com#frag",
            "ftp://host",
            "https://",
        ] {
            let err = Config::from_lookup(lookup_from(&[("APP_BASE_URL", invalid)]))
                .expect_err(&format!("invalid APP_BASE_URL should fail: {invalid}"));
            assert!(
                matches!(
                    err,
                    ConfigError::InvalidValue {
                        name: "APP_BASE_URL",
                        ..
                    }
                ),
                "unexpected error for {invalid}: {err:?}"
            );
        }
    }

    #[test]
    fn email_worker_defaults_and_bounds() {
        let defaults = Config::from_lookup(lookup_from(&[])).expect("defaults should load");
        assert!(defaults.email_worker.in_process);
        assert_eq!(defaults.email_worker.rate_per_second, 5.0);
        assert_eq!(defaults.email_worker.batch_size, 20);
        assert_eq!(defaults.email_worker.poll_interval_secs, 5.0);
        assert_eq!(defaults.email_worker.max_attempts, 9);
        assert_eq!(defaults.email_worker.sent_retention_days, 30);
        assert_eq!(defaults.email_worker.max_per_tenant_per_day, 500);
        assert_eq!(defaults.email_worker.max_per_recipient_per_day, 50);
        assert_eq!(defaults.email_worker.max_pending_per_tenant, 500);

        let custom = Config::from_lookup(lookup_from(&[
            ("EMAIL_MAX_PER_TENANT_PER_DAY", "100"),
            ("EMAIL_MAX_PER_RECIPIENT_PER_DAY", "10"),
            ("EMAIL_MAX_PENDING_PER_TENANT", "25"),
        ]))
        .expect("custom email quotas should load");
        assert_eq!(custom.email_worker.max_per_tenant_per_day, 100);
        assert_eq!(custom.email_worker.max_per_recipient_per_day, 10);
        assert_eq!(custom.email_worker.max_pending_per_tenant, 25);

        let invalid_cases = [
            ("EMAIL_SEND_RATE_PER_SECOND", "0"),
            ("EMAIL_SEND_RATE_PER_SECOND", "0.04"),
            ("EMAIL_SEND_RATE_PER_SECOND", "100.1"),
            ("EMAIL_SEND_RATE_PER_SECOND", "NaN"),
            ("EMAIL_QUEUE_BATCH_SIZE", "0"),
            ("EMAIL_QUEUE_BATCH_SIZE", "501"),
            ("EMAIL_QUEUE_POLL_INTERVAL_SECONDS", "0.1"),
            ("EMAIL_QUEUE_POLL_INTERVAL_SECONDS", "300.1"),
            ("EMAIL_MAX_ATTEMPTS", "0"),
            ("EMAIL_MAX_ATTEMPTS", "51"),
            ("EMAIL_SENT_RETENTION_DAYS", "0"),
            ("EMAIL_SENT_RETENTION_DAYS", "3651"),
            ("EMAIL_MAX_PER_TENANT_PER_DAY", "0"),
            ("EMAIL_MAX_PER_TENANT_PER_DAY", "1000001"),
            ("EMAIL_MAX_PER_RECIPIENT_PER_DAY", "0"),
            ("EMAIL_MAX_PER_RECIPIENT_PER_DAY", "100001"),
            ("EMAIL_MAX_PENDING_PER_TENANT", "0"),
            ("EMAIL_MAX_PENDING_PER_TENANT", "1000001"),
        ];
        for (name, value) in invalid_cases {
            let err = Config::from_lookup(lookup_from(&[(name, value)]))
                .expect_err(&format!("{name}={value} should fail"));
            assert!(
                matches!(err, ConfigError::InvalidValue { name: err_name, .. } if err_name == name),
                "unexpected error for {name}={value}: {err:?}"
            );
        }
    }

    #[test]
    fn smtp_overrides_and_secret_keys_redact_in_debug() {
        let cfg = Config::from_lookup(lookup_from(&[
            ("SECRET_ENCRYPTION_KEY", "super-secret-master-key-value"),
            (
                "SECRET_ENCRYPTION_KEY_FALLBACKS",
                "old-key-one, old-key-two",
            ),
            ("SMTP_ENABLED", "true"),
            ("SMTP_HOST", "smtp.example.com"),
            ("SMTP_PORT", "587"),
            ("SMTP_SECURITY", "starttls"),
            ("SMTP_USERNAME", "mailer"),
            ("SMTP_PASSWORD", "super-secret-smtp-password"),
            ("SMTP_FROM_EMAIL", "noreply@example.com"),
            ("SMTP_FROM_NAME", "kinet ITSM"),
        ]))
        .expect("config should load");

        assert_eq!(cfg.smtp_overrides.enabled.as_deref(), Some("true"));
        assert_eq!(cfg.smtp_overrides.host.as_deref(), Some("smtp.example.com"));
        assert_eq!(
            cfg.smtp_overrides.password.as_deref(),
            Some("super-secret-smtp-password")
        );
        assert_eq!(
            cfg.secret_encryption_key_fallbacks,
            vec!["old-key-one".to_string(), "old-key-two".to_string()]
        );

        let debug_str = format!("{cfg:?}");
        for secret in [
            "super-secret-smtp-password",
            "super-secret-master-key-value",
            "old-key-one",
            "old-key-two",
        ] {
            assert!(
                !debug_str.contains(secret),
                "Config Debug output must not contain secret '{secret}': {debug_str}"
            );
        }
        assert!(debug_str.contains("[REDACTED]"));

        let overrides_debug = format!("{:?}", cfg.smtp_overrides);
        assert!(!overrides_debug.contains("super-secret-smtp-password"));
        assert!(overrides_debug.contains("[REDACTED]"));
    }

    #[test]
    fn smtp_password_preserves_intentional_whitespace_and_ignores_blank() {
        let with_spaces = Config::from_lookup(lookup_from(&[("SMTP_PASSWORD", "  p@ss  ")]))
            .expect("config should load");
        assert_eq!(
            with_spaces.smtp_overrides.password.as_deref(),
            Some("  p@ss  ")
        );

        let blank_only = Config::from_lookup(lookup_from(&[("SMTP_PASSWORD", "   ")]))
            .expect("config should load");
        assert!(blank_only.smtp_overrides.password.is_none());
    }

    #[test]
    fn password_hash_and_login_rate_limit_defaults_and_bounds() {
        let defaults = Config::from_lookup(lookup_from(&[])).expect("defaults should load");
        assert_eq!(defaults.password_hash_max_concurrent, 4);
        assert_eq!(defaults.password_hash_acquire_timeout_ms, 3_000);
        assert_eq!(defaults.login_rate_limit.account_max_attempts, 5);
        assert_eq!(defaults.login_rate_limit.ip_max_attempts, 20);
        assert_eq!(defaults.login_rate_limit.window_secs, 900);
        assert_eq!(defaults.login_rate_limit.lockout_base_secs, 60);
        assert_eq!(defaults.login_rate_limit.lockout_max_secs, 3_600);
        assert_eq!(defaults.login_rate_limit.trusted_proxy_hops, 0);

        let custom = Config::from_lookup(lookup_from(&[
            ("PASSWORD_HASH_MAX_CONCURRENT", "2"),
            ("PASSWORD_HASH_ACQUIRE_TIMEOUT_MS", "1500"),
            ("LOGIN_MAX_FAILED_ATTEMPTS", "3"),
            ("LOGIN_IP_MAX_FAILED_ATTEMPTS", "15"),
            ("LOGIN_ATTEMPT_WINDOW_SECS", "600"),
            ("LOGIN_LOCKOUT_BASE_SECS", "30"),
            ("LOGIN_LOCKOUT_MAX_SECS", "900"),
            ("TRUSTED_PROXY_HOPS", "2"),
        ]))
        .expect("custom values should load");
        assert_eq!(custom.password_hash_max_concurrent, 2);
        assert_eq!(custom.password_hash_acquire_timeout_ms, 1500);
        assert_eq!(custom.login_rate_limit.account_max_attempts, 3);
        assert_eq!(custom.login_rate_limit.ip_max_attempts, 15);
        assert_eq!(custom.login_rate_limit.window_secs, 600);
        assert_eq!(custom.login_rate_limit.lockout_base_secs, 30);
        assert_eq!(custom.login_rate_limit.lockout_max_secs, 900);
        assert_eq!(custom.login_rate_limit.trusted_proxy_hops, 2);

        for (name, value) in [
            ("PASSWORD_HASH_MAX_CONCURRENT", "0"),
            ("PASSWORD_HASH_MAX_CONCURRENT", "33"),
            ("PASSWORD_HASH_ACQUIRE_TIMEOUT_MS", "99"),
            ("PASSWORD_HASH_ACQUIRE_TIMEOUT_MS", "30001"),
            ("LOGIN_MAX_FAILED_ATTEMPTS", "0"),
            ("LOGIN_MAX_FAILED_ATTEMPTS", "101"),
            ("LOGIN_IP_MAX_FAILED_ATTEMPTS", "0"),
            ("LOGIN_IP_MAX_FAILED_ATTEMPTS", "1001"),
            ("LOGIN_ATTEMPT_WINDOW_SECS", "59"),
            ("LOGIN_ATTEMPT_WINDOW_SECS", "86401"),
            ("LOGIN_LOCKOUT_BASE_SECS", "0"),
            ("LOGIN_LOCKOUT_BASE_SECS", "86401"),
            ("LOGIN_LOCKOUT_MAX_SECS", "30"),
            ("LOGIN_LOCKOUT_MAX_SECS", "86401"),
            ("TRUSTED_PROXY_HOPS", "11"),
        ] {
            let err = Config::from_lookup(lookup_from(&[(name, value)]))
                .expect_err(&format!("{name}={value} should fail"));
            assert!(
                matches!(err, ConfigError::InvalidValue { name: err_name, .. } if err_name == name),
                "unexpected error for {name}={value}: {err:?}"
            );
        }
    }

    #[test]
    fn input_query_quota_and_retention_limits_parse_defaults_and_bounds() {
        let defaults = Config::from_lookup(lookup_from(&[])).expect("defaults should load");
        assert_eq!(
            defaults.sync_max_ops_per_batch,
            DEFAULT_SYNC_MAX_OPS_PER_BATCH
        );
        assert_eq!(defaults.tenant_max_tickets, DEFAULT_TENANT_MAX_TICKETS);
        assert_eq!(
            defaults.tenant_max_comments_per_ticket,
            DEFAULT_TENANT_MAX_COMMENTS_PER_TICKET
        );
        assert_eq!(defaults.tenant_max_users, DEFAULT_TENANT_MAX_USERS);
        assert_eq!(
            defaults.db_statement_timeout_ms,
            DEFAULT_DB_STATEMENT_TIMEOUT_MS
        );
        assert_eq!(
            defaults.notification_max_recipients_per_event,
            DEFAULT_NOTIFICATION_MAX_RECIPIENTS_PER_EVENT
        );
        assert_eq!(
            defaults.notification_retention_days,
            DEFAULT_NOTIFICATION_RETENTION_DAYS
        );

        let custom = Config::from_lookup(lookup_from(&[
            ("SYNC_MAX_OPS_PER_BATCH", "250"),
            ("TENANT_MAX_TICKETS", "1000"),
            ("TENANT_MAX_COMMENTS_PER_TICKET", "100"),
            ("TENANT_MAX_USERS", "50"),
            ("DB_STATEMENT_TIMEOUT_MS", "0"),
            ("NOTIFICATION_MAX_RECIPIENTS_PER_EVENT", "25"),
            ("NOTIFICATION_RETENTION_DAYS", "30"),
        ]))
        .expect("custom limits should load");
        assert_eq!(custom.sync_max_ops_per_batch, 250);
        assert_eq!(custom.tenant_max_tickets, 1000);
        assert_eq!(custom.tenant_max_comments_per_ticket, 100);
        assert_eq!(custom.tenant_max_users, 50);
        assert_eq!(custom.db_statement_timeout_ms, 0);
        assert_eq!(custom.notification_max_recipients_per_event, 25);
        assert_eq!(custom.notification_retention_days, 30);

        for (name, bad) in [
            ("SYNC_MAX_OPS_PER_BATCH", "0"),
            ("SYNC_MAX_OPS_PER_BATCH", "10001"),
            ("TENANT_MAX_TICKETS", "0"),
            ("TENANT_MAX_COMMENTS_PER_TICKET", "0"),
            ("TENANT_MAX_USERS", "0"),
            ("DB_STATEMENT_TIMEOUT_MS", "600001"),
            ("NOTIFICATION_MAX_RECIPIENTS_PER_EVENT", "0"),
            ("NOTIFICATION_MAX_RECIPIENTS_PER_EVENT", "5001"),
            ("NOTIFICATION_RETENTION_DAYS", "0"),
            ("NOTIFICATION_RETENTION_DAYS", "3651"),
        ] {
            let err = Config::from_lookup(lookup_from(&[(name, bad)]))
                .expect_err(&format!("{name}={bad} should fail"));
            assert!(
                matches!(err, ConfigError::InvalidValue { name: err_name, .. } if err_name == name),
                "unexpected error for {name}={bad}: {err:?}"
            );
        }
    }

    #[test]
    fn suggestions_rate_limit_defaults_and_bounds() {
        let defaults = Config::from_lookup(lookup_from(&[])).expect("defaults should load");
        assert_eq!(
            defaults.suggestions_max_per_tenant_per_minute,
            DEFAULT_SUGGESTIONS_MAX_PER_TENANT_PER_MINUTE
        );

        let custom = Config::from_lookup(lookup_from(&[(
            "SUGGESTIONS_MAX_PER_TENANT_PER_MINUTE",
            "120",
        )]))
        .expect("custom limit should load");
        assert_eq!(custom.suggestions_max_per_tenant_per_minute, 120);

        for invalid in ["0", "10001", "-5", "abc"] {
            let err = Config::from_lookup(lookup_from(&[(
                "SUGGESTIONS_MAX_PER_TENANT_PER_MINUTE",
                invalid,
            )]))
            .expect_err(&format!("invalid value '{invalid}' must fail"));
            assert!(matches!(
                err,
                ConfigError::InvalidValue {
                    name: "SUGGESTIONS_MAX_PER_TENANT_PER_MINUTE",
                    ..
                }
            ));
        }
    }

    fn collect_all_config_env_vars() -> std::collections::BTreeSet<String> {
        let seen = std::cell::RefCell::new(std::collections::BTreeSet::new());
        let lookup = |key: &str| {
            seen.borrow_mut().insert(key.to_string());
            match key {
                "DATABASE_URL" => Some("postgres://kinet:kinet@localhost:5432/kinet".to_string()),
                "DECISION_API_PROVIDER" => Some("jev".to_string()),
                "STORAGE_BUCKET" => Some("kinet-attachments".to_string()),
                _ => None,
            }
        };
        Config::from_lookup(lookup).expect("probe config should load");
        seen.into_inner()
    }

    fn parse_kinet_api_compose_env(
        path: &std::path::Path,
    ) -> std::collections::BTreeMap<String, String> {
        let content = std::fs::read_to_string(path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
        let mut in_services = false;
        let mut in_kinet_api = false;
        let mut in_environment = false;
        let mut env_indent = 0usize;
        let mut env_vars = std::collections::BTreeMap::new();

        for raw_line in content.lines() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let indent = raw_line.len() - raw_line.trim_start_matches(' ').len();

            if indent == 0 {
                in_services = trimmed == "services:";
                in_kinet_api = false;
                in_environment = false;
                continue;
            }
            if !in_services {
                continue;
            }
            if indent == 2 {
                in_kinet_api = trimmed == "kinet-api:";
                in_environment = false;
                continue;
            }
            if !in_kinet_api {
                continue;
            }
            if in_environment {
                if indent <= env_indent {
                    in_environment = false;
                } else if let Some((key, value)) = trimmed.split_once(':') {
                    let value = value.trim().trim_matches('"').trim_matches('\'');
                    env_vars.insert(key.trim().to_string(), value.to_string());
                }
            }
            if !in_environment && trimmed == "environment:" {
                in_environment = true;
                env_indent = indent;
            }
        }

        assert!(
            !env_vars.is_empty(),
            "failed to parse kinet-api environment map from {}",
            path.display()
        );
        env_vars
    }

    #[test]
    fn empty_and_blank_optional_env_vars_fall_back_to_defaults() {
        let all_vars = collect_all_config_env_vars();
        assert!(
            all_vars.len() >= 70,
            "expected at least 70 config env vars, found {}",
            all_vars.len()
        );

        let unset = Config::from_lookup(lookup_from(&[])).expect("unset defaults should load");
        for empty_val in ["", "   "] {
            let pairs: Vec<(&str, &str)> = all_vars
                .iter()
                .filter(|name| name.as_str() != "DATABASE_URL")
                .map(|name| (name.as_str(), empty_val))
                .collect();
            let loaded = Config::from_lookup(lookup_from(&pairs)).unwrap_or_else(|err| {
                panic!("empty value '{empty_val}' must load defaults: {err}")
            });

            assert_eq!(loaded.host, unset.host);
            assert_eq!(loaded.port, unset.port);
            assert_eq!(loaded.jwt_issuer, unset.jwt_issuer);
            assert_eq!(loaded.jwt_access_ttl_secs, unset.jwt_access_ttl_secs);
            assert_eq!(loaded.refresh_ttl_days, unset.refresh_ttl_days);
            assert_eq!(loaded.jwt_private_key_pem, unset.jwt_private_key_pem);
            assert_eq!(loaded.jwt_public_key_pem, unset.jwt_public_key_pem);
            assert_eq!(
                loaded.jwt_secondary_public_key_pem,
                unset.jwt_secondary_public_key_pem
            );
            assert_eq!(loaded.cookie_secure, unset.cookie_secure);
            assert_eq!(loaded.archive_after_days, unset.archive_after_days);
            assert_eq!(loaded.cors_allowed_origins, unset.cors_allowed_origins);
            assert_eq!(loaded.decision_api, unset.decision_api);
            assert_eq!(
                loaded.suggestions_max_per_tenant_per_minute,
                unset.suggestions_max_per_tenant_per_minute
            );
            assert_eq!(loaded.storage, unset.storage);
            assert_eq!(loaded.attachment_max_bytes, unset.attachment_max_bytes);
            assert_eq!(
                loaded.attachment_upload_concurrency,
                unset.attachment_upload_concurrency
            );
            assert_eq!(
                loaded.attachment_upload_per_user_concurrency,
                unset.attachment_upload_per_user_concurrency
            );
            assert_eq!(
                loaded.attachment_upload_per_tenant_concurrency,
                unset.attachment_upload_per_tenant_concurrency
            );
            assert_eq!(
                loaded.attachment_upload_idle_timeout,
                unset.attachment_upload_idle_timeout
            );
            assert_eq!(
                loaded.attachment_upload_total_timeout,
                unset.attachment_upload_total_timeout
            );
            assert_eq!(
                loaded.tenant_max_attachment_bytes,
                unset.tenant_max_attachment_bytes
            );
            assert_eq!(
                loaded.max_open_upload_sessions_per_user,
                unset.max_open_upload_sessions_per_user
            );
            assert_eq!(
                loaded.password_hash_max_concurrent,
                unset.password_hash_max_concurrent
            );
            assert_eq!(
                loaded.password_hash_acquire_timeout_ms,
                unset.password_hash_acquire_timeout_ms
            );
            assert_eq!(loaded.login_rate_limit, unset.login_rate_limit);
            assert_eq!(loaded.app_base_url, unset.app_base_url);
            assert_eq!(loaded.mcp_client_hosts, unset.mcp_client_hosts);
            assert_eq!(loaded.signup_enabled, unset.signup_enabled);
            assert_eq!(loaded.max_tenants, unset.max_tenants);
            assert_eq!(
                loaded.signup_max_emails_per_hour,
                unset.signup_max_emails_per_hour
            );
            assert_eq!(
                loaded.signup_max_per_ip_per_hour,
                unset.signup_max_per_ip_per_hour
            );
            assert_eq!(
                loaded.signup_max_completed_per_email_per_day,
                unset.signup_max_completed_per_email_per_day
            );
            assert_eq!(loaded.secret_encryption_key, unset.secret_encryption_key);
            assert_eq!(loaded.secret_key_file, unset.secret_key_file);
            assert_eq!(
                loaded.secret_encryption_key_fallbacks,
                unset.secret_encryption_key_fallbacks
            );
            assert_eq!(loaded.smtp_overrides, unset.smtp_overrides);
            assert_eq!(loaded.captcha_overrides, unset.captcha_overrides);
            assert_eq!(loaded.email_worker, unset.email_worker);
            assert_eq!(loaded.sync_max_ops_per_batch, unset.sync_max_ops_per_batch);
            assert_eq!(loaded.tenant_max_tickets, unset.tenant_max_tickets);
            assert_eq!(
                loaded.tenant_max_comments_per_ticket,
                unset.tenant_max_comments_per_ticket
            );
            assert_eq!(loaded.tenant_max_users, unset.tenant_max_users);
            assert_eq!(
                loaded.db_statement_timeout_ms,
                unset.db_statement_timeout_ms
            );
            assert_eq!(
                loaded.notification_max_recipients_per_event,
                unset.notification_max_recipients_per_event
            );
            assert_eq!(
                loaded.notification_retention_days,
                unset.notification_retention_days
            );
        }
    }

    #[test]
    fn parses_captcha_env_overrides_and_redacts_secret_in_debug() {
        let map = std::collections::HashMap::from([
            ("DATABASE_URL", "postgres://user:pass@localhost/kinet"),
            ("CAPTCHA_PROVIDER", " recaptcha_enterprise "),
            ("CAPTCHA_SITE_KEY", " site-key-123 "),
            ("CAPTCHA_SECRET_KEY", " super-secret-captcha-key "),
            ("CAPTCHA_PROJECT_ID", " my-gcp-project "),
            ("CAPTCHA_RECAPTCHA_MODE", " score "),
            ("CAPTCHA_MIN_SCORE", " 0.7 "),
        ]);
        let cfg = Config::from_lookup(|key| map.get(key).map(|v| (*v).to_string()))
            .expect("valid CAPTCHA_* overrides must parse");
        assert_eq!(
            cfg.captcha_overrides.provider.as_deref(),
            Some("recaptcha_enterprise")
        );
        assert_eq!(
            cfg.captcha_overrides.site_key.as_deref(),
            Some("site-key-123")
        );
        assert_eq!(
            cfg.captcha_overrides.secret_key.as_deref(),
            Some(" super-secret-captcha-key ")
        );
        assert_eq!(
            cfg.captcha_overrides.project_id.as_deref(),
            Some("my-gcp-project")
        );
        assert_eq!(
            cfg.captcha_overrides.recaptcha_mode.as_deref(),
            Some("score")
        );
        assert_eq!(cfg.captcha_overrides.min_score.as_deref(), Some("0.7"));

        let debug_str = format!("{cfg:?}");
        assert!(!debug_str.contains("super-secret-captcha-key"));
        assert!(debug_str.contains("[REDACTED]"));
    }

    #[test]
    fn compose_files_pass_through_all_config_env_vars() {
        let all_vars = collect_all_config_env_vars();
        let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..");

        // AWS Compose loads secrets from env_file (*.env) and uses a single SSM-managed RSA keypair.
        const AWS_ENV_FILE_OR_FIXED_EXEMPTIONS: &[&str] = &[
            "JWT_PRIVATE_KEY_PEM",
            "JWT_PUBLIC_KEY_PEM",
            "JWT_SECONDARY_PUBLIC_KEY_PEM",
            "DECISION_API_KEY",
            "STORAGE_ACCESS_KEY_ID",
            "STORAGE_SECRET_ACCESS_KEY",
            "SMTP_PASSWORD",
            "CAPTCHA_SECRET_KEY",
        ];

        for (rel_path, exemptions) in [
            ("docker-compose.yml", &[][..]),
            (
                "infra/aws/docker-compose.yml",
                AWS_ENV_FILE_OR_FIXED_EXEMPTIONS,
            ),
        ] {
            let compose_path = repo_root.join(rel_path);
            let env_map = parse_kinet_api_compose_env(&compose_path);

            let missing: Vec<&str> = all_vars
                .iter()
                .map(String::as_str)
                .filter(|name| !exemptions.contains(name) && !env_map.contains_key(*name))
                .collect();
            assert!(
                missing.is_empty(),
                "{rel_path} is missing kinet-api environment variables: {missing:?}"
            );

            // Guard against copy-paste typos in `${VAR:-...}` interpolations.
            for (key, value) in &env_map {
                if let Some(rest) = value.strip_prefix("${") {
                    if let Some(inner) = rest.strip_suffix('}') {
                        let ref_var = inner.split([':', '-']).next().unwrap_or_default();
                        if !matches!(
                            key.as_str(),
                            "DATABASE_URL" | "CORS_ALLOWED_ORIGINS" | "APP_BASE_URL"
                        ) {
                            assert_eq!(
                                ref_var, key,
                                "{rel_path}: {key} references unexpected variable '{ref_var}' in '{value}'"
                            );
                        }
                    }
                }
            }
        }
    }
}
