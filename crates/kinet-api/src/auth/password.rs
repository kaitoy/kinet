use std::sync::{Arc, LazyLock, OnceLock};
use std::time::Duration;

use argon2::password_hash::SaltString;
use argon2::{Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version};
use rand::rngs::OsRng;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::config::{
    DEFAULT_PASSWORD_HASH_ACQUIRE_TIMEOUT_MS, DEFAULT_PASSWORD_HASH_MAX_CONCURRENT,
};
use crate::error::ApiError;

const MIN_PASSWORD_CHARS: usize = 12;
const MAX_PASSWORD_LEN: usize = 1024;

/// Bounded concurrency guard shared across all asynchronous Argon2id operations.
///
/// Each Argon2id hash/verify call allocates roughly 19 MiB of working memory; capping concurrent
/// operations prevents unauthenticated login bursts from exhausting process memory.
#[derive(Debug)]
pub struct PasswordHashLimiter {
    semaphore: Arc<Semaphore>,
    max_concurrent: usize,
    acquire_timeout: Duration,
}

impl PasswordHashLimiter {
    /// Construct a new limiter allowing at most `max_concurrent` (clamped to >= 1) simultaneous
    /// Argon2id operations and waiting up to `acquire_timeout` before failing fast with HTTP 503.
    pub fn new(max_concurrent: usize, acquire_timeout: Duration) -> Self {
        let max_concurrent = max_concurrent.max(1);
        Self {
            semaphore: Arc::new(Semaphore::new(max_concurrent)),
            max_concurrent,
            acquire_timeout,
        }
    }

    /// Return the configured maximum number of concurrent Argon2id operations.
    pub fn max_concurrent(&self) -> usize {
        self.max_concurrent
    }

    /// Return the number of currently available concurrency permits.
    pub fn available_permits(&self) -> usize {
        self.semaphore.available_permits()
    }

    /// Acquire an owned permit within the configured timeout, returning HTTP 503 with `Retry-After`
    /// when password hashing capacity is saturated.
    pub async fn acquire(&self) -> Result<OwnedSemaphorePermit, ApiError> {
        match tokio::time::timeout(
            self.acquire_timeout,
            Arc::clone(&self.semaphore).acquire_owned(),
        )
        .await
        {
            Ok(Ok(permit)) => Ok(permit),
            Ok(Err(err)) => Err(ApiError::Internal(anyhow::anyhow!(
                "password hash semaphore closed: {err}"
            ))),
            Err(_) => {
                let retry_after_secs = self.acquire_timeout.as_secs().max(1);
                tracing::warn!(
                    max_concurrent = self.max_concurrent,
                    timeout_ms = self.acquire_timeout.as_millis() as u64,
                    retry_after_secs,
                    "password hashing concurrency limit reached; rejecting request"
                );
                Err(ApiError::ServiceUnavailableWithRetry {
                    message: "authentication service is temporarily busy; please try again shortly"
                        .to_string(),
                    retry_after_secs,
                })
            }
        }
    }
}

static GLOBAL_LIMITER: OnceLock<Arc<PasswordHashLimiter>> = OnceLock::new();

/// Initialize the process-wide shared Argon2id concurrency limiter using startup configuration.
///
/// If already initialized, returns the existing shared limiter so all callers share one semaphore.
pub fn init_global_limiter(
    max_concurrent: usize,
    acquire_timeout: Duration,
) -> Arc<PasswordHashLimiter> {
    Arc::clone(
        GLOBAL_LIMITER
            .get_or_init(|| Arc::new(PasswordHashLimiter::new(max_concurrent, acquire_timeout))),
    )
}

/// Return the process-wide shared Argon2id concurrency limiter.
///
/// When [`init_global_limiter`] has not been called explicitly (for example in CLI subcommands or
/// direct library calls), this lazily initializes from `PASSWORD_HASH_MAX_CONCURRENT` and
/// `PASSWORD_HASH_ACQUIRE_TIMEOUT_MS` with safe built-in defaults.
pub fn global_limiter() -> &'static Arc<PasswordHashLimiter> {
    GLOBAL_LIMITER.get_or_init(|| {
        let max_concurrent = std::env::var("PASSWORD_HASH_MAX_CONCURRENT")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|v| (1..=32).contains(v))
            .unwrap_or(DEFAULT_PASSWORD_HASH_MAX_CONCURRENT);
        let timeout_ms = std::env::var("PASSWORD_HASH_ACQUIRE_TIMEOUT_MS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|v| (100..=30_000).contains(v))
            .unwrap_or(DEFAULT_PASSWORD_HASH_ACQUIRE_TIMEOUT_MS);
        Arc::new(PasswordHashLimiter::new(
            max_concurrent,
            Duration::from_millis(timeout_ms),
        ))
    })
}

/// Validate user-supplied plaintext password bounds (minimum `12` Unicode characters,
/// maximum `1024` UTF-8 bytes) before hashing.
pub fn validate_password_input(password: &str) -> Result<(), ApiError> {
    if password.is_empty() {
        return Err(ApiError::Validation(
            "password must not be empty".to_string(),
        ));
    }
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(ApiError::Validation(format!(
            "password must be at least {MIN_PASSWORD_CHARS} characters"
        )));
    }
    if password.len() > MAX_PASSWORD_LEN {
        return Err(ApiError::Validation(
            "password exceeds maximum length".to_string(),
        ));
    }
    Ok(())
}

/// Hash a plaintext password with Argon2id into a PHC string.
pub fn hash_password(password: &str) -> Result<String, ApiError> {
    validate_password_input(password)?;
    let salt = SaltString::generate(&mut OsRng);
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::default());
    argon2
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|err| ApiError::Internal(anyhow::anyhow!("failed to hash password: {err}")))
}

/// Verify a plaintext password against a stored Argon2id PHC hash string.
pub fn verify_password(password: &str, password_hash: &str) -> Result<bool, ApiError> {
    if password.is_empty() || password.len() > MAX_PASSWORD_LEN {
        return Ok(false);
    }
    let parsed_hash = PasswordHash::new(password_hash).map_err(|err| {
        ApiError::Internal(anyhow::anyhow!("invalid stored password hash: {err}"))
    })?;
    match Argon2::default().verify_password(password.as_bytes(), &parsed_hash) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::Password) => Ok(false),
        Err(err) => Err(ApiError::Internal(anyhow::anyhow!(
            "password verification failed: {err}"
        ))),
    }
}

/// Hash to verify against when a login names no existing account, so that the response takes as
/// long as for a wrong password. The result of that verification must be ignored.
pub fn dummy_password_hash() -> &'static str {
    static HASH: LazyLock<String> = LazyLock::new(|| {
        hash_password("no account has this password").expect("hashing a constant succeeds")
    });
    &HASH
}

/// Offload Argon2id password hashing to Tokio's blocking thread pool under the shared
/// process-wide concurrency limiter.
pub async fn hash_password_async(password: String) -> Result<String, ApiError> {
    hash_password_async_with_limiter(password, global_limiter()).await
}

/// Offload Argon2id password hashing to Tokio's blocking thread pool under an explicit
/// [`PasswordHashLimiter`].
///
/// The owned permit is moved into the blocking task so memory remains bounded even if the calling
/// HTTP request is cancelled mid-flight.
pub async fn hash_password_async_with_limiter(
    password: String,
    limiter: &PasswordHashLimiter,
) -> Result<String, ApiError> {
    validate_password_input(&password)?;
    let permit = limiter.acquire().await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        hash_password(&password)
    })
    .await
    .map_err(|err| ApiError::Internal(anyhow::anyhow!("password hash task failed: {err}")))?
}

/// Offload Argon2id password verification to Tokio's blocking thread pool under the shared
/// process-wide concurrency limiter.
pub async fn verify_password_async(
    password: String,
    password_hash: String,
) -> Result<bool, ApiError> {
    verify_password_async_with_limiter(password, password_hash, global_limiter()).await
}

/// Offload Argon2id password verification to Tokio's blocking thread pool under an explicit
/// [`PasswordHashLimiter`].
///
/// The owned permit is moved into the blocking task so memory remains bounded even if the calling
/// HTTP request is cancelled mid-flight.
pub async fn verify_password_async_with_limiter(
    password: String,
    password_hash: String,
    limiter: &PasswordHashLimiter,
) -> Result<bool, ApiError> {
    if password.is_empty() || password.len() > MAX_PASSWORD_LEN {
        return Ok(false);
    }
    let permit = limiter.acquire().await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        verify_password(&password, &password_hash)
    })
    .await
    .map_err(|err| ApiError::Internal(anyhow::anyhow!("password verify task failed: {err}")))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_with_argon2id_and_verifies_matching_password() {
        let hash = hash_password("correct horse battery staple").unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password("correct horse battery staple", &hash).unwrap());
        assert!(!verify_password("wrong password", &hash).unwrap());
    }

    #[test]
    fn dummy_hash_costs_as_much_as_a_real_one() {
        let real = hash_password("correct horse battery staple").unwrap();
        let (real, dummy) = (
            PasswordHash::new(&real).unwrap(),
            PasswordHash::new(dummy_password_hash()).unwrap(),
        );
        assert_eq!(dummy.algorithm, real.algorithm);
        assert_eq!(dummy.version, real.version);
        assert_eq!(dummy.params, real.params);
    }

    #[test]
    fn rejects_empty_short_or_oversized_password_on_hash() {
        assert!(matches!(hash_password(""), Err(ApiError::Validation(_))));
        assert!(matches!(
            validate_password_input("12345678901"),
            Err(ApiError::Validation(_))
        ));
        assert!(validate_password_input("123456789012").is_ok());
        assert!(validate_password_input("あいうえおかきくけこさし").is_ok());
        let oversized = "a".repeat(MAX_PASSWORD_LEN + 1);
        assert!(matches!(
            hash_password(&oversized),
            Err(ApiError::Validation(_))
        ));
    }

    #[tokio::test]
    async fn limiter_rejects_hash_and_verify_with_503_when_permits_exhausted() {
        let limiter = PasswordHashLimiter::new(1, Duration::from_millis(50));
        assert_eq!(limiter.max_concurrent(), 1);
        assert_eq!(limiter.available_permits(), 1);

        let held_permit = limiter
            .acquire()
            .await
            .expect("first permit should succeed");
        assert_eq!(limiter.available_permits(), 0);

        let hash_err = hash_password_async_with_limiter("ValidPassword123!".into(), &limiter)
            .await
            .expect_err("hash must fail when limiter is exhausted");
        assert!(matches!(
            hash_err,
            ApiError::ServiceUnavailableWithRetry {
                retry_after_secs: 1,
                ..
            }
        ));

        let verify_err = verify_password_async_with_limiter(
            "ValidPassword123!".into(),
            dummy_password_hash().to_string(),
            &limiter,
        )
        .await
        .expect_err("verify must fail when limiter is exhausted");
        assert!(matches!(
            verify_err,
            ApiError::ServiceUnavailableWithRetry {
                retry_after_secs: 1,
                ..
            }
        ));

        // Releasing the permit allows subsequent Argon2id work to proceed.
        drop(held_permit);
        assert_eq!(limiter.available_permits(), 1);
        let hash = hash_password_async_with_limiter("ValidPassword123!".into(), &limiter)
            .await
            .expect("hash should succeed after permit release");
        assert!(
            verify_password_async_with_limiter("ValidPassword123!".into(), hash, &limiter)
                .await
                .expect("verify should succeed after permit release")
        );
        assert_eq!(limiter.available_permits(), 1);
    }
}
