use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{header, HeaderMap};
use uuid::Uuid;

use crate::api_keys;
use crate::auth::Role;
use crate::error::ApiError;
use crate::AppState;

/// Authenticated caller extracted from a verified RS256 Bearer token, or from an API key on the
/// endpoints its scopes allow (see [`crate::api_keys`]).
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
        user.ensure_live(state).await?;
        Ok(user)
    }

    /// Like [`Self::from_access_token`] for an upload token; also returns the upload session UUID
    /// and the request ID it carries.
    pub(crate) async fn from_upload_token(
        state: &AppState,
        token: &str,
    ) -> Result<(Self, Uuid, String), ApiError> {
        let (user, upload_id, request_id) = state.jwt.verify_upload_token(token)?;
        user.ensure_live(state).await?;
        Ok((user, upload_id, request_id))
    }

    /// The caller as a user of a tenant acting for themselves, who may issue credentials.
    ///
    /// A credential would outlive an impersonation, and a super admin only reads tenants.
    pub(crate) fn acting_for_self(self) -> Result<TenantUser, ApiError> {
        if self.role == Role::SuperAdmin || self.impersonation_event_id.is_some() {
            return Err(ApiError::Forbidden);
        }
        Ok(TenantUser {
            user_id: self.user_id,
            role: self.role,
            tenant_id: self.tenant_id.ok_or(ApiError::Forbidden)?,
        })
    }

    /// Check the user of a verified token against the live database state, as described at
    /// [`Self::from_access_token`].
    async fn ensure_live(&self, state: &AppState) -> Result<(), ApiError> {
        let row: Option<LiveUserAuthRow> = sqlx::query_as(
            "SELECT u.role,
                    u.tenant_id,
                    u.is_active AND COALESCE(t.is_active, TRUE) AS is_active,
                    u.token_version
             FROM users u
             LEFT JOIN tenants t ON t.id = u.tenant_id
             WHERE u.id = $1",
        )
        .bind(self.user_id)
        .fetch_optional(&state.pool)
        .await?;

        let Some(row) = row else {
            return Err(ApiError::Unauthorized);
        };
        if !row.is_active {
            return Err(ApiError::Unauthorized);
        }
        let live_role = Role::parse(&row.role).map_err(|_| ApiError::Unauthorized)?;
        if live_role != self.role {
            return Err(ApiError::Unauthorized);
        }
        if row.token_version != self.token_version {
            return Err(ApiError::Unauthorized);
        }
        if live_role != Role::SuperAdmin && row.tenant_id != self.tenant_id {
            return Err(ApiError::Unauthorized);
        }

        if let Some(event_id) = self.impersonation_event_id {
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
            .bind(self.user_id)
            .fetch_one(&state.pool)
            .await?;
            if !in_progress {
                return Err(ApiError::Unauthorized);
            }
        }
        Ok(())
    }
}

/// Return the token of an `Authorization: Bearer` header, or `None` when it is missing, empty or of
/// another scheme.
pub(crate) fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = bearer_token(&parts.headers).ok_or(ApiError::Unauthorized)?;
        if token.starts_with(api_keys::KEY_PREFIX) {
            let key = token.to_owned();
            return api_keys::authenticate(state, parts, &key).await;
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
    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use axum::routing::get;
    use axum::Router;
    use sqlx::postgres::PgPoolOptions;
    use tower::ServiceExt;

    use super::*;
    use crate::config::Config;

    fn test_state() -> AppState {
        let config = Config::for_test("postgres://kinet:kinet@localhost:5432/kinet");
        let pool = PgPoolOptions::new()
            .connect_lazy(&config.database_url)
            .expect("lazy pool");
        AppState::for_test(pool, config)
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
