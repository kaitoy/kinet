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

        let (scheme, token) = raw_header
            .split_once(' ')
            .ok_or(ApiError::Unauthorized)?;
        if !scheme.eq_ignore_ascii_case("bearer") {
            return Err(ApiError::Unauthorized);
        }
        let token = token.trim();
        if token.is_empty() {
            return Err(ApiError::Unauthorized);
        }

        state.jwt.verify_access_token(token)
    }
}

/// Extractor enforcing that the authenticated caller has the `operator` role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperatorUser(pub AuthUser);

impl FromRequestParts<AppState> for OperatorUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        if user.role != Role::Operator {
            return Err(ApiError::Forbidden);
        }
        Ok(Self(user))
    }
}

/// Extractor enforcing that the authenticated caller has the `requester` role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequesterUser(pub AuthUser);

impl FromRequestParts<AppState> for RequesterUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        if user.role != Role::Requester {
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
        AppState {
            pool,
            config: Arc::new(config),
            jwt,
        }
    }

    #[tokio::test]
    async fn extractors_enforce_authentication_and_roles() {
        async fn ops_only(OperatorUser(u): OperatorUser) -> String {
            u.user_id.to_string()
        }
        async fn req_only(RequesterUser(u): RequesterUser) -> String {
            u.user_id.to_string()
        }

        let state = test_state();
        let app = Router::new()
            .route("/ops", get(ops_only))
            .route("/req", get(req_only))
            .with_state(state.clone());

        let uid = Uuid::now_v7();
        let ops_tok = state.jwt.issue_access_token(uid, Role::Operator).unwrap();
        let req_tok = state.jwt.issue_access_token(uid, Role::Requester).unwrap();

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

        // Wrong role -> 403 Forbidden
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

        // Matching role -> 200 OK (and case-insensitive bearer scheme works)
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
