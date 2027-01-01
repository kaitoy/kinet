//! RFC 6238 TOTP cryptography, encrypted MFA challenge/device cookies, and secret key rotation.

use std::fmt::Write;

use axum::http::{HeaderMap, HeaderValue};
use hmac::{Hmac, Mac};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sqlx::{PgPool, Postgres, Transaction};
use subtle::ConstantTimeEq;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::routes::{build_auth_cookie_header, extract_cookie};
use crate::crypto::SecretCipher;
use crate::error::ApiError;

/// HttpOnly cookie holding an encrypted pending TOTP enrollment or verification challenge.
pub const TOTP_CHALLENGE_COOKIE_NAME: &str = "kinet_totp_challenge";

/// HttpOnly cookie marking a browser as trusted for a single user for 30 days.
pub const TOTP_DEVICE_COOKIE_NAME: &str = "kinet_totp_device";

/// Lifetime of a pending TOTP login challenge cookie in seconds (5 minutes).
pub const TOTP_CHALLENGE_TTL_SECS: i64 = 300;

/// Lifetime of a remembered-device MFA cookie in seconds (30 days).
pub const TOTP_DEVICE_TTL_SECS: i64 = 30 * 86_400;

/// RFC 6238 TOTP time-step duration in seconds.
pub const TOTP_PERIOD_SECS: u64 = 30;

const TOTP_SECRET_BYTES: usize = 20;
const TOTP_DIGITS: usize = 6;
const TOTP_SKEW_STEPS: i64 = 1;
const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

type HmacSha1 = Hmac<Sha1>;

/// Mode of a pending two-step TOTP login challenge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TotpChallengeMode {
    /// User must scan or enter a fresh secret and confirm a code to enroll.
    Enroll,
    /// User must enter a code from their already enrolled authenticator app.
    Verify,
}

/// Encrypted payload carried in [`TOTP_CHALLENGE_COOKIE_NAME`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TotpChallengePayload {
    /// Identifier of the user completing the second login step.
    pub user_id: Uuid,
    /// Tenant slug used for rate-limit scoping (empty for super admins).
    pub tenant_slug: String,
    /// Normalized user email used for rate-limit scoping.
    pub email: String,
    /// Whether this challenge enrolls a new secret or verifies an existing one.
    pub mode: TotpChallengeMode,
    /// Candidate Base32 TOTP secret awaiting confirmation in [`TotpChallengeMode::Enroll`].
    pub pending_secret: Option<String>,
    /// Password hash verified during step 1 to invalidate the challenge if the password changes.
    pub expected_password_hash: String,
    /// Device epoch observed during step 1 to invalidate the challenge after MFA resets, disables, password changes, or competing enrollments.
    pub expected_device_epoch: i64,
    /// Unix timestamp (seconds) when this challenge expires.
    pub exp: i64,
}

/// Encrypted payload carried in [`TOTP_DEVICE_COOKIE_NAME`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TotpDevicePayload {
    /// Identifier of the user whose browser is trusted.
    pub user_id: Uuid,
    /// Must match `users.totp_device_epoch` for the cookie to remain valid.
    pub device_epoch: i64,
    /// Unix timestamp (seconds) when this remembered-device token expires.
    pub exp: i64,
}

/// `SET` assignments on `users` that remove the enrolled authenticator and forget remembered
/// devices. `totp_enabled` stays as it is, so an account with MFA enrolls again at the next sign-in.
pub(crate) const CLEAR_AUTHENTICATOR_SQL: &str = "totp_secret = NULL,
     totp_last_step = NULL,
     totp_device_epoch = totp_device_epoch + 1";

/// Invalidate the remembered-device cookies of a user, whose password changed.
pub(crate) async fn forget_devices_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE users
         SET totp_device_epoch = totp_device_epoch + 1, updated_at = NOW()
         WHERE id = $1",
    )
    .bind(user_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Generate a fresh 160-bit TOTP secret encoded as uppercase unpadded RFC 4648 Base32 (32 chars).
pub fn generate_secret_base32() -> String {
    let mut bytes = [0u8; TOTP_SECRET_BYTES];
    OsRng.fill_bytes(&mut bytes);
    base32_encode(&bytes)
}

/// Strip ASCII whitespace from `raw` and ensure exactly 6 ASCII digits remain.
pub fn normalize_totp_code(raw: &str) -> Result<String, ApiError> {
    let cleaned: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if cleaned.len() != TOTP_DIGITS || !cleaned.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ApiError::Validation(
            "verification code must be 6 digits".to_string(),
        ));
    }
    Ok(cleaned)
}

/// Compute the 6-digit zero-padded RFC 6238 HMAC-SHA1 TOTP code for `time_step`.
pub fn generate_totp_code(secret_base32: &str, time_step: i64) -> Result<String, ApiError> {
    let key = decode_secret_key(secret_base32)?;
    let counter = u64::try_from(time_step)
        .map_err(|_| ApiError::Validation("TOTP time step must be non-negative".to_string()))?;
    compute_totp_code(&key, counter)
}

/// Verify a user-submitted TOTP code within the `±1` step window with replay protection.
///
/// Validates code syntax first (returning `Err(ApiError::Validation(_))` for malformed input).
/// Checks steps `now_step - 1`, `now_step`, and `now_step + 1` in constant time, rejects any
/// matched step `<= last_step` with `Ok(None)`, and returns `Ok(Some(matched_step))` on match.
pub fn verify_totp_code(
    secret_base32: &str,
    raw_code: &str,
    now_unix: i64,
    last_step: Option<i64>,
) -> Result<Option<i64>, ApiError> {
    let code = normalize_totp_code(raw_code)?;
    let key = decode_secret_key(secret_base32)?;
    let now_step = now_unix.div_euclid(TOTP_PERIOD_SECS as i64);

    let mut matched_step: Option<i64> = None;
    for offset in -TOTP_SKEW_STEPS..=TOTP_SKEW_STEPS {
        let Some(step) = now_step.checked_add(offset) else {
            continue;
        };
        let Ok(counter) = u64::try_from(step) else {
            continue;
        };
        let candidate = compute_totp_code(&key, counter)?;
        if bool::from(candidate.as_bytes().ct_eq(code.as_bytes())) {
            matched_step = Some(step);
        }
    }

    let Some(step) = matched_step else {
        return Ok(None);
    };
    if let Some(prev_step) = last_step {
        if step <= prev_step {
            return Ok(None);
        }
    }
    Ok(Some(step))
}

/// Build an `otpauth://totp/...` URI compatible with standard authenticator apps.
pub fn build_otpauth_uri(tenant_slug: &str, email: &str, secret_base32: &str) -> String {
    let label = if tenant_slug.is_empty() {
        format!("kinet:{email}")
    } else {
        format!("kinet:{tenant_slug}/{email}")
    };
    let encoded_label = percent_encode_rfc3986(&label);
    format!(
        "otpauth://totp/{encoded_label}?secret={secret_base32}&issuer=kinet&algorithm=SHA1&digits={TOTP_DIGITS}&period={TOTP_PERIOD_SECS}"
    )
}

/// Encrypt `payload` into a `Set-Cookie` header for [`TOTP_CHALLENGE_COOKIE_NAME`].
pub fn encode_challenge_cookie(
    cipher: &SecretCipher,
    payload: &TotpChallengePayload,
    secure: bool,
) -> Result<HeaderValue, ApiError> {
    encode_encrypted_cookie(
        cipher,
        TOTP_CHALLENGE_COOKIE_NAME,
        payload,
        TOTP_CHALLENGE_TTL_SECS,
        secure,
    )
}

/// Extract, decrypt, and validate expiration of [`TOTP_CHALLENGE_COOKIE_NAME`] from `headers`.
pub fn decode_challenge_cookie(
    cipher: &SecretCipher,
    headers: &HeaderMap,
    now_unix: i64,
) -> Option<TotpChallengePayload> {
    decode_encrypted_cookie::<TotpChallengePayload>(cipher, headers, TOTP_CHALLENGE_COOKIE_NAME)
        .filter(|payload| payload.exp > now_unix)
}

/// Build a `Set-Cookie` header clearing [`TOTP_CHALLENGE_COOKIE_NAME`].
pub fn clear_challenge_cookie(secure: bool) -> Result<HeaderValue, ApiError> {
    build_auth_cookie_header(TOTP_CHALLENGE_COOKIE_NAME, "", 0, secure)
}

/// Encrypt `payload` into a `Set-Cookie` header for [`TOTP_DEVICE_COOKIE_NAME`].
pub fn encode_device_cookie(
    cipher: &SecretCipher,
    payload: &TotpDevicePayload,
    secure: bool,
) -> Result<HeaderValue, ApiError> {
    encode_encrypted_cookie(
        cipher,
        TOTP_DEVICE_COOKIE_NAME,
        payload,
        TOTP_DEVICE_TTL_SECS,
        secure,
    )
}

/// Extract, decrypt, and validate expiration of [`TOTP_DEVICE_COOKIE_NAME`] from `headers`.
pub fn decode_device_cookie(
    cipher: &SecretCipher,
    headers: &HeaderMap,
    now_unix: i64,
) -> Option<TotpDevicePayload> {
    decode_encrypted_cookie::<TotpDevicePayload>(cipher, headers, TOTP_DEVICE_COOKIE_NAME)
        .filter(|payload| payload.exp > now_unix)
}

/// Build a `Set-Cookie` header clearing [`TOTP_DEVICE_COOKIE_NAME`].
pub fn clear_device_cookie(secure: bool) -> Result<HeaderValue, ApiError> {
    build_auth_cookie_header(TOTP_DEVICE_COOKIE_NAME, "", 0, secure)
}

/// Re-encrypt stored `users.totp_secret` ciphertexts decrypted via fallback keys under the primary key.
///
/// Updates all of them in one statement. Secrets that no key decrypts are logged and left alone.
/// Returns `Ok(0)` without querying when `cipher.has_fallbacks()` is `false`.
pub async fn rotate_totp_secrets(pool: &PgPool, cipher: &SecretCipher) -> Result<u64, ApiError> {
    if !cipher.has_fallbacks() {
        return Ok(0);
    }

    let rows: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, totp_secret FROM users WHERE totp_secret IS NOT NULL")
            .fetch_all(pool)
            .await?;

    let (mut user_ids, mut old_secrets, mut new_secrets) = (Vec::new(), Vec::new(), Vec::new());
    for (user_id, ciphertext) in rows {
        match cipher.rotate(&ciphertext) {
            Ok(Some(rotated)) => {
                user_ids.push(user_id);
                old_secrets.push(ciphertext);
                new_secrets.push(rotated);
            }
            Ok(None) => {}
            Err(err) => {
                tracing::error!(%user_id, error = %err, "failed to rotate a stored TOTP secret");
            }
        }
    }
    if user_ids.is_empty() {
        return Ok(0);
    }

    // Comparing the old secret keeps one that was replaced since the SELECT.
    let rotated_count = sqlx::query(
        "UPDATE users u
         SET totp_secret = r.new_secret
         FROM UNNEST($1::uuid[], $2::text[], $3::text[]) AS r(id, old_secret, new_secret)
         WHERE u.id = r.id AND u.totp_secret = r.old_secret",
    )
    .bind(&user_ids)
    .bind(&old_secrets)
    .bind(&new_secrets)
    .execute(pool)
    .await?
    .rows_affected();

    tracing::warn!(
        rotated = rotated_count,
        "rotated stored TOTP secret ciphertexts to the primary encryption key"
    );
    Ok(rotated_count)
}

fn decode_secret_key(secret_base32: &str) -> Result<Vec<u8>, ApiError> {
    let key = base32_decode(secret_base32)?;
    if key.is_empty() {
        return Err(ApiError::Validation("invalid TOTP secret".to_string()));
    }
    Ok(key)
}

fn compute_totp_code(key: &[u8], counter: u64) -> Result<String, ApiError> {
    let mut mac = HmacSha1::new_from_slice(key)
        .map_err(|_| ApiError::Validation("invalid TOTP secret".to_string()))?;
    mac.update(&counter.to_be_bytes());
    let digest = mac.finalize().into_bytes();

    // RFC 4226 dynamic truncation.
    let offset = (digest[digest.len() - 1] & 0x0f) as usize;
    let binary = u32::from_be_bytes([
        digest[offset] & 0x7f,
        digest[offset + 1],
        digest[offset + 2],
        digest[offset + 3],
    ]);
    let code = binary % 1_000_000;
    Ok(format!("{code:06}"))
}

fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity((bytes.len() * 8).div_ceil(5));
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;

    for &byte in bytes {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let idx = ((buffer >> bits) & 0x1f) as usize;
            out.push(BASE32_ALPHABET[idx] as char);
        }
    }

    if bits > 0 {
        let idx = ((buffer << (5 - bits)) & 0x1f) as usize;
        out.push(BASE32_ALPHABET[idx] as char);
    }

    out
}

fn base32_decode(input: &str) -> Result<Vec<u8>, ApiError> {
    let mut cleaned_len: usize = 0;
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    let mut out = Vec::with_capacity((input.len() * 5) / 8);

    for byte in input.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a',
            b'2'..=b'7' => byte - b'2' + 26,
            _ => {
                return Err(ApiError::Validation(
                    "invalid base32 TOTP secret".to_string(),
                ))
            }
        };
        cleaned_len += 1;
        buffer = (buffer << 5) | u32::from(value);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1u32 << bits) - 1;
        }
    }

    if matches!(cleaned_len % 8, 1 | 3 | 6) {
        return Err(ApiError::Validation(
            "invalid base32 TOTP secret".to_string(),
        ));
    }
    if bits > 0 && buffer != 0 {
        return Err(ApiError::Validation(
            "invalid base32 TOTP secret".to_string(),
        ));
    }

    Ok(out)
}

fn percent_encode_rfc3986(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn encode_encrypted_cookie<T: Serialize>(
    cipher: &SecretCipher,
    name: &str,
    payload: &T,
    max_age_secs: i64,
    secure: bool,
) -> Result<HeaderValue, ApiError> {
    let json = serde_json::to_string(payload)
        .map_err(|err| ApiError::Internal(anyhow::anyhow!("failed to serialize cookie: {err}")))?;
    let encrypted = cipher
        .encrypt(&json)
        .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))?;
    build_auth_cookie_header(name, &encrypted, max_age_secs, secure)
}

fn decode_encrypted_cookie<T: DeserializeOwned>(
    cipher: &SecretCipher,
    headers: &HeaderMap,
    name: &str,
) -> Option<T> {
    let raw = extract_cookie(headers, name)?;
    let plaintext = cipher.decrypt(&raw).ok()?;
    serde_json::from_str(&plaintext).ok()
}

#[cfg(test)]
mod tests {
    use axum::http::header;

    use super::*;

    fn cookie_header_from_set_cookie(set_cookie: &HeaderValue) -> HeaderMap {
        let pair = set_cookie
            .to_str()
            .expect("Set-Cookie must be ASCII")
            .split(';')
            .next()
            .expect("Set-Cookie must contain name=value");
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, HeaderValue::from_str(pair).unwrap());
        headers
    }

    #[test]
    fn base32_roundtrip_and_rfc4648_vectors() {
        // RFC 4648 Section 10 test vectors (unpadded uppercase).
        let vectors = [
            (b"".as_slice(), ""),
            (b"f", "MY"),
            (b"fo", "MZXQ"),
            (b"foo", "MZXW6"),
            (b"foob", "MZXW6YQ"),
            (b"fooba", "MZXW6YTB"),
            (b"foobar", "MZXW6YTBOI"),
        ];
        for (raw, expected) in vectors {
            assert_eq!(base32_encode(raw), expected);
            assert_eq!(base32_decode(expected).unwrap(), raw);
        }

        // Case-insensitivity and whitespace tolerance when decoding user-entered secrets.
        assert_eq!(base32_decode("mzxw 6ytb\toi").unwrap(), b"foobar");

        let generated = generate_secret_base32();
        assert_eq!(generated.len(), 32);
        assert!(generated
            .bytes()
            .all(|b| b.is_ascii_uppercase() || (b'2'..=b'7').contains(&b)));
        assert_eq!(base32_decode(&generated).unwrap().len(), 20);

        // Invalid Base32 inputs must be rejected.
        assert!(base32_decode("MZXW6===").is_err());
        assert!(base32_decode("INVALID0189").is_err());
        assert!(base32_decode("A").is_err()); // impossible trailing 1-char length
    }

    #[test]
    fn totp_matches_rfc6238_sha1_vectors() {
        // RFC 6238 Appendix B SHA-1 secret: ASCII "12345678901234567890" (20 bytes).
        let secret = base32_encode(b"12345678901234567890");
        assert_eq!(
            generate_totp_code(&secret, 59 / TOTP_PERIOD_SECS as i64).unwrap(),
            "287082"
        );
        assert_eq!(
            generate_totp_code(&secret, 1_111_111_109 / TOTP_PERIOD_SECS as i64).unwrap(),
            "081804"
        );
        assert_eq!(
            generate_totp_code(&secret, 1_234_567_890 / TOTP_PERIOD_SECS as i64).unwrap(),
            "005924"
        );
    }

    #[test]
    fn verify_totp_code_accepts_skew_window_strips_whitespace_and_rejects_replay() {
        let secret = base32_encode(b"12345678901234567890");
        let now_unix = 1_234_567_890_i64;
        let now_step = now_unix / TOTP_PERIOD_SECS as i64;

        let prev_code = generate_totp_code(&secret, now_step - 1).unwrap();
        let curr_code = generate_totp_code(&secret, now_step).unwrap();
        let next_code = generate_totp_code(&secret, now_step + 1).unwrap();
        let too_old = generate_totp_code(&secret, now_step - 2).unwrap();
        let too_new = generate_totp_code(&secret, now_step + 2).unwrap();

        // Whitespace stripped and accepted.
        let spaced = format!("{} {}", &curr_code[..3], &curr_code[3..]);
        assert_eq!(
            verify_totp_code(&secret, &spaced, now_unix, None).unwrap(),
            Some(now_step)
        );
        assert_eq!(normalize_totp_code(" 123 456\t\n").unwrap(), "123456");

        // Malformed codes return Validation error.
        assert!(matches!(
            verify_totp_code(&secret, "12ab56", now_unix, None),
            Err(ApiError::Validation(_))
        ));
        assert!(matches!(
            verify_totp_code(&secret, "", now_unix, None),
            Err(ApiError::Validation(_))
        ));
        assert!(matches!(
            verify_totp_code(&secret, "12345", now_unix, None),
            Err(ApiError::Validation(_))
        ));
        assert!(matches!(
            verify_totp_code(&secret, "1234567", now_unix, None),
            Err(ApiError::Validation(_))
        ));

        // ±1 step skew window accepted.
        assert_eq!(
            verify_totp_code(&secret, &prev_code, now_unix, None).unwrap(),
            Some(now_step - 1)
        );
        assert_eq!(
            verify_totp_code(&secret, &next_code, now_unix, None).unwrap(),
            Some(now_step + 1)
        );

        // Outside ±1 step rejected with Ok(None).
        assert_eq!(
            verify_totp_code(&secret, &too_old, now_unix, None).unwrap(),
            None
        );
        assert_eq!(
            verify_totp_code(&secret, &too_new, now_unix, None).unwrap(),
            None
        );

        // Replay protection: matched_step <= last_step returns Ok(None).
        assert_eq!(
            verify_totp_code(&secret, &curr_code, now_unix, Some(now_step)).unwrap(),
            None
        );
        assert_eq!(
            verify_totp_code(&secret, &prev_code, now_unix, Some(now_step)).unwrap(),
            None
        );
        assert_eq!(
            verify_totp_code(&secret, &next_code, now_unix, Some(now_step)).unwrap(),
            Some(now_step + 1)
        );
    }

    #[test]
    fn build_otpauth_uri_formats_tenant_and_super_admin_labels() {
        let secret = "JBSWY3DPEHPK3PXP";

        let tenant_uri = build_otpauth_uri("acme corp", "alice+ops@example.com", secret);
        assert_eq!(
            tenant_uri,
            "otpauth://totp/kinet%3Aacme%20corp%2Falice%2Bops%40example.com?secret=JBSWY3DPEHPK3PXP&issuer=kinet&algorithm=SHA1&digits=6&period=30"
        );

        let admin_uri = build_otpauth_uri("", "root+1@example.com", secret);
        assert_eq!(
            admin_uri,
            "otpauth://totp/kinet%3Aroot%2B1%40example.com?secret=JBSWY3DPEHPK3PXP&issuer=kinet&algorithm=SHA1&digits=6&period=30"
        );
    }

    #[test]
    fn challenge_and_device_cookies_encrypt_decrypt_and_reject_expired() {
        let cipher = SecretCipher::for_test_ephemeral();
        let now = 1_700_000_000_i64;
        let user_id = Uuid::now_v7();

        let challenge = TotpChallengePayload {
            user_id,
            tenant_slug: "acme".to_string(),
            email: "alice@example.com".to_string(),
            mode: TotpChallengeMode::Enroll,
            pending_secret: Some("JBSWY3DPEHPK3PXP".to_string()),
            expected_password_hash: "$argon2id$hash".to_string(),
            expected_device_epoch: 3,
            exp: now + TOTP_CHALLENGE_TTL_SECS,
        };

        let challenge_cookie_plain = encode_challenge_cookie(&cipher, &challenge, false).unwrap();
        let challenge_str = challenge_cookie_plain.to_str().unwrap();
        assert!(challenge_str.starts_with(&format!("{TOTP_CHALLENGE_COOKIE_NAME}=v1:")));
        assert!(challenge_str.contains("; HttpOnly; SameSite=Lax; Path=/api/v1/auth; Max-Age=300"));
        assert!(!challenge_str.contains("; Secure"));
        assert!(!challenge_str.contains("JBSWY3DPEHPK3PXP"));
        assert!(!challenge_str.contains("alice@example.com"));

        let challenge_cookie_secure = encode_challenge_cookie(&cipher, &challenge, true).unwrap();
        assert!(challenge_cookie_secure
            .to_str()
            .unwrap()
            .ends_with("; Secure"));

        let challenge_headers = cookie_header_from_set_cookie(&challenge_cookie_secure);
        assert_eq!(
            decode_challenge_cookie(&cipher, &challenge_headers, now),
            Some(challenge.clone())
        );
        assert_eq!(
            decode_challenge_cookie(&cipher, &challenge_headers, challenge.exp),
            None
        );

        let mut bad_headers = HeaderMap::new();
        bad_headers.insert(
            header::COOKIE,
            HeaderValue::from_str(&format!("{TOTP_CHALLENGE_COOKIE_NAME}=v1:corrupted")).unwrap(),
        );
        assert_eq!(decode_challenge_cookie(&cipher, &bad_headers, now), None);

        let cleared_challenge = clear_challenge_cookie(true).unwrap();
        assert_eq!(
            cleared_challenge.to_str().unwrap(),
            format!(
                "{TOTP_CHALLENGE_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/api/v1/auth; Max-Age=0; Secure"
            )
        );
        let cleared_challenge_insecure = clear_challenge_cookie(false).unwrap();
        assert_eq!(
            cleared_challenge_insecure.to_str().unwrap(),
            format!(
                "{TOTP_CHALLENGE_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/api/v1/auth; Max-Age=0"
            )
        );

        let device = TotpDevicePayload {
            user_id,
            device_epoch: 3,
            exp: now + TOTP_DEVICE_TTL_SECS,
        };
        let device_cookie = encode_device_cookie(&cipher, &device, false).unwrap();
        let device_str = device_cookie.to_str().unwrap();
        assert!(device_str.starts_with(&format!("{TOTP_DEVICE_COOKIE_NAME}=v1:")));
        assert!(device_str.contains("; HttpOnly; SameSite=Lax; Path=/api/v1/auth; Max-Age=2592000"));
        assert!(!device_str.contains("; Secure"));

        let device_cookie_secure = encode_device_cookie(&cipher, &device, true).unwrap();
        assert!(device_cookie_secure.to_str().unwrap().ends_with("; Secure"));

        let device_headers = cookie_header_from_set_cookie(&device_cookie);
        assert_eq!(
            decode_device_cookie(&cipher, &device_headers, now),
            Some(device.clone())
        );
        assert_eq!(
            decode_device_cookie(&cipher, &device_headers, device.exp),
            None
        );

        let mut bad_device_headers = HeaderMap::new();
        bad_device_headers.insert(
            header::COOKIE,
            HeaderValue::from_str(&format!("{TOTP_DEVICE_COOKIE_NAME}=not-a-valid-token")).unwrap(),
        );
        assert_eq!(
            decode_device_cookie(&cipher, &bad_device_headers, now),
            None
        );

        let cleared_device = clear_device_cookie(false).unwrap();
        assert_eq!(
            cleared_device.to_str().unwrap(),
            format!(
                "{TOTP_DEVICE_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/api/v1/auth; Max-Age=0"
            )
        );
        let cleared_device_secure = clear_device_cookie(true).unwrap();
        assert_eq!(
            cleared_device_secure.to_str().unwrap(),
            format!(
                "{TOTP_DEVICE_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/api/v1/auth; Max-Age=0; Secure"
            )
        );
    }
}
