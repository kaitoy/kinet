use axum::extract::FromRequestParts;
use axum::http::header;
use axum::http::request::Parts;
use uuid::Uuid;

use crate::auth::Role;
use crate::error::ApiError;
use crate::AppState;

/// Authenticated caller extracted from a verified RS256 Bearer token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthUser {
    pub user_id: Uuid,
    pub role: Role,
    /// The user's tenant, or the one a super admin has selected (`None` when there is none).
    pub tenant_id: Option<Uuid>,
    /// Impersonation through which a super admin acts as this user, if any.
    pub impersonation_event_id: Option<Uuid>,
    /// Token version claim (`tv`) checked against `users.token_version`.
    pub token_version: i64,
}

#[derive(Debug, sqlx::FromRow)]
struct LiveUserAuthRow {
    role: String,
    tenant_id: Option<Uuid>,
    is_active: bool,
    token_version: i64,
}

impl AuthUser {
    /// Verify an access token and check the caller's live database state.
    ///
    /// Rejects with `401 Unauthorized` if the user or their tenant is inactive, if the stored role
    /// or tenant no longer matches the token claims, if `users.token_version` has been incremented
    /// (password reset, deactivation, demotion, tenant disablement, or reuse detection), or if an
    /// impersonation carried by the token has ended or its impersonator is no longer an active
    /// super admin.
    pub(crate) async fn from_access_token(state: &AppState, token: &str) -> Result<Self, ApiError> {
        let user = state.jwt.verify_access_token(token)?;

        let row: Option<LiveUserAuthRow> = sqlx::query_as(
            "SELECT u.role,
                    u.tenant_id,
                    u.is_active AND COALESCE(t.is_active, TRUE) AS is_active,
                    u.token_version
             FROM users u
             LEFT JOIN tenants t ON t.id = u.tenant_id
             WHERE u.id = $1",
        )
        .bind(user.user_id)
        .fetch_optional(&state.pool)
        .await?;

        let Some(row) = row else {
            return Err(ApiError::Unauthorized);
        };
        if !row.is_active {
            return Err(ApiError::Unauthorized);
        }
        let live_role = Role::parse(&row.role).map_err(|_| ApiError::Unauthorized)?;
        if live_role != user.role {
            return Err(ApiError::Unauthorized);
        }
        if row.token_version != user.token_version {
            return Err(ApiError::Unauthorized);
        }
        if live_role != Role::SuperAdmin && row.tenant_id != user.tenant_id {
            return Err(ApiError::Unauthorized);
        }

        if let Some(event_id) = user.impersonation_event_id {
            let in_progress: bool = sqlx::query_scalar(
                "SELECT EXISTS (
                     SELECT 1
                     FROM impersonation_events e
                     JOIN users imp ON imp.id = e.impersonator_id
                     WHERE e.id = $1
                       AND e.target_user_id = $2
                       AND e.ended_at IS NULL
                       AND imp.is_active = TRUE
                       AND imp.role = 'super_admin'
                 )",
            )
            .bind(event_id)
            .bind(user.user_id)
            .fetch_one(&state.pool)
            .await?;
            if !in_progress {
                return Err(ApiError::Unauthorized);
            }
        }
        Ok(user)
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let raw_header = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|val| val.to_str().ok())
            .ok_or(ApiError::Unauthorized)?;

        let (scheme, token) = raw_header.split_once(' ').ok_or(ApiError::Unauthorized)?;
        if !scheme.eq_ignore_ascii_case("bearer") {
            return Err(ApiError::Unauthorized);
        }
        let token = token.trim();
        if token.is_empty() {
            return Err(ApiError::Unauthorized);
        }

        Self::from_access_token(state, token).await
    }
}

/// Caller scoped to exactly one tenant; every query on business data filters by `tenant_id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TenantUser {
    pub user_id: Uuid,
    pub role: Role,
    pub tenant_id: Uuid,
}

impl TenantUser {
    /// Extract a caller whose role satisfies `allows`.
    ///
    /// With `browsable`, a super admin who selected a tenant also passes. Set it only when the
    /// request changes nothing.
    async fn extract(
        parts: &mut Parts,
        state: &AppState,
        allows: fn(Role) -> bool,
        browsable: bool,
    ) -> Result<Self, ApiError> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        let browsing = browsable && user.role == Role::SuperAdmin;
        if !allows(user.role) && !browsing {
            return Err(ApiError::Forbidden);
        }
        Ok(Self {
            user_id: user.user_id,
            role: user.role,
            tenant_id: user.tenant_id.ok_or(ApiError::Forbidden)?,
        })
    }
}

/// Extractor enforcing the `admin` role (or read-only browsing by a super admin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdminUser(pub TenantUser);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let browsable = parts.method.is_safe();
        TenantUser::extract(parts, state, |role| role == Role::Admin, browsable)
            .await
            .map(Self)
    }
}

/// Extractor enforcing a workbench role, `operator` or `admin` (or read-only browsing by a
/// super admin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperatorUser(pub TenantUser);

impl FromRequestParts<AppState> for OperatorUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let browsable = parts.method.is_safe();
        TenantUser::extract(parts, state, |role| role.is_workbench_role(), browsable)
            .await
            .map(Self)
    }
}

/// Like [`OperatorUser`], for lookups that change nothing but use `POST`: a browsing super admin
/// passes whatever the method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperatorReader(pub TenantUser);

impl FromRequestParts<AppState> for OperatorReader {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        TenantUser::extract(parts, state, |role| role.is_workbench_role(), true)
            .await
            .map(Self)
    }
}

/// Extractor enforcing that the authenticated caller has the `requester` role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequesterUser(pub TenantUser);

impl FromRequestParts<AppState> for RequesterUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        TenantUser::extract(parts, state, |role| role == Role::Requester, false)
            .await
            .map(Self)
    }
}

/// Extractor enforcing the platform-level `super_admin` role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuperAdminUser(pub AuthUser);

impl FromRequestParts<AppState> for SuperAdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        if user.role != Role::SuperAdmin {
            return Err(ApiError::Forbidden);
        }
        Ok(Self(user))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use axum::routing::get;
    use axum::Router;
    use sqlx::postgres::PgPoolOptions;
    use tower::ServiceExt;

    use super::*;
    use crate::auth::jwt::JwtService;
    use crate::config::Config;

    fn test_state() -> AppState {
        let config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
        let pool = PgPoolOptions::new()
            .connect_lazy(&config.database_url)
            .expect("lazy pool");
        let jwt = Arc::new(
            JwtService::generate_ephemeral(config.jwt_issuer.clone(), config.jwt_access_ttl_secs)
                .unwrap(),
        );
        let upload_limiter = Arc::new(crate::attachments::UploadConcurrencyLimiter::from_config(
            &config,
        ));
        let password_limiter = Arc::new(crate::auth::password::PasswordHashLimiter::new(
            config.password_hash_max_concurrent,
            std::time::Duration::from_millis(config.password_hash_acquire_timeout_ms),
        ));
        let suggestions_rate_limiter =
            Arc::new(crate::tickets::suggestions::SuggestionsRateLimiter::new(
                config.suggestions_max_per_tenant_per_minute,
            ));
        AppState {
            pool,
            config: Arc::new(config),
            jwt,
            decision: None,
            suggestions_rate_limiter,
            storage: None,
            upload_limiter,
            password_limiter,
            avatar_uploads: Arc::new(crate::users::avatar::AvatarUploadLimiter::default()),
            cipher: Arc::new(crate::crypto::SecretCipher::for_test_ephemeral()),
            email_sender: Arc::new(crate::notifications::smtp::LettreEmailSender),
            captcha_verifier: Arc::new(
                crate::captcha::verify::ReqwestCaptchaVerifier::new()
                    .expect("test captcha verifier"),
            ),
        }
    }

    #[tokio::test]
    async fn extractors_reject_missing_or_malformed_authorization_headers() {
        async fn req_only(RequesterUser(u): RequesterUser) -> String {
            u.user_id.to_string()
        }

        let state = test_state();
        let app = Router::new()
            .route("/req", get(req_only))
            .with_state(state.clone());

        let uid = Uuid::now_v7();
        let req_tok = state
            .jwt
            .issue_access_token(uid, Role::Requester, uid)
            .unwrap();

        // Missing or malformed Authorization header -> 401 before touching the database.
        for header_val in [
            None,
            Some(format!("Basic {req_tok}")),
            Some("Bearer ".into()),
            Some("Bearer not-a-jwt".into()),
        ] {
            let mut builder = Request::builder().uri("/req");
            if let Some(val) = header_val {
                builder = builder.header(header::AUTHORIZATION, val);
            }
            let resp = app
                .clone()
                .oneshot(builder.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        }
    }
}
