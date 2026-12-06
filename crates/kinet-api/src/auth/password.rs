use argon2::password_hash::SaltString;
use argon2::{Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version};
use rand::rngs::OsRng;

use crate::error::ApiError;

const MIN_NEW_PASSWORD_CHARS: usize = 8;
const MAX_PASSWORD_LEN: usize = 1024;

/// Validate user-supplied plaintext password bounds before hashing.
pub fn validate_password_input(password: &str) -> Result<(), ApiError> {
    if password.is_empty() {
        return Err(ApiError::Validation(
            "password must not be empty".to_string(),
        ));
    }
    if password.len() > MAX_PASSWORD_LEN {
        return Err(ApiError::Validation(
            "password exceeds maximum length".to_string(),
        ));
    }
    Ok(())
}

/// Validate a new password against the minimum character count (`8`) and maximum UTF-8 byte length (`1024`).
pub fn validate_new_password(password: &str) -> Result<(), ApiError> {
    if password.chars().count() < MIN_NEW_PASSWORD_CHARS {
        return Err(ApiError::Validation(format!(
            "password must be at least {MIN_NEW_PASSWORD_CHARS} characters"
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
    let parsed_hash = PasswordHash::new(password_hash)
        .map_err(|err| ApiError::Internal(anyhow::anyhow!("invalid stored password hash: {err}")))?;
    match Argon2::default().verify_password(password.as_bytes(), &parsed_hash) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::Password) => Ok(false),
        Err(err) => Err(ApiError::Internal(anyhow::anyhow!(
            "password verification failed: {err}"
        ))),
    }
}

/// Offload Argon2id password hashing to Tokio's blocking thread pool.
pub async fn hash_password_async(password: String) -> Result<String, ApiError> {
    validate_password_input(&password)?;
    tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(|err| ApiError::Internal(anyhow::anyhow!("password hash task failed: {err}")))?
}

/// Validate new-password bounds and offload Argon2id password hashing to Tokio's blocking thread pool.
pub async fn hash_new_password_async(password: String) -> Result<String, ApiError> {
    validate_new_password(&password)?;
    tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(|err| ApiError::Internal(anyhow::anyhow!("password hash task failed: {err}")))?
}

/// Offload Argon2id password verification to Tokio's blocking thread pool.
pub async fn verify_password_async(
    password: String,
    password_hash: String,
) -> Result<bool, ApiError> {
    tokio::task::spawn_blocking(move || verify_password(&password, &password_hash))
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
    fn rejects_empty_or_oversized_password_on_hash() {
        assert!(matches!(hash_password(""), Err(ApiError::Validation(_))));
        let oversized = "a".repeat(MAX_PASSWORD_LEN + 1);
        assert!(matches!(
            hash_password(&oversized),
            Err(ApiError::Validation(_))
        ));
    }

    #[test]
    fn validate_new_password_enforces_min_and_max_bounds() {
        assert!(matches!(
            validate_new_password(""),
            Err(ApiError::Validation(_))
        ));
        assert!(matches!(
            validate_new_password("1234567"),
            Err(ApiError::Validation(_))
        ));
        assert!(validate_new_password("12345678").is_ok());
        assert!(validate_new_password("あいうえおかきく").is_ok());
        let oversized = "a".repeat(MAX_PASSWORD_LEN + 1);
        assert!(matches!(
            validate_new_password(&oversized),
            Err(ApiError::Validation(_))
        ));
    }
}
