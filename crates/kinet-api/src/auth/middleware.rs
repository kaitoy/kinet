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
}

impl AuthUser {
    /// Verify an access token, rejecting one whose impersonation has ended.
    ///
    /// Without the check, another tab could keep saving changes under the user's name after
    /// the history says that the impersonation is over.
    pub(crate) async fn from_access_token(state: &AppState, token: &str) -> Result<Self, ApiError> {
        let user = state.jwt.verify_access_token(token)?;
        if let Some(event_id) = user.impersonation_event_id {
            let in_progress: bool = sqlx::query_scalar(
                "SELECT EXISTS (
                     SELECT 1 FROM impersonation_events WHERE id = $1 AND ended_at IS NULL
                 )",
            )
            .bind(event_id)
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
        let upload_semaphore = Arc::new(tokio::sync::Semaphore::new(
            config.attachment_upload_concurrency,
        ));
        let password_limiter = Arc::new(crate::auth::password::PasswordHashLimiter::new(
            config.password_hash_max_concurrent,
            std::time::Duration::from_millis(config.password_hash_acquire_timeout_ms),
        ));
        AppState {
            pool,
            config: Arc::new(config),
            jwt,
            decision: None,
            storage: None,
            upload_semaphore,
            password_limiter,
            cipher: Arc::new(crate::crypto::SecretCipher::for_test_ephemeral()),
            email_sender: Arc::new(crate::notifications::smtp::LettreEmailSender),
        }
    }

    #[tokio::test]
    async fn extractors_enforce_authentication_and_roles() {
        async fn admin_only(AdminUser(u): AdminUser) -> String {
            u.user_id.to_string()
        }
        async fn ops_only(OperatorUser(u): OperatorUser) -> String {
            u.user_id.to_string()
        }
        async fn req_only(RequesterUser(u): RequesterUser) -> String {
            u.user_id.to_string()
        }

        let state = test_state();
        let app = Router::new()
            .route("/admin", get(admin_only))
            .route("/ops", get(ops_only))
            .route("/req", get(req_only))
            .with_state(state.clone());

        let uid = Uuid::now_v7();
        let admin_tok = state.jwt.issue_access_token(uid, Role::Admin, uid).unwrap();
        let ops_tok = state
            .jwt
            .issue_access_token(uid, Role::Operator, uid)
            .unwrap();
        let req_tok = state
            .jwt
            .issue_access_token(uid, Role::Requester, uid)
            .unwrap();

        // Missing or malformed Authorization header -> 401
        let missing = app
            .clone()
            .oneshot(Request::builder().uri("/req").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);

        let bad_scheme = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/req")
                    .header(header::AUTHORIZATION, format!("Basic {req_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_scheme.status(), StatusCode::UNAUTHORIZED);

        // /admin (AdminUser): Admin -> 200, Operator -> 403, Requester -> 403
        let admin_on_admin = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/admin")
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(admin_on_admin.status(), StatusCode::OK);

        let ops_on_admin = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/admin")
                    .header(header::AUTHORIZATION, format!("Bearer {ops_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ops_on_admin.status(), StatusCode::FORBIDDEN);

        let req_on_admin = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/admin")
                    .header(header::AUTHORIZATION, format!("Bearer {req_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(req_on_admin.status(), StatusCode::FORBIDDEN);

        // /ops (OperatorUser): Admin -> 200, Operator -> 200, Requester -> 403
        let admin_on_ops = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/ops")
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(admin_on_ops.status(), StatusCode::OK);

        let ops_on_ops = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/ops")
                    .header(header::AUTHORIZATION, format!("Bearer {ops_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ops_on_ops.status(), StatusCode::OK);

        let req_on_ops = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/ops")
                    .header(header::AUTHORIZATION, format!("Bearer {req_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(req_on_ops.status(), StatusCode::FORBIDDEN);

        // /req (RequesterUser): Admin -> 403, Operator -> 403, Requester -> 200 (and case-insensitive bearer scheme)
        let admin_on_req = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/req")
                    .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(admin_on_req.status(), StatusCode::FORBIDDEN);

        let ops_on_req = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/req")
                    .header(header::AUTHORIZATION, format!("Bearer {ops_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ops_on_req.status(), StatusCode::FORBIDDEN);

        let req_ok = app
            .oneshot(
                Request::builder()
                    .uri("/req")
                    .header(header::AUTHORIZATION, format!("bearer {req_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(req_ok.status(), StatusCode::OK);
    }
}
