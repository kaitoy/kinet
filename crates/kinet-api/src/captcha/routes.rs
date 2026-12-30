//! Super admin REST endpoints for configuring platform sign-up CAPTCHA verification.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};

use crate::auth::SuperAdminUser;
use crate::captcha::{
    get_captcha_settings, update_captcha_settings, CaptchaSettingsResponse,
    UpdateCaptchaSettingsRequest,
};
use crate::error::{ApiError, ErrorResponse};
use crate::response::{ApiOk, ApiResponse};
use crate::AppState;

/// Build the router for platform CAPTCHA administration endpoints (`/api/v1/platform/captcha`).
pub fn router() -> Router<AppState> {
    Router::new().route(
        "/api/v1/platform/captcha",
        get(platform_get_captcha_settings).patch(platform_update_captcha_settings),
    )
}

/// Fetch the singleton sign-up CAPTCHA configuration without exposing any stored secret key.
#[utoipa::path(
    get,
    path = "/api/v1/platform/captcha",
    operation_id = "platform_get_captcha_settings",
    tag = "platform",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Current platform CAPTCHA configuration", body = ApiResponse<CaptchaSettingsResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
    )
)]
pub async fn platform_get_captcha_settings(
    State(state): State<AppState>,
    _admin: SuperAdminUser,
) -> Result<ApiOk<CaptchaSettingsResponse>, ApiError> {
    let settings = get_captcha_settings(&state.pool).await?;
    Ok(ApiOk(settings))
}

/// Partially update and validate the singleton sign-up CAPTCHA configuration.
#[utoipa::path(
    patch,
    path = "/api/v1/platform/captcha",
    operation_id = "platform_update_captcha_settings",
    tag = "platform",
    security(("bearer_auth" = [])),
    request_body = UpdateCaptchaSettingsRequest,
    responses(
        (status = 200, description = "Updated platform CAPTCHA configuration", body = ApiResponse<CaptchaSettingsResponse>),
        (status = 400, description = "Validation error in merged CAPTCHA configuration", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
    )
)]
pub async fn platform_update_captcha_settings(
    State(state): State<AppState>,
    admin: SuperAdminUser,
    Json(req): Json<UpdateCaptchaSettingsRequest>,
) -> Result<ApiOk<CaptchaSettingsResponse>, ApiError> {
    let updated =
        update_captcha_settings(&state.pool, &state.cipher, req, Some(admin.0.user_id)).await?;
    Ok(ApiOk(updated))
}
