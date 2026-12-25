//! Authenticated REST endpoints for per-user outbound email notification preferences.

use std::collections::{HashMap, HashSet};

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Transaction};
use utoipa::ToSchema;

use crate::auth::{AuthUser, Role};
use crate::error::{ApiError, ErrorResponse};
use crate::notifications::smtp::SMTP_SETTINGS_SINGLETON_ID;
use crate::notifications::NotificationType;
use crate::response::{ApiOk, ApiResponse};
use crate::AppState;

/// Build the router for user notification preference endpoints (`/api/v1/notifications/preferences`).
pub fn router() -> Router<AppState> {
    Router::new().route(
        "/api/v1/notifications/preferences",
        get(get_preferences).patch(update_preferences),
    )
}

/// Email delivery preference for a single notification event type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NotificationPreferenceItem {
    /// Notification event type governed by this preference.
    pub notification_type: NotificationType,
    /// Whether outbound email notifications are enabled for this event type.
    pub email_enabled: bool,
}

/// Response returned by `GET` and `PATCH /api/v1/notifications/preferences`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct NotificationPreferencesResponse {
    /// Whether SMTP email delivery is currently enabled globally for this deployment.
    pub email_delivery_enabled: bool,
    /// Role-allowed notification preferences in canonical order (absent rows default to `true`).
    pub items: Vec<NotificationPreferenceItem>,
}

/// Request body for `PATCH /api/v1/notifications/preferences`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct UpdateNotificationPreferencesRequest {
    /// Non-empty list of unique role-allowed preference updates to upsert.
    pub items: Vec<NotificationPreferenceItem>,
}

/// Fetch the authenticated user's email notification preferences for all role-allowed event types.
#[utoipa::path(
    get,
    path = "/api/v1/notifications/preferences",
    operation_id = "notifications_get_preferences",
    tag = "notifications",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Role-allowed email notification preferences", body = ApiResponse<NotificationPreferencesResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
    )
)]
pub async fn get_preferences(
    State(state): State<AppState>,
    auth_user: AuthUser,
) -> Result<ApiOk<NotificationPreferencesResponse>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let response = load_preferences_conn(&mut conn, auth_user.user_id, auth_user.role).await?;
    Ok(ApiOk(response))
}

/// Update one or more email notification preferences for the authenticated user.
#[utoipa::path(
    patch,
    path = "/api/v1/notifications/preferences",
    operation_id = "notifications_update_preferences",
    tag = "notifications",
    security(("bearer_auth" = [])),
    request_body = UpdateNotificationPreferencesRequest,
    responses(
        (status = 200, description = "Updated role-allowed email notification preferences", body = ApiResponse<NotificationPreferencesResponse>),
        (status = 400, description = "Empty list, duplicate type, or disallowed notification type", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
    )
)]
pub async fn update_preferences(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Json(req): Json<UpdateNotificationPreferencesRequest>,
) -> Result<ApiOk<NotificationPreferencesResponse>, ApiError> {
    validate_preference_updates(auth_user.role, &req.items)?;

    let mut tx = state.pool.begin().await?;
    upsert_preferences_tx(&mut tx, auth_user.user_id, &req.items).await?;
    let response = load_preferences_conn(&mut tx, auth_user.user_id, auth_user.role).await?;
    tx.commit().await?;

    Ok(ApiOk(response))
}

fn validate_preference_updates(
    role: Role,
    items: &[NotificationPreferenceItem],
) -> Result<(), ApiError> {
    if items.is_empty() {
        return Err(ApiError::Validation(
            "items must contain at least one notification preference".to_string(),
        ));
    }

    let mut seen = HashSet::with_capacity(items.len());
    for item in items {
        if !item.notification_type.is_allowed_for_role(role) {
            return Err(ApiError::Validation(format!(
                "notification_type '{}' is not allowed for role '{}'",
                item.notification_type.as_str(),
                role.as_str()
            )));
        }
        if !seen.insert(item.notification_type) {
            return Err(ApiError::Validation(format!(
                "duplicate notification_type '{}' in request",
                item.notification_type.as_str()
            )));
        }
    }

    Ok(())
}

async fn upsert_preferences_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: uuid::Uuid,
    items: &[NotificationPreferenceItem],
) -> Result<(), sqlx::Error> {
    for item in items {
        sqlx::query(
            "INSERT INTO user_notification_preferences (user_id, notification_type, email_enabled, updated_at)
             VALUES ($1, $2, $3, NOW())
             ON CONFLICT (user_id, notification_type) DO UPDATE
             SET email_enabled = EXCLUDED.email_enabled,
                 updated_at = NOW()",
        )
        .bind(user_id)
        .bind(item.notification_type.as_str())
        .bind(item.email_enabled)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn load_preferences_conn(
    conn: &mut sqlx::PgConnection,
    user_id: uuid::Uuid,
    role: Role,
) -> Result<NotificationPreferencesResponse, ApiError> {
    let email_delivery_enabled: bool =
        sqlx::query_scalar("SELECT enabled FROM smtp_settings WHERE id = $1")
            .bind(SMTP_SETTINGS_SINGLETON_ID)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(|| {
                ApiError::Internal(anyhow::anyhow!("smtp_settings singleton row is missing"))
            })?;

    let stored_rows: Vec<(String, bool)> = sqlx::query_as(
        "SELECT notification_type, email_enabled
         FROM user_notification_preferences
         WHERE user_id = $1",
    )
    .bind(user_id)
    .fetch_all(&mut *conn)
    .await?;

    let mut stored_map: HashMap<NotificationType, bool> = HashMap::with_capacity(stored_rows.len());
    for (raw_type, email_enabled) in stored_rows {
        if let Ok(parsed) = NotificationType::parse(&raw_type) {
            stored_map.insert(parsed, email_enabled);
        }
    }

    let items = NotificationType::allowed_for_role(role)
        .iter()
        .copied()
        .map(|notification_type| NotificationPreferenceItem {
            notification_type,
            email_enabled: stored_map.get(&notification_type).copied().unwrap_or(true),
        })
        .collect();

    Ok(NotificationPreferencesResponse {
        email_delivery_enabled,
        items,
    })
}
