use anyhow::{anyhow, Context};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::Utc;
use jsonwebtoken::{
    decode, decode_header, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation,
};
use rand::rngs::OsRng;
use rsa::pkcs1::{DecodeRsaPrivateKey, DecodeRsaPublicKey};
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, LineEnding};
use rsa::traits::PublicKeyParts;
use rsa::{RsaPrivateKey, RsaPublicKey};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::auth::{AuthUser, Role};
use crate::error::ApiError;

pub const KINET_API_AUDIENCE: &str = "kinet-api";
pub const KINET_POWERSYNC_AUDIENCE: &str = "kinet-powersync";
pub const MAX_ACCESS_TTL_SECS: u64 = 900;
/// Audience of single-attachment download tokens; never accepted as an access token.
const KINET_DOWNLOAD_AUDIENCE: &str = "kinet-attachment-download";
/// Audience of single-file upload tokens; never accepted as an access token.
const KINET_UPLOAD_AUDIENCE: &str = "kinet-attachment-upload";
/// Time within which an upload with an upload token must start; it may take longer to finish.
pub(crate) const UPLOAD_TOKEN_TTL_SECS: u64 = 600;
/// Lifetime of a download token: long enough to start the browser download, nothing more.
const DOWNLOAD_TOKEN_TTL_SECS: u64 = 60;

/// JWT claims embedded in RS256 access tokens issued by kinet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessTokenClaims {
    pub sub: String,
    pub iss: String,
    pub aud: Vec<String>,
    pub kinet_role: String,
    /// Tenant UUID every business record access is scoped to; absent for a super admin who
    /// has not selected one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinet_tenant: Option<String>,
    /// Impersonation the token was issued for; it stops working when that impersonation ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinet_impersonation: Option<String>,
    /// Per-user token version; incremented on session revocation so older access tokens fail
    /// live verification immediately.
    #[serde(default)]
    pub tv: i64,
    pub iat: u64,
    pub exp: u64,
    pub jti: String,
}

impl AccessTokenClaims {
    /// The caller these verified claims name.
    fn into_user(self) -> Result<AuthUser, ApiError> {
        let user_id = Uuid::parse_str(&self.sub).map_err(|_| ApiError::Unauthorized)?;
        let role = Role::parse(&self.kinet_role).map_err(|_| ApiError::Unauthorized)?;

        // Tokens issued before multi-tenancy carry no tenant; a 401 makes the client refresh.
        let tenant_id = self
            .kinet_tenant
            .map(|raw| Uuid::parse_str(&raw).map_err(|_| ApiError::Unauthorized))
            .transpose()?;
        if tenant_id.is_none() && role != Role::SuperAdmin {
            return Err(ApiError::Unauthorized);
        }
        let impersonation_event_id = self
            .kinet_impersonation
            .map(|raw| Uuid::parse_str(&raw).map_err(|_| ApiError::Unauthorized))
            .transpose()?;

        Ok(AuthUser {
            user_id,
            role,
            tenant_id,
            impersonation_event_id,
            token_version: self.tv,
        })
    }
}

/// JWT claims of a short-lived token that authorizes downloading one attachment via a plain URL.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct DownloadTokenClaims {
    /// Attachment UUID the token is bound to.
    sub: String,
    iss: String,
    aud: String,
    iat: u64,
    exp: u64,
}

/// JWT claims of a short-lived token that authorizes one attachment upload via a plain URL.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct UploadTokenClaims {
    /// Upload session UUID the token is bound to.
    upload_id: Uuid,
    /// The uploader. `jti` is the request ID the upload carries in the audit log.
    #[serde(flatten)]
    user: AccessTokenClaims,
}

#[derive(Clone)]
struct VerificationKey {
    kid: String,
    n_b64: String,
    e_b64: String,
    decoding_key: DecodingKey,
}

impl VerificationKey {
    fn from_public_key(public_key: &RsaPublicKey, kid: String) -> Result<Self, anyhow::Error> {
        let n_b64 = URL_SAFE_NO_PAD.encode(public_key.n().to_bytes_be());
        let e_b64 = URL_SAFE_NO_PAD.encode(public_key.e().to_bytes_be());
        let decoding_key = DecodingKey::from_rsa_components(&n_b64, &e_b64)
            .context("failed to build RSA decoding key from JWK components")?;
        Ok(Self {
            kid,
            n_b64,
            e_b64,
            decoding_key,
        })
    }

    fn to_jwk_value(&self) -> Value {
        json!({
            "kty": "RSA",
            "use": "sig",
            "alg": "RS256",
            "kid": self.kid,
            "n": self.n_b64,
            "e": self.e_b64,
        })
    }
}

/// RS256 JWT issuer, verifier, and RFC 7517 JWKS provider.
pub struct JwtService {
    issuer: String,
    access_ttl_secs: u64,
    encoding_key: EncodingKey,
    primary: VerificationKey,
    secondary: Option<VerificationKey>,
}

impl JwtService {
    /// Construct a `JwtService` from an RSA private key PEM and optional secondary public key PEM for rotation.
    pub fn from_pem(
        private_pem: &str,
        kid: &str,
        issuer: String,
        access_ttl_secs: u64,
        secondary_public_pem: Option<&str>,
    ) -> Result<Self, anyhow::Error> {
        let kid = kid.trim();
        if kid.is_empty() {
            anyhow::bail!("JWT key id (kid) must not be empty");
        }
        let issuer = issuer.trim().to_string();
        if issuer.is_empty() {
            anyhow::bail!("JWT issuer must not be empty");
        }
        if access_ttl_secs == 0 || access_ttl_secs > MAX_ACCESS_TTL_SECS {
            anyhow::bail!("JWT access TTL must be between 1 and {MAX_ACCESS_TTL_SECS} seconds");
        }

        let private_key = parse_rsa_private_pem(private_pem)?;
        if private_key.size() * 8 < 2048 {
            anyhow::bail!("RSA private key must be at least 2048 bits");
        }

        let pkcs8_pem = private_key
            .to_pkcs8_pem(LineEnding::LF)
            .context("failed to encode RSA private key as PKCS#8 PEM")?;
        let encoding_key = EncodingKey::from_rsa_pem(pkcs8_pem.as_bytes())
            .context("failed to initialize RS256 encoding key")?;

        let primary_pub = RsaPublicKey::from(&private_key);
        let primary = VerificationKey::from_public_key(&primary_pub, kid.to_string())?;

        let secondary = match secondary_public_pem {
            Some(pem) if !pem.trim().is_empty() => {
                let sec_pub = parse_rsa_public_pem(pem)?;
                let sec_kid = compute_jwk_kid(&sec_pub);
                let sec_key = VerificationKey::from_public_key(&sec_pub, sec_kid)?;
                if sec_key.n_b64 == primary.n_b64 && sec_key.e_b64 == primary.e_b64 {
                    None
                } else {
                    Some(sec_key)
                }
            }
            _ => None,
        };

        Ok(Self {
            issuer,
            access_ttl_secs,
            encoding_key,
            primary,
            secondary,
        })
    }

    /// Generate an ephemeral 2048-bit RS256 keypair for tests and local development.
    pub fn generate_ephemeral(issuer: String, access_ttl_secs: u64) -> Result<Self, anyhow::Error> {
        let private_key = RsaPrivateKey::new(&mut OsRng, 2048)
            .context("failed to generate ephemeral 2048-bit RSA keypair")?;
        let public_key = RsaPublicKey::from(&private_key);
        let kid = compute_jwk_kid(&public_key);
        let pem = private_key
            .to_pkcs8_pem(LineEnding::LF)
            .context("failed to encode ephemeral RSA private key")?;
        Self::from_pem(&pem, &kid, issuer, access_ttl_secs, None)
    }

    /// Compute a deterministic RFC 7638 JWK thumbprint `kid` for a private key PEM.
    pub fn kid_for_private_pem(private_pem: &str) -> Result<String, anyhow::Error> {
        let private_key = parse_rsa_private_pem(private_pem)?;
        let public_key = RsaPublicKey::from(&private_key);
        Ok(compute_jwk_kid(&public_key))
    }

    /// Verify that a configured public key PEM matches the active signing keypair.
    pub fn validate_public_pem_matches(&self, public_pem: &str) -> Result<(), anyhow::Error> {
        let public_key = parse_rsa_public_pem(public_pem)?;
        let n_b64 = URL_SAFE_NO_PAD.encode(public_key.n().to_bytes_be());
        let e_b64 = URL_SAFE_NO_PAD.encode(public_key.e().to_bytes_be());
        if n_b64 != self.primary.n_b64 || e_b64 != self.primary.e_b64 {
            anyhow::bail!("JWT_PUBLIC_KEY_PEM does not match JWT_PRIVATE_KEY_PEM");
        }
        Ok(())
    }

    /// Sign a short-lived RS256 access token carrying the `kinet-api` audience, plus
    /// `kinet-powersync` for workbench-capable roles (`operator`, `admin`, and `super_admin`).
    ///
    /// Requester tokens omit `kinet-powersync` because the requester portal is strictly REST-only.
    /// `tenant_id` scopes both the REST API and the PowerSync buckets. Uses token version `0`.
    pub fn issue_access_token(
        &self,
        user_id: Uuid,
        role: Role,
        tenant_id: impl Into<Option<Uuid>>,
    ) -> Result<String, ApiError> {
        self.issue_session_token(user_id, role, tenant_id.into(), None, 0)
    }

    /// Like [`Self::issue_access_token`], tying the token to an impersonation (if any) and the
    /// user's current `token_version`.
    pub fn issue_session_token(
        &self,
        user_id: Uuid,
        role: Role,
        tenant_id: Option<Uuid>,
        impersonation_event_id: Option<Uuid>,
        token_version: i64,
    ) -> Result<String, ApiError> {
        let mut aud = vec![KINET_API_AUDIENCE.to_string()];
        if matches!(role, Role::Operator | Role::Admin | Role::SuperAdmin) {
            aud.push(KINET_POWERSYNC_AUDIENCE.to_string());
        }
        let user = AuthUser {
            user_id,
            role,
            tenant_id,
            impersonation_event_id,
            token_version,
        };
        let jti = Uuid::now_v7().to_string();
        self.sign(&self.user_claims(&user, aud, self.access_ttl_secs, jti)?)
    }

    /// Claims that name `user`; [`AccessTokenClaims::into_user`] reads them back.
    fn user_claims(
        &self,
        user: &AuthUser,
        aud: Vec<String>,
        ttl_secs: u64,
        jti: String,
    ) -> Result<AccessTokenClaims, ApiError> {
        let iat = now_secs()?;
        Ok(AccessTokenClaims {
            sub: user.user_id.to_string(),
            iss: self.issuer.clone(),
            aud,
            kinet_role: user.role.as_str().to_string(),
            kinet_tenant: user.tenant_id.map(|id| id.to_string()),
            kinet_impersonation: user.impersonation_event_id.map(|id| id.to_string()),
            tv: user.token_version,
            iat,
            exp: iat + ttl_secs,
            jti,
        })
    }

    /// Sign a [`DOWNLOAD_TOKEN_TTL_SECS`] token that authorizes downloading `attachment_id` only.
    pub fn issue_download_token(&self, attachment_id: Uuid) -> Result<String, ApiError> {
        let iat = now_secs()?;
        let claims = DownloadTokenClaims {
            sub: attachment_id.to_string(),
            iss: self.issuer.clone(),
            aud: KINET_DOWNLOAD_AUDIENCE.to_string(),
            iat,
            exp: iat + DOWNLOAD_TOKEN_TTL_SECS,
        };
        self.sign(&claims)
    }

    /// Sign claims as an RS256 JWT with the primary key's `kid`.
    fn sign<T: Serialize>(&self, claims: &T) -> Result<String, ApiError> {
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(self.primary.kid.clone());
        encode(&header, claims, &self.encoding_key)
            .map_err(|err| ApiError::Internal(anyhow!("failed to sign token: {err}")))
    }

    /// Verify a download token and return the attachment UUID it is bound to.
    pub fn verify_download_token(&self, token: &str) -> Result<Uuid, ApiError> {
        let claims: DownloadTokenClaims = self.verify(token, KINET_DOWNLOAD_AUDIENCE)?;
        Uuid::parse_str(&claims.sub).map_err(|_| ApiError::Unauthorized)
    }

    /// Verify an RS256 token's signature, expiry, issuer, and the given audience.
    fn verify<T: serde::de::DeserializeOwned>(
        &self,
        token: &str,
        audience: &str,
    ) -> Result<T, ApiError> {
        let header = decode_header(token).map_err(|_| ApiError::Unauthorized)?;
        if header.alg != Algorithm::RS256 {
            return Err(ApiError::Unauthorized);
        }
        let kid = header.kid.as_deref().ok_or(ApiError::Unauthorized)?;

        let decoding_key = if kid == self.primary.kid {
            &self.primary.decoding_key
        } else if let Some(sec) = &self.secondary {
            // Secondary key fallback allows zero-downtime rotation even when explicit custom `kid` values are supplied.
            &sec.decoding_key
        } else {
            return Err(ApiError::Unauthorized);
        };

        let mut validation = Validation::new(Algorithm::RS256);
        validation.leeway = 0;
        validation.validate_exp = true;
        validation.set_issuer(&[&self.issuer]);
        validation.set_audience(&[audience]);

        decode::<T>(token, decoding_key, &validation)
            .map(|data| data.claims)
            .map_err(|_| ApiError::Unauthorized)
    }

    /// Verify an RS256 access token's signature, expiry, issuer, and `kinet-api` audience.
    ///
    /// To authenticate a request use [`AuthUser::from_access_token`], which also checks the
    /// caller's live database state (`is_active`, role, tenant, `token_version`, and impersonation).
    pub fn verify_access_token(&self, token: &str) -> Result<AuthUser, ApiError> {
        let claims: AccessTokenClaims = self.verify(token, KINET_API_AUDIENCE)?;
        claims.into_user()
    }

    /// Sign a token that lets `user` send the bytes of the upload session `upload_id` and nothing
    /// else. `request_id` identifies the upload in the audit log.
    pub(crate) fn issue_upload_token(
        &self,
        user: &AuthUser,
        upload_id: Uuid,
        request_id: &str,
    ) -> Result<String, ApiError> {
        let aud = vec![KINET_UPLOAD_AUDIENCE.to_string()];
        let jti = request_id.to_string();
        self.sign(&UploadTokenClaims {
            upload_id,
            user: self.user_claims(user, aud, UPLOAD_TOKEN_TTL_SECS, jti)?,
        })
    }

    /// Verify an upload token and return its user, upload session UUID and request ID.
    ///
    /// Signature and claims only: request handlers use [`AuthUser::from_upload_token`].
    pub(crate) fn verify_upload_token(
        &self,
        token: &str,
    ) -> Result<(AuthUser, Uuid, String), ApiError> {
        let claims: UploadTokenClaims = self.verify(token, KINET_UPLOAD_AUDIENCE)?;
        let request_id = claims.user.jti.clone();
        Ok((claims.user.into_user()?, claims.upload_id, request_id))
    }

    /// Build the RFC 7517 JSON Web Key Set containing active and optional secondary verification keys.
    pub fn jwks_json(&self) -> Value {
        let mut keys = vec![self.primary.to_jwk_value()];
        if let Some(sec) = &self.secondary {
            keys.push(sec.to_jwk_value());
        }
        json!({ "keys": keys })
    }
}

fn now_secs() -> Result<u64, ApiError> {
    u64::try_from(Utc::now().timestamp())
        .map_err(|_| ApiError::Internal(anyhow!("system clock before unix epoch")))
}

fn normalize_pem(pem: &str) -> String {
    pem.trim().replace("\\n", "\n")
}

fn parse_rsa_private_pem(pem: &str) -> Result<RsaPrivateKey, anyhow::Error> {
    let normalized = normalize_pem(pem);
    RsaPrivateKey::from_pkcs8_pem(&normalized)
        .or_else(|_| RsaPrivateKey::from_pkcs1_pem(&normalized))
        .context("failed to parse RSA private key PEM (expected PKCS#8 or PKCS#1)")
}

fn parse_rsa_public_pem(pem: &str) -> Result<RsaPublicKey, anyhow::Error> {
    let normalized = normalize_pem(pem);
    RsaPublicKey::from_public_key_pem(&normalized)
        .or_else(|_| RsaPublicKey::from_pkcs1_pem(&normalized))
        .context("failed to parse RSA public key PEM (expected SPKI or PKCS#1)")
}

fn compute_jwk_kid(public_key: &RsaPublicKey) -> String {
    let n = URL_SAFE_NO_PAD.encode(public_key.n().to_bytes_be());
    let e = URL_SAFE_NO_PAD.encode(public_key.e().to_bytes_be());
    let canonical = format!(r#"{{"e":"{e}","kty":"RSA","n":"{n}"}}"#);
    let digest = Sha256::digest(canonical.as_bytes());
    URL_SAFE_NO_PAD.encode(&digest[..16])
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::pkcs1::EncodeRsaPrivateKey;
    use rsa::pkcs8::EncodePublicKey;

    #[test]
    fn parses_both_pkcs1_and_pkcs8_pems_and_rejects_expired_or_wrong_audience_tokens() {
        let key = RsaPrivateKey::new(&mut OsRng, 2048).unwrap();
        let pkcs1_pem = key.to_pkcs1_pem(LineEnding::LF).unwrap().to_string();
        let pub_pem = key
            .to_public_key()
            .to_public_key_pem(LineEnding::LF)
            .unwrap();

        let kid = JwtService::kid_for_private_pem(&pkcs1_pem).unwrap();
        let svc = JwtService::from_pem(&pkcs1_pem, &kid, "kinet-api".into(), 900, None).unwrap();
        svc.validate_public_pem_matches(&pub_pem).unwrap();

        // Expired token rejected
        let past = u64::try_from(Utc::now().timestamp() - 60).unwrap();
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(kid.clone());
        let expired_claims = AccessTokenClaims {
            sub: Uuid::now_v7().to_string(),
            iss: "kinet-api".to_string(),
            aud: vec![KINET_API_AUDIENCE.to_string()],
            kinet_role: "operator".to_string(),
            kinet_tenant: Some(Uuid::now_v7().to_string()),
            kinet_impersonation: None,
            tv: 0,
            iat: past - 60,
            exp: past,
            jti: Uuid::now_v7().to_string(),
        };
        let expired_tok = encode(&header, &expired_claims, &svc.encoding_key).unwrap();
        assert!(matches!(
            svc.verify_access_token(&expired_tok),
            Err(ApiError::Unauthorized)
        ));

        // Token missing kinet-api audience rejected even with valid signature
        let future = u64::try_from(Utc::now().timestamp() + 300).unwrap();
        let wrong_aud_claims = AccessTokenClaims {
            sub: Uuid::now_v7().to_string(),
            iss: "kinet-api".to_string(),
            aud: vec![KINET_POWERSYNC_AUDIENCE.to_string()],
            kinet_role: "operator".to_string(),
            kinet_tenant: Some(Uuid::now_v7().to_string()),
            kinet_impersonation: None,
            tv: 0,
            iat: future - 300,
            exp: future,
            jti: Uuid::now_v7().to_string(),
        };
        let wrong_aud_tok = encode(&header, &wrong_aud_claims, &svc.encoding_key).unwrap();
        assert!(matches!(
            svc.verify_access_token(&wrong_aud_tok),
            Err(ApiError::Unauthorized)
        ));
    }

    #[test]
    fn powersync_audience_is_omitted_for_requester_tokens() {
        let svc = JwtService::generate_ephemeral("kinet-api".into(), 900).unwrap();
        let tenant_id = Uuid::now_v7();

        let requester_tok = svc
            .issue_access_token(Uuid::now_v7(), Role::Requester, tenant_id)
            .unwrap();
        let req_claims: AccessTokenClaims = svc.verify(&requester_tok, KINET_API_AUDIENCE).unwrap();
        assert_eq!(req_claims.aud, vec![KINET_API_AUDIENCE.to_string()]);
        assert!(matches!(
            svc.verify::<AccessTokenClaims>(&requester_tok, KINET_POWERSYNC_AUDIENCE),
            Err(ApiError::Unauthorized)
        ));

        for (role, tenant) in [
            (Role::Operator, Some(tenant_id)),
            (Role::Admin, Some(tenant_id)),
            (Role::SuperAdmin, None),
        ] {
            let tok = svc
                .issue_access_token(Uuid::now_v7(), role, tenant)
                .unwrap();
            let claims: AccessTokenClaims = svc.verify(&tok, KINET_API_AUDIENCE).unwrap();
            assert_eq!(
                claims.aud,
                vec![
                    KINET_API_AUDIENCE.to_string(),
                    KINET_POWERSYNC_AUDIENCE.to_string(),
                ],
                "role {role:?} should receive both audiences"
            );
            svc.verify::<AccessTokenClaims>(&tok, KINET_POWERSYNC_AUDIENCE)
                .expect("workbench/super_admin token must verify for kinet-powersync");
        }
    }

    #[test]
    fn download_and_access_tokens_are_not_interchangeable() {
        let svc = JwtService::generate_ephemeral("kinet-api".into(), 900).unwrap();
        let attachment_id = Uuid::now_v7();
        let download = svc.issue_download_token(attachment_id).unwrap();
        assert_eq!(svc.verify_download_token(&download).unwrap(), attachment_id);
        assert!(matches!(
            svc.verify_access_token(&download),
            Err(ApiError::Unauthorized)
        ));
        let access = svc
            .issue_access_token(attachment_id, Role::Admin, Uuid::now_v7())
            .unwrap();
        assert!(matches!(
            svc.verify_download_token(&access),
            Err(ApiError::Unauthorized)
        ));

        let versioned = svc
            .issue_session_token(attachment_id, Role::Admin, Some(Uuid::now_v7()), None, 42)
            .unwrap();
        assert_eq!(
            svc.verify_access_token(&versioned).unwrap().token_version,
            42
        );
    }
}
