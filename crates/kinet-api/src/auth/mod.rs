/// Email verification token issuance, confirmation, and resend endpoints.
pub mod email_verification;
pub mod jwt;
pub mod middleware;
pub mod password;
/// PostgreSQL-backed failed login attempt tracking and lockout enforcement.
pub mod rate_limit;
pub mod routes;
/// Refresh-token rotation, tenant selection, and impersonation of the current session.
pub mod session;
/// RFC 6238 TOTP cryptography, encrypted MFA cookies, and secret key rotation.
pub mod totp;

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;

/// Tenant that owns all data created before multi-tenancy and the CLI-seeded accounts.
pub const DEFAULT_TENANT_ID: Uuid = Uuid::from_u128(0x01950000_0000_7000_8000_000000000001);

pub use jwt::JwtService;
pub use middleware::{
    AdminUser, AuthUser, OperatorReader, OperatorUser, RequesterUser, SuperAdminUser, TenantUser,
};

/// Names of the roles a user of a tenant can have.
pub(crate) const TENANT_ROLES: &[&str] = &["admin", "operator", "requester"];

/// Authorization role assigned to kinet users and embedded in JWT claims.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Platform administrator without a tenant: manages tenants, browses them, and impersonates.
    SuperAdmin,
    /// Full administrative privileges including user management and all workbench operations.
    Admin,
    /// Workbench operator handling tickets and internal comments.
    Operator,
    /// Self-service requester accessing the portal for their own tickets.
    Requester,
}

impl Role {
    /// Return the wire/database string representation of this role.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::SuperAdmin => "super_admin",
            Self::Admin => "admin",
            Self::Operator => "operator",
            Self::Requester => "requester",
        }
    }

    /// Return whether this role has access to the operator workbench (`/ops/*`).
    pub const fn is_workbench_role(&self) -> bool {
        matches!(self, Self::Admin | Self::Operator)
    }

    /// Return the numeric privilege rank for role comparisons (`requester=0`, `operator=1`, `admin=2`, `super_admin=3`).
    pub const fn privilege_rank(&self) -> u8 {
        match self {
            Self::Requester => 0,
            Self::Operator => 1,
            Self::Admin => 2,
            Self::SuperAdmin => 3,
        }
    }

    /// Parse a role a tenant's own user can hold, rejecting `"super_admin"`.
    pub fn parse_tenant_role(s: &str) -> Result<Self, ApiError> {
        match Self::parse(s)? {
            Self::SuperAdmin => Err(ApiError::Validation(format!("invalid role: {s}"))),
            role => Ok(role),
        }
    }

    /// Parse a role identifier (`"super_admin"`, `"admin"`, `"operator"`, or `"requester"`).
    pub fn parse(s: &str) -> Result<Self, ApiError> {
        match s {
            "super_admin" => Ok(Self::SuperAdmin),
            "admin" => Ok(Self::Admin),
            "operator" => Ok(Self::Operator),
            "requester" => Ok(Self::Requester),
            _ => Err(ApiError::Validation(format!("invalid role: {s}"))),
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Role {
    type Err = ApiError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Visual seed-avatar variant persisted per user account (`"emblem"` default or `"critter"`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AvatarStyle {
    /// Symmetric geometric chevron-and-node crest inspired by the Kinetic K emblem.
    #[default]
    Emblem,
    /// Bilateral-symmetric 9x9 coarse-grid geometric creature.
    Critter,
}

impl AvatarStyle {
    /// Return the wire and database string representation of this avatar style.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Emblem => "emblem",
            Self::Critter => "critter",
        }
    }

    /// Parse a case-insensitive avatar style identifier (`"emblem"` or `"critter"`).
    pub fn parse(s: &str) -> Result<Self, ApiError> {
        let normalized = s.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "emblem" => Ok(Self::Emblem),
            "critter" => Ok(Self::Critter),
            _ => Err(ApiError::Validation(format!(
                "invalid avatar_style '{s}'; expected 'emblem' or 'critter'"
            ))),
        }
    }
}

impl fmt::Display for AvatarStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AvatarStyle {
    type Err = ApiError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Normalize an email address for case-insensitive matching and storage.
pub fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// Longest address allowed by RFC 5321.
const MAX_EMAIL_CHARS: usize = 254;

/// End of the addresses of service accounts, which can never receive mail.
const SERVICE_EMAIL_SUFFIX: &str = "@service.invalid";

/// Normalize an email address with [`normalize_email`], rejecting one that mail cannot be sent to.
///
/// Strict, because `a<victim@example.com>` would pass a looser check and reach the victim. Addresses
/// of service accounts are rejected too, so that nobody can take one before its account exists.
pub(crate) fn validate_and_normalize_email(raw: &str) -> Result<String, ApiError> {
    let email = normalize_email(raw);
    if email.len() > MAX_EMAIL_CHARS
        || email.ends_with(SERVICE_EMAIL_SUFFIX)
        || email.parse::<lettre::Address>().is_err()
    {
        return Err(ApiError::Validation(
            "a valid email address is required".to_string(),
        ));
    }
    Ok(email)
}

/// Atomically link any shadow-requester tickets of the user's tenant whose normalized email matches the user.
pub async fn link_shadow_tickets_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    email: &str,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE tickets
         SET requester_id = $1, updated_at = NOW()
         WHERE requester_id IS NULL
           AND tenant_id = (SELECT tenant_id FROM users WHERE id = $1)
           AND lower(trim(requester_email)) = lower(trim($2))",
    )
    .bind(user_id)
    .bind(email)
    .execute(&mut **tx)
    .await?;
    Ok(result.rows_affected())
}

/// Create or update an active admin account of the default tenant and link any matching shadow tickets.
pub async fn seed_admin(
    pool: &PgPool,
    email: &str,
    display_name: &str,
    password_plain: &str,
) -> anyhow::Result<Uuid> {
    seed_user_with_role(pool, email, display_name, password_plain, Role::Admin).await
}

/// Create or update an active operator account of the default tenant and link any matching shadow tickets.
pub async fn seed_operator(
    pool: &PgPool,
    email: &str,
    display_name: &str,
    password_plain: &str,
) -> anyhow::Result<Uuid> {
    seed_user_with_role(pool, email, display_name, password_plain, Role::Operator).await
}

/// Create or update an active account with `role`, in the default tenant unless it is a super
/// admin, who belongs to no tenant. Updating an account signs it out everywhere, clears any stored
/// TOTP secret (while preserving `totp_enabled` so the user must re-enroll), and bumps
/// `totp_device_epoch` to invalidate remembered-device cookies, because this is the only way to
/// recover a super admin's password or lost authenticator.
pub async fn seed_user_with_role(
    pool: &PgPool,
    email: &str,
    display_name: &str,
    password_plain: &str,
    role: Role,
) -> anyhow::Result<Uuid> {
    let tenant_id = (role != Role::SuperAdmin).then_some(DEFAULT_TENANT_ID);
    let normalized_email = validate_and_normalize_email(email)?;
    let trimmed_name = display_name.trim();
    if trimmed_name.is_empty() {
        anyhow::bail!("display name must not be empty");
    }
    password::validate_password_input(password_plain)?;

    let password_hash = password::hash_password_async(password_plain.to_string()).await?;
    let mut tx = pool.begin().await?;

    let existing_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM users WHERE tenant_id IS NOT DISTINCT FROM $2 AND lower(trim(email)) = $1
             FOR UPDATE",
    )
    .bind(&normalized_email)
    .bind(tenant_id)
    .fetch_optional(&mut *tx)
    .await?;

    let user_id = if let Some(id) = existing_id {
        sqlx::query(&format!(
            "UPDATE users
             SET display_name = $2,
                 email = $3,
                 role = $4,
                 is_active = TRUE,
                 email_verified_at = COALESCE(email_verified_at, NOW()),
                 {},
                 updated_at = NOW()
             WHERE id = $1",
            totp::CLEAR_AUTHENTICATOR_SQL
        ))
        .bind(id)
        .bind(trimmed_name)
        .bind(&normalized_email)
        .bind(role.as_str())
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO user_credentials (user_id, password_hash)
             VALUES ($1, $2)
             ON CONFLICT (user_id) DO UPDATE
             SET password_hash = EXCLUDED.password_hash,
                 updated_at = NOW()",
        )
        .bind(id)
        .bind(&password_hash)
        .execute(&mut *tx)
        .await?;

        routes::revoke_all_active_tokens(&mut tx, &[id]).await?;

        id
    } else {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO users (id, display_name, email, role, is_active, tenant_id, email_verified_at)
             VALUES ($1, $2, $3, $4, TRUE, $5, NOW())",
        )
        .bind(id)
        .bind(trimmed_name)
        .bind(&normalized_email)
        .bind(role.as_str())
        .bind(tenant_id)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO user_credentials (user_id, password_hash)
             VALUES ($1, $2)",
        )
        .bind(id)
        .bind(&password_hash)
        .execute(&mut *tx)
        .await?;

        id
    };

    link_shadow_tickets_tx(&mut tx, user_id, &normalized_email).await?;
    tx.commit().await?;

    Ok(user_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_style_parses_and_defaults_to_emblem() {
        assert_eq!(AvatarStyle::default(), AvatarStyle::Emblem);
        assert_eq!(AvatarStyle::parse("emblem").unwrap(), AvatarStyle::Emblem);
        assert_eq!(
            AvatarStyle::parse("  CRITTER ").unwrap(),
            AvatarStyle::Critter
        );
        assert_eq!(AvatarStyle::Emblem.as_str(), "emblem");
        assert_eq!(AvatarStyle::Critter.as_str(), "critter");
        assert!(matches!(
            AvatarStyle::parse("bauhaus"),
            Err(ApiError::Validation(_))
        ));
    }
}
