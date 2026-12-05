pub mod upload;

use axum::routing::post;
use axum::Router;

use crate::AppState;

/// Build the router for PowerSync sync upload command endpoints.
pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/sync/upload", post(upload::handle_upload))
}
