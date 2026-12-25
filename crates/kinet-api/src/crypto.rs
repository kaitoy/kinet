//! Pure-Rust AES-256-GCM encryption for stored secrets with key-rotation support.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use rand::rngs::OsRng;
use rand::RngCore;

const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const TOKEN_PREFIX: &str = "v1:";

/// Errors returned when loading encryption keys or encrypting/decrypting secret values.
///
/// Error messages intentionally omit key material, plaintext, and raw ciphertext payloads.
#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    /// An encryption key from the environment or key file failed decoding or length validation.
    #[error("invalid encryption key from {source_name}: {reason}")]
    InvalidKey {
        source_name: &'static str,
        reason: String,
    },
    /// Reading or creating the key file failed with an I/O error.
    #[error("failed to access secret key file '{path}': {source}")]
    KeyFileIo {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// A stored ciphertext token did not match the expected versioned format.
    #[error("invalid secret ciphertext: {0}")]
    InvalidCiphertext(&'static str),
    /// AES-256-GCM encryption failed.
    #[error("failed to encrypt secret value")]
    EncryptionFailed,
    /// No configured key could decrypt and authenticate the ciphertext.
    #[error("failed to decrypt secret value with configured keys")]
    DecryptionFailed,
}

/// AES-256-GCM cipher holding one primary key and optional fallback keys for rotation.
///
/// Ciphertext tokens use the versioned format `v1:<base64url-no-pad(nonce12 || ciphertext+tag)>`.
#[derive(Clone)]
pub struct SecretCipher {
    primary: Aes256Gcm,
    fallbacks: Vec<Aes256Gcm>,
}

impl fmt::Debug for SecretCipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretCipher")
            .field("fallback_count", &self.fallbacks.len())
            .finish()
    }
}

impl SecretCipher {
    /// Initialize a cipher from optional environment key material, a fallback key file path,
    /// and optional previous keys for decryption during key rotation.
    ///
    /// Resolution order for the primary key:
    /// 1. `key` (`SECRET_ENCRYPTION_KEY`) — invalid values fail immediately.
    /// 2. `key_file` (`SECRET_KEY_FILE`) — read and validate if present; invalid content fails immediately.
    /// 3. Otherwise generate a fresh CSPRNG 32-byte key, persist it to `key_file` (with `0600`
    ///    permissions on Unix), and log a warning.
    pub fn from_config(
        key: Option<&str>,
        key_file: &Path,
        fallbacks: &[String],
    ) -> Result<Self, CryptoError> {
        let primary_bytes = match key {
            Some(raw) => decode_key(raw.trim(), "SECRET_ENCRYPTION_KEY")?,
            None => load_or_generate_key_file(key_file)?,
        };
        let primary =
            Aes256Gcm::new_from_slice(&primary_bytes).map_err(|_| CryptoError::InvalidKey {
                source_name: "SECRET_ENCRYPTION_KEY",
                reason: "expected 32-byte AES-256 key".to_string(),
            })?;

        let mut fallback_ciphers = Vec::with_capacity(fallbacks.len());
        for raw_fallback in fallbacks {
            let bytes = decode_key(raw_fallback.trim(), "SECRET_ENCRYPTION_KEY_FALLBACKS")?;
            let cipher =
                Aes256Gcm::new_from_slice(&bytes).map_err(|_| CryptoError::InvalidKey {
                    source_name: "SECRET_ENCRYPTION_KEY_FALLBACKS",
                    reason: "expected 32-byte AES-256 key".to_string(),
                })?;
            fallback_ciphers.push(cipher);
        }

        Ok(Self {
            primary,
            fallbacks: fallback_ciphers,
        })
    }

    /// Build a cipher using a fresh ephemeral in-memory key (for tests only).
    ///
    /// Never reads from or writes to disk.
    pub fn for_test_ephemeral() -> Self {
        let mut key_bytes = [0_u8; KEY_LEN];
        OsRng.fill_bytes(&mut key_bytes);
        let primary =
            Aes256Gcm::new_from_slice(&key_bytes).expect("32-byte ephemeral key must be valid");
        Self {
            primary,
            fallbacks: Vec::new(),
        }
    }

    /// Return `true` when one or more fallback rotation keys are configured.
    pub fn has_fallbacks(&self) -> bool {
        !self.fallbacks.is_empty()
    }

    /// Encrypt `plaintext` with the primary key and a fresh random 12-byte nonce.
    pub fn encrypt(&self, plaintext: &str) -> Result<String, CryptoError> {
        let mut nonce_bytes = [0_u8; NONCE_LEN];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ciphertext = self
            .primary
            .encrypt(nonce, plaintext.as_bytes())
            .map_err(|_| CryptoError::EncryptionFailed)?;

        let mut combined = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        combined.extend_from_slice(&nonce_bytes);
        combined.extend_from_slice(&ciphertext);
        Ok(format!(
            "{TOKEN_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(combined)
        ))
    }

    /// Decrypt a `v1:` token using the primary key first, then each fallback key in order.
    pub fn decrypt(&self, token: &str) -> Result<String, CryptoError> {
        self.decrypt_with_source(token)
            .map(|(plaintext, _)| plaintext)
    }

    /// Re-encrypt `token` under the primary key if it currently decrypts only via a fallback key.
    ///
    /// Returns `Ok(None)` when `token` is already encrypted with the primary key.
    pub fn rotate(&self, token: &str) -> Result<Option<String>, CryptoError> {
        let (plaintext, used_primary) = self.decrypt_with_source(token)?;
        if used_primary {
            Ok(None)
        } else {
            Ok(Some(self.encrypt(&plaintext)?))
        }
    }

    fn decrypt_with_source(&self, token: &str) -> Result<(String, bool), CryptoError> {
        let encoded = token
            .strip_prefix(TOKEN_PREFIX)
            .ok_or(CryptoError::InvalidCiphertext("unsupported version prefix"))?;
        let raw = URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| CryptoError::InvalidCiphertext("invalid base64 payload"))?;
        if raw.len() < NONCE_LEN + TAG_LEN {
            return Err(CryptoError::InvalidCiphertext("payload too short"));
        }

        let (nonce_bytes, ciphertext) = raw.split_at(NONCE_LEN);
        let nonce = Nonce::from_slice(nonce_bytes);

        if let Ok(bytes) = self.primary.decrypt(nonce, ciphertext) {
            let plaintext = String::from_utf8(bytes)
                .map_err(|_| CryptoError::InvalidCiphertext("plaintext is not valid UTF-8"))?;
            return Ok((plaintext, true));
        }

        for fallback in &self.fallbacks {
            if let Ok(bytes) = fallback.decrypt(nonce, ciphertext) {
                let plaintext = String::from_utf8(bytes)
                    .map_err(|_| CryptoError::InvalidCiphertext("plaintext is not valid UTF-8"))?;
                return Ok((plaintext, false));
            }
        }

        Err(CryptoError::DecryptionFailed)
    }
}

fn decode_key(raw: &str, source_name: &'static str) -> Result<[u8; KEY_LEN], CryptoError> {
    if raw.is_empty() {
        return Err(CryptoError::InvalidKey {
            source_name,
            reason: "key must not be empty".to_string(),
        });
    }

    let decoded = if raw.contains('=') {
        URL_SAFE.decode(raw)
    } else {
        URL_SAFE_NO_PAD.decode(raw)
    }
    .map_err(|_| CryptoError::InvalidKey {
        source_name,
        reason: "must be valid URL-safe base64 encoding 32 bytes".to_string(),
    })?;

    if decoded.len() != KEY_LEN {
        return Err(CryptoError::InvalidKey {
            source_name,
            reason: format!("expected {KEY_LEN} decoded bytes, got {}", decoded.len()),
        });
    }

    let mut key = [0_u8; KEY_LEN];
    key.copy_from_slice(&decoded);
    Ok(key)
}

fn load_or_generate_key_file(key_file: &Path) -> Result<[u8; KEY_LEN], CryptoError> {
    match fs::read_to_string(key_file) {
        Ok(contents) => decode_key(contents.trim(), "SECRET_KEY_FILE"),
        Err(err) if err.kind() == ErrorKind::NotFound => generate_and_persist_key_file(key_file),
        Err(source) => Err(CryptoError::KeyFileIo {
            path: key_file.to_path_buf(),
            source,
        }),
    }
}

fn generate_and_persist_key_file(key_file: &Path) -> Result<[u8; KEY_LEN], CryptoError> {
    if let Some(parent) = key_file.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|source| CryptoError::KeyFileIo {
            path: key_file.to_path_buf(),
            source,
        })?;
    }

    let mut key_bytes = [0_u8; KEY_LEN];
    OsRng.fill_bytes(&mut key_bytes);
    let encoded = URL_SAFE_NO_PAD.encode(key_bytes);

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    match options.open(key_file) {
        Ok(mut file) => {
            file.write_all(encoded.as_bytes())
                .and_then(|_| file.flush())
                .map_err(|source| CryptoError::KeyFileIo {
                    path: key_file.to_path_buf(),
                    source,
                })?;

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Err(err) = fs::set_permissions(key_file, fs::Permissions::from_mode(0o600)) {
                    tracing::warn!(
                        path = %key_file.display(),
                        error = %err,
                        "failed to restrict secret key file permissions to 0600"
                    );
                }
            }

            tracing::warn!(
                path = %key_file.display(),
                "generated new secret encryption key file; back it up or set SECRET_ENCRYPTION_KEY"
            );
            Ok(key_bytes)
        }
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            let contents =
                fs::read_to_string(key_file).map_err(|source| CryptoError::KeyFileIo {
                    path: key_file.to_path_buf(),
                    source,
                })?;
            decode_key(contents.trim(), "SECRET_KEY_FILE")
        }
        Err(source) => Err(CryptoError::KeyFileIo {
            path: key_file.to_path_buf(),
            source,
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
    use base64::Engine;
    use uuid::Uuid;

    use super::*;

    fn test_key(byte: u8) -> String {
        URL_SAFE_NO_PAD.encode([byte; 32])
    }

    fn temp_key_path() -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("kinet-crypto-test-{}", Uuid::now_v7()));
        let key_file = dir.join(".secret_key");
        (dir, key_file)
    }

    #[test]
    fn encrypt_decrypt_roundtrip_and_unique_nonces() {
        let (_dir, key_file) = temp_key_path();
        let key = test_key(0x11);
        let cipher = SecretCipher::from_config(Some(&key), &key_file, &[])
            .expect("valid key should initialize cipher");
        assert!(!cipher.has_fallbacks());

        let token1 = cipher
            .encrypt("s3cret")
            .expect("first encrypt should succeed");
        let token2 = cipher
            .encrypt("s3cret")
            .expect("second encrypt should succeed");
        assert!(
            token1.starts_with("v1:"),
            "expected v1: prefix, got {token1}"
        );
        assert!(
            token2.starts_with("v1:"),
            "expected v1: prefix, got {token2}"
        );
        assert_ne!(token1, token2, "each encryption must use a unique nonce");

        assert_eq!(cipher.decrypt(&token1).unwrap(), "s3cret");
        assert_eq!(cipher.decrypt(&token2).unwrap(), "s3cret");
        assert!(!token1.contains("s3cret"));

        let ephemeral = SecretCipher::for_test_ephemeral();
        let eph_token = ephemeral.encrypt("ephemeral").unwrap();
        assert_eq!(ephemeral.decrypt(&eph_token).unwrap(), "ephemeral");
    }

    #[test]
    fn fallback_key_decrypts_and_rotates_to_primary() {
        let (_dir, key_file) = temp_key_path();
        let old_key = test_key(0x22);
        let new_key = URL_SAFE.encode([0x33; 32]); // padded URL-safe base64 must also be accepted

        let old_cipher = SecretCipher::from_config(Some(&old_key), &key_file, &[])
            .expect("old cipher should load");
        let old_token = old_cipher.encrypt("smtp-pass").unwrap();

        let new_only_cipher = SecretCipher::from_config(Some(&new_key), &key_file, &[])
            .expect("new-only cipher should load");
        assert!(
            new_only_cipher.decrypt(&old_token).is_err(),
            "new-only cipher must reject token encrypted with old key"
        );

        let rotating_cipher =
            SecretCipher::from_config(Some(&new_key), &key_file, std::slice::from_ref(&old_key))
                .expect("rotating cipher should load");
        assert!(rotating_cipher.has_fallbacks());
        assert_eq!(rotating_cipher.decrypt(&old_token).unwrap(), "smtp-pass");

        let rotated = rotating_cipher
            .rotate(&old_token)
            .expect("rotate should succeed")
            .expect("token from fallback key must be re-encrypted");
        assert!(rotated.starts_with("v1:"));
        assert_eq!(new_only_cipher.decrypt(&rotated).unwrap(), "smtp-pass");
        assert_eq!(
            rotating_cipher.rotate(&rotated).unwrap(),
            None,
            "token already encrypted with primary key must return None"
        );
    }

    #[test]
    fn key_file_auto_generates_and_reloads_and_rejects_corrupt_key() {
        let (dir, key_file) = temp_key_path();
        let first = SecretCipher::from_config(None, &key_file, &[])
            .expect("missing key file should auto-generate");
        assert!(key_file.exists(), "key file must be persisted");
        let token = first.encrypt("persisted").unwrap();

        let reloaded = SecretCipher::from_config(None, &key_file, &[])
            .expect("existing key file should reload");
        assert_eq!(reloaded.decrypt(&token).unwrap(), "persisted");

        // Corrupt key file fails fast.
        fs::write(&key_file, "not-valid-base64!!!").unwrap();
        assert!(
            SecretCipher::from_config(None, &key_file, &[]).is_err(),
            "corrupt key file must fail"
        );

        // Invalid SECRET_ENCRYPTION_KEY fails fast (does not fall back to key file).
        assert!(
            SecretCipher::from_config(Some("too-short"), &key_file, &[]).is_err(),
            "invalid env key must fail"
        );

        // Invalid fallback key fails fast.
        let valid_primary = test_key(0x44);
        assert!(
            SecretCipher::from_config(
                Some(&valid_primary),
                &key_file,
                &["bad-fallback".to_string()],
            )
            .is_err(),
            "invalid fallback key must fail"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
