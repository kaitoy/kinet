//! Admin user account management API routes and self-service custom avatar endpoints.

/// Custom user avatar image upload, retrieval, and removal endpoints.
pub mod avatar;
/// Route handlers and DTOs for `/api/v1/users*`.
pub mod routes;

use axum::Router;

use crate::AppState;

/// Build the combined router for user management and custom avatar endpoints.
pub fn router() -> Router<AppState> {
    Router::new()
        .merge(routes::router())
        .merge(avatar::router())
}
