//! Admin-only REST endpoints for SMTP configuration, self-addressed test emails, and delivery outbox management.

use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Postgres, QueryBuilder};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AdminUser, SuperAdminUser};
use crate::error::{ApiError, ErrorResponse};
use crate::notifications::routes::{parse_rfc3339_utc, sql_comparison_op, unsupported_op_error};
use crate::notifications::smtp::{
    get_smtp_settings, resolve_smtp_config, update_smtp_settings, OutboundEmailMessage,
    SmtpResolveState, SmtpSettingsResponse, UpdateSmtpSettingsRequest,
};
use crate::notifications::worker::is_outbox_recipient_eligible;
use crate::notifications::{resolve_message_id_domain, NotificationType};
use crate::query::{parse_list_query, FilterOp, FilterSpec, SortSpec};
use crate::response::{ApiOk, ApiResponse};
use crate::tickets::search::escape_ilike_pattern;
use crate::AppState;

const MAX_OUTBOX_LIST_LIMIT: i64 = 100;
const SMTP_TEST_SUBJECT: &str = "kinet SMTP test";
const SMTP_TEST_BODY: &str =
    "This is a test email from kinet confirming that your saved SMTP settings are working.";
const OUTBOX_COLUMNS: &str = "id, channel, notification_id, ticket_id, recipient_user_id, notification_type, recipient, subject, payload, status, attempts, max_attempts, next_attempt_at, lease_expires_at, last_error, sent_at, created_at, updated_at";

/// Build the router for admin notification settings and outbox endpoints (`/api/v1/admin/notifications/*`).
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/admin/notifications/smtp",
            get(admin_get_smtp_settings).patch(admin_update_smtp_settings),
        )
        .route(
            "/api/v1/admin/notifications/smtp/test",
            post(admin_send_smtp_test_email),
        )
        .route(
            "/api/v1/admin/notifications/outbox",
            get(admin_list_notification_outbox),
        )
        .route(
            "/api/v1/admin/notifications/outbox/{id}",
            get(admin_get_notification_outbox_item).delete(admin_delete_notification_outbox_item),
        )
        .route(
            "/api/v1/admin/notifications/outbox/{id}/retry",
            post(admin_retry_notification_outbox_item),
        )
}

/// Response body returned after sending a self-addressed SMTP test email.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SendTestEmailResponse {
    /// Email address of the signed-in administrator that received the test message.
    pub sent_to: String,
}

/// Delivery lifecycle state of a row in `notification_outbox`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotificationOutboxStatus {
    /// Queued and awaiting its next delivery attempt.
    Pending,
    /// Currently claimed by an active delivery worker with a lease.
    Sending,
    /// Delivered to the configured outbound transport.
    Sent,
    /// Exhausted retry budget or failed permanently (dead letter).
    Failed,
}

impl NotificationOutboxStatus {
    /// Parse a snake_case outbox delivery status string.
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw.trim() {
            "pending" => Ok(Self::Pending),
            "sending" => Ok(Self::Sending),
            "sent" => Ok(Self::Sent),
            "failed" => Ok(Self::Failed),
            other => Err(ApiError::Validation(format!(
                "invalid outbox status '{other}'"
            ))),
        }
    }

    /// Return the snake_case database and wire representation of this status.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Sending => "sending",
            Self::Sent => "sent",
            Self::Failed => "failed",
        }
    }
}

/// Serialized row from `notification_outbox` returned to administrators.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NotificationOutboxRecord {
    /// Unique identifier of the outbox entry.
    pub id: Uuid,
    /// Outbound delivery channel (currently `"email"`).
    pub channel: String,
    /// Related in-app notification UUID, if it still exists.
    pub notification_id: Option<Uuid>,
    /// Related ticket UUID, if it still exists.
    pub ticket_id: Option<Uuid>,
    /// Recipient user account UUID, if it still exists.
    pub recipient_user_id: Option<Uuid>,
    /// Event category associated with this outbound message.
    pub notification_type: NotificationType,
    /// Target recipient address frozen at enqueue time.
    pub recipient: String,
    /// Rendered message subject line, if applicable to the channel.
    pub subject: Option<String>,
    /// Frozen channel-specific delivery payload (body, threading headers, deep link).
    #[schema(value_type = Object)]
    pub payload: Value,
    /// Current delivery lifecycle state.
    pub status: NotificationOutboxStatus,
    /// Number of delivery attempts executed so far.
    pub attempts: i32,
    /// Maximum attempts permitted before becoming a dead letter (`failed`).
    pub max_attempts: i32,
    /// Earliest timestamp at which the worker may attempt delivery again.
    pub next_attempt_at: DateTime<Utc>,
    /// Lease expiry timestamp while in `sending` state.
    pub lease_expires_at: Option<DateTime<Utc>>,
    /// Truncated last error message recorded for failed or retried attempts.
    pub last_error: Option<String>,
    /// Timestamp when the message was successfully delivered.
    pub sent_at: Option<DateTime<Utc>>,
    /// Timestamp when the outbox row was enqueued.
    pub created_at: DateTime<Utc>,
    /// Timestamp when the outbox row was last modified.
    pub updated_at: DateTime<Utc>,
}

/// Paginated list of outbox entries accompanied by global per-status counts.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NotificationOutboxListResponse {
    /// Page of outbox entries matching the active filter and sort parameters.
    pub items: Vec<NotificationOutboxRecord>,
    /// Total number of entries matching the active filter parameters.
    pub total: i64,
    /// Global count of `pending` outbox entries across all rows.
    pub pending_count: i64,
    /// Global count of `sending` outbox entries across all rows.
    pub sending_count: i64,
    /// Global count of `sent` outbox entries across all rows.
    pub sent_count: i64,
    /// Global count of `failed` (dead-letter) outbox entries across all rows.
    pub failed_count: i64,
    /// Maximum number of items requested for this page.
    pub limit: i64,
    /// Zero-based pagination offset.
    pub offset: i64,
}

/// Query parameters for `GET /api/v1/admin/notifications/outbox`.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct NotificationOutboxListQuery {
    /// Page size (`1..=100`, defaults to `20`).
    #[serde(default)]
    pub limit: Option<i64>,
    /// Number of matching records to skip (`>= 0`, defaults to `0`).
    #[serde(default)]
    pub offset: Option<i64>,
    /// Comma-separated sort fields (`created_at`, `updated_at`, `next_attempt_at`, `sent_at`, `status`, `attempts`, `channel`, `notification_type`, `recipient` and camelCase aliases); prefix `-` for descending (defaults to `-created_at`).
    #[serde(default)]
    pub s: Option<String>,
    /// Repeatable `field:op:value` filters (`channel`, `status`, `notification_type`, `recipient`, `ticket_id`, `created_at`).
    #[serde(default)]
    pub q: Option<Vec<String>>,
}

#[derive(Debug, sqlx::FromRow)]
struct OutboxRow {
    id: Uuid,
    channel: String,
    notification_id: Option<Uuid>,
    ticket_id: Option<Uuid>,
    recipient_user_id: Option<Uuid>,
    notification_type: String,
    recipient: String,
    subject: Option<String>,
    payload: Value,
    status: String,
    attempts: i32,
    max_attempts: i32,
    next_attempt_at: DateTime<Utc>,
    lease_expires_at: Option<DateTime<Utc>>,
    last_error: Option<String>,
    sent_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl OutboxRow {
    fn into_record(self) -> Result<NotificationOutboxRecord, ApiError> {
        Ok(NotificationOutboxRecord {
            id: self.id,
            channel: self.channel,
            notification_id: self.notification_id,
            ticket_id: self.ticket_id,
            recipient_user_id: self.recipient_user_id,
            notification_type: NotificationType::parse(&self.notification_type)?,
            recipient: self.recipient,
            subject: self.subject,
            payload: self.payload,
            status: NotificationOutboxStatus::parse(&self.status)?,
            attempts: self.attempts,
            max_attempts: self.max_attempts,
            next_attempt_at: self.next_attempt_at,
            lease_expires_at: self.lease_expires_at,
            last_error: self.last_error,
            sent_at: self.sent_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

#[derive(Debug, sqlx::FromRow)]
struct OutboxStatusCounts {
    pending_count: i64,
    sending_count: i64,
    sent_count: i64,
    failed_count: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutboxFilterColumn {
    Channel,
    Status,
    NotificationType,
    Recipient,
    TicketId,
    CreatedAt,
}

impl OutboxFilterColumn {
    fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw {
            "channel" => Ok(Self::Channel),
            "status" => Ok(Self::Status),
            "notification_type" | "notificationType" => Ok(Self::NotificationType),
            "recipient" => Ok(Self::Recipient),
            "ticket_id" | "ticketId" => Ok(Self::TicketId),
            "created_at" | "createdAt" => Ok(Self::CreatedAt),
            other => Err(ApiError::Validation(format!(
                "unsupported filter field '{other}'"
            ))),
        }
    }

    const fn sql_column(self) -> &'static str {
        match self {
            Self::Channel => "channel",
            Self::Status => "status",
            Self::NotificationType => "notification_type",
            Self::Recipient => "recipient",
            Self::TicketId => "ticket_id",
            Self::CreatedAt => "created_at",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutboxSortColumn {
    CreatedAt,
    UpdatedAt,
    NextAttemptAt,
    SentAt,
    Status,
    Attempts,
    Channel,
    NotificationType,
    Recipient,
}

impl OutboxSortColumn {
    fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw {
            "created_at" | "createdAt" => Ok(Self::CreatedAt),
            "updated_at" | "updatedAt" => Ok(Self::UpdatedAt),
            "next_attempt_at" | "nextAttemptAt" => Ok(Self::NextAttemptAt),
            "sent_at" | "sentAt" => Ok(Self::SentAt),
            "status" => Ok(Self::Status),
            "attempts" => Ok(Self::Attempts),
            "channel" => Ok(Self::Channel),
            "notification_type" | "notificationType" => Ok(Self::NotificationType),
            "recipient" => Ok(Self::Recipient),
            other => Err(ApiError::Validation(format!(
                "unsupported sort field '{other}'"
            ))),
        }
    }

    const fn sql_column(self) -> &'static str {
        match self {
            Self::CreatedAt => "created_at",
            Self::UpdatedAt => "updated_at",
            Self::NextAttemptAt => "next_attempt_at",
            Self::SentAt => "sent_at",
            Self::Status => "status",
            Self::Attempts => "attempts",
            Self::Channel => "channel",
            Self::NotificationType => "notification_type",
            Self::Recipient => "recipient",
        }
    }
}

/// Fetch the singleton SMTP settings without exposing any stored password ciphertext or plaintext.
#[utoipa::path(
    get,
    path = "/api/v1/admin/notifications/smtp",
    operation_id = "admin_get_smtp_settings",
    tag = "notifications",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Current singleton SMTP configuration", body = ApiResponse<SmtpSettingsResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
    )
)]
pub async fn admin_get_smtp_settings(
    State(state): State<AppState>,
    _admin: SuperAdminUser,
) -> Result<ApiOk<SmtpSettingsResponse>, ApiError> {
    let settings = get_smtp_settings(&state.pool, state.config.app_base_url.is_some()).await?;
    Ok(ApiOk(settings))
}

/// Partially update and validate the singleton SMTP settings.
#[utoipa::path(
    patch,
    path = "/api/v1/admin/notifications/smtp",
    operation_id = "admin_update_smtp_settings",
    tag = "notifications",
    security(("bearer_auth" = [])),
    request_body = UpdateSmtpSettingsRequest,
    responses(
        (status = 200, description = "Updated singleton SMTP configuration", body = ApiResponse<SmtpSettingsResponse>),
        (status = 400, description = "Validation error in merged SMTP configuration", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
    )
)]
pub async fn admin_update_smtp_settings(
    State(state): State<AppState>,
    admin: SuperAdminUser,
    Json(req): Json<UpdateSmtpSettingsRequest>,
) -> Result<ApiOk<SmtpSettingsResponse>, ApiError> {
    let updated = update_smtp_settings(
        &state.pool,
        &state.cipher,
        req,
        Some(admin.0.user_id),
        state.config.app_base_url.is_some(),
    )
    .await?;
    Ok(ApiOk(updated))
}

/// Send a fixed SMTP test email solely to the signed-in administrator's own account email.
#[utoipa::path(
    post,
    path = "/api/v1/admin/notifications/smtp/test",
    operation_id = "admin_send_smtp_test_email",
    tag = "notifications",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Test email handed to the configured SMTP relay", body = ApiResponse<SendTestEmailResponse>),
        (status = 400, description = "SMTP is disabled, incomplete, undecryptable, or admin has no email", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Super admin role required", body = ErrorResponse),
        (status = 502, description = "SMTP relay failed to accept the test email", body = ErrorResponse),
    )
)]
pub async fn admin_send_smtp_test_email(
    State(state): State<AppState>,
    admin: SuperAdminUser,
) -> Result<ApiOk<SendTestEmailResponse>, ApiError> {
    let smtp_config = match resolve_smtp_config(&state.pool, &state.cipher).await? {
        SmtpResolveState::Disabled => {
            return Err(ApiError::Validation(
                "SMTP delivery is disabled or incomplete".to_string(),
            ));
        }
        SmtpResolveState::Undecryptable => {
            return Err(ApiError::Validation(
                "stored SMTP password cannot be decrypted; please re-enter the SMTP password"
                    .to_string(),
            ));
        }
        SmtpResolveState::Ready(cfg) => cfg,
    };

    let recipient_email: Option<String> =
        sqlx::query_scalar("SELECT email FROM users WHERE id = $1 AND is_active = TRUE")
            .bind(admin.0.user_id)
            .fetch_optional(&state.pool)
            .await?;
    let Some(sent_to) = recipient_email
        .map(|raw| raw.trim().to_string())
        .filter(|s| !s.is_empty())
    else {
        return Err(ApiError::Validation(
            "calling admin account has no email address".to_string(),
        ));
    };

    let domain = resolve_message_id_domain(
        state.config.app_base_url.as_deref(),
        Some(smtp_config.from_email.as_str()),
    );
    let message = OutboundEmailMessage {
        to: sent_to.clone(),
        subject: SMTP_TEST_SUBJECT.to_string(),
        body: SMTP_TEST_BODY.to_string(),
        message_id: Some(format!("<smtp-test-{}@{domain}>", Uuid::now_v7())),
        in_reply_to: None,
        references: Vec::new(),
    };

    if let Err(err) = state.email_sender.send_one(&smtp_config, &message).await {
        tracing::warn!(
            admin_user_id = %admin.0.user_id,
            error = %err,
            permanent = err.permanent,
            "failed to send SMTP test email"
        );
        return Err(ApiError::BadGateway(
            "failed to send test email via the configured SMTP relay".to_string(),
        ));
    }

    Ok(ApiOk(SendTestEmailResponse { sent_to }))
}

/// List outbound notification outbox entries with filtering, sorting, pagination, and global status counts.
#[utoipa::path(
    get,
    path = "/api/v1/admin/notifications/outbox",
    operation_id = "admin_list_notification_outbox",
    tag = "notifications",
    security(("bearer_auth" = [])),
    params(NotificationOutboxListQuery),
    responses(
        (status = 200, description = "Paginated notification outbox entries with status counts", body = ApiResponse<NotificationOutboxListResponse>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn admin_list_notification_outbox(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<NotificationOutboxListResponse>, ApiError> {
    let list_query = parse_list_query(raw_query.as_deref())?;
    if !list_query.fields.is_empty() {
        return Err(ApiError::Validation(
            "unsupported query parameter 'field'".to_string(),
        ));
    }
    if list_query.limit > MAX_OUTBOX_LIST_LIMIT {
        return Err(ApiError::Validation(format!(
            "limit must be between 1 and {MAX_OUTBOX_LIST_LIMIT}"
        )));
    }

    let parsed_filters: Vec<(OutboxFilterColumn, &FilterSpec)> = list_query
        .filters
        .iter()
        .map(|spec| Ok((OutboxFilterColumn::parse(&spec.field)?, spec)))
        .collect::<Result<_, ApiError>>()?;

    let parsed_sort: Vec<(OutboxSortColumn, &SortSpec)> = list_query
        .sort
        .iter()
        .map(|spec| Ok((OutboxSortColumn::parse(&spec.field)?, spec)))
        .collect::<Result<_, ApiError>>()?;

    let mut count_qb = QueryBuilder::<Postgres>::new(
        "SELECT COUNT(*) FROM notification_outbox WHERE tenant_id = ",
    );
    count_qb.push_bind(admin.tenant_id);
    for &(col, spec) in &parsed_filters {
        apply_outbox_filter(&mut count_qb, col, spec)?;
    }

    let mut select_qb = QueryBuilder::<Postgres>::new(format!(
        "SELECT {OUTBOX_COLUMNS} FROM notification_outbox WHERE tenant_id = "
    ));
    select_qb.push_bind(admin.tenant_id);
    for &(col, spec) in &parsed_filters {
        apply_outbox_filter(&mut select_qb, col, spec)?;
    }
    apply_outbox_sort(&mut select_qb, &parsed_sort);
    select_qb.push(" LIMIT ");
    select_qb.push_bind(list_query.limit);
    select_qb.push(" OFFSET ");
    select_qb.push_bind(list_query.offset);

    let total: i64 = count_qb.build_query_scalar().fetch_one(&state.pool).await?;
    let counts = sqlx::query_as::<_, OutboxStatusCounts>(
        "SELECT
             COUNT(*) FILTER (WHERE status = 'pending') AS pending_count,
             COUNT(*) FILTER (WHERE status = 'sending') AS sending_count,
             COUNT(*) FILTER (WHERE status = 'sent') AS sent_count,
             COUNT(*) FILTER (WHERE status = 'failed') AS failed_count
         FROM notification_outbox
         WHERE tenant_id = $1",
    )
    .bind(admin.tenant_id)
    .fetch_one(&state.pool)
    .await?;

    let rows: Vec<OutboxRow> = select_qb.build_query_as().fetch_all(&state.pool).await?;
    let items = rows
        .into_iter()
        .map(OutboxRow::into_record)
        .collect::<Result<Vec<_>, _>>()?;

    Ok(ApiOk(NotificationOutboxListResponse {
        items,
        total,
        pending_count: counts.pending_count,
        sending_count: counts.sending_count,
        sent_count: counts.sent_count,
        failed_count: counts.failed_count,
        limit: list_query.limit,
        offset: list_query.offset,
    }))
}

/// Fetch a single notification outbox entry by ID including payload and last error.
#[utoipa::path(
    get,
    path = "/api/v1/admin/notifications/outbox/{id}",
    operation_id = "admin_get_notification_outbox_item",
    tag = "notifications",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Notification outbox entry UUID"),
    ),
    responses(
        (status = 200, description = "Notification outbox entry details", body = ApiResponse<NotificationOutboxRecord>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Outbox entry not found", body = ErrorResponse),
    )
)]
pub async fn admin_get_notification_outbox_item(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
) -> Result<ApiOk<NotificationOutboxRecord>, ApiError> {
    let sql = format!(
        "SELECT {OUTBOX_COLUMNS} FROM notification_outbox WHERE id = $1 AND tenant_id = $2"
    );
    let row: OutboxRow = sqlx::query_as(&sql)
        .bind(id)
        .bind(admin.tenant_id)
        .fetch_optional(&state.pool)
        .await?
        .ok_or(ApiError::NotFound)?;

    Ok(ApiOk(row.into_record()?))
}

/// Manually requeue a dead-letter (`failed`) outbox entry after re-verifying recipient eligibility.
#[utoipa::path(
    post,
    path = "/api/v1/admin/notifications/outbox/{id}/retry",
    operation_id = "admin_retry_notification_outbox_item",
    tag = "notifications",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Notification outbox entry UUID"),
    ),
    responses(
        (status = 200, description = "Outbox entry reset to pending for immediate retry", body = ApiResponse<NotificationOutboxRecord>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Outbox entry not found", body = ErrorResponse),
        (status = 409, description = "Entry is not failed or recipient is no longer eligible", body = ErrorResponse),
    )
)]
pub async fn admin_retry_notification_outbox_item(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
) -> Result<ApiOk<NotificationOutboxRecord>, ApiError> {
    let mut tx = state.pool.begin().await?;
    let lock_sql = format!(
        "SELECT {OUTBOX_COLUMNS} FROM notification_outbox
         WHERE id = $1 AND tenant_id = $2
         FOR UPDATE"
    );
    let row: OutboxRow = sqlx::query_as(&lock_sql)
        .bind(id)
        .bind(admin.tenant_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::NotFound)?;

    if row.status != NotificationOutboxStatus::Failed.as_str() {
        return Err(ApiError::BusinessConflict(format!(
            "cannot retry outbox entry with status '{}'",
            row.status
        )));
    }

    let eligible = is_outbox_recipient_eligible(
        &mut *tx,
        row.recipient_user_id,
        row.ticket_id,
        &row.notification_type,
        &row.recipient,
    )
    .await?;
    if !eligible {
        return Err(ApiError::BusinessConflict(
            "recipient is no longer eligible to receive this notification".to_string(),
        ));
    }

    let update_sql = format!(
        "UPDATE notification_outbox
         SET status = 'pending',
             attempts = 0,
             next_attempt_at = NOW(),
             lease_expires_at = NULL,
             last_error = NULL,
             updated_at = NOW()
         WHERE id = $1
         RETURNING {OUTBOX_COLUMNS}"
    );
    let updated: OutboxRow = sqlx::query_as(&update_sql)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok(ApiOk(updated.into_record()?))
}

/// Delete a terminal (`sent` or `failed`) notification outbox entry.
#[utoipa::path(
    delete,
    path = "/api/v1/admin/notifications/outbox/{id}",
    operation_id = "admin_delete_notification_outbox_item",
    tag = "notifications",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Notification outbox entry UUID"),
    ),
    responses(
        (status = 204, description = "Outbox entry deleted"),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Outbox entry not found", body = ErrorResponse),
        (status = 409, description = "Cannot delete a pending or sending outbox entry", body = ErrorResponse),
    )
)]
pub async fn admin_delete_notification_outbox_item(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let mut tx = state.pool.begin().await?;
    let status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM notification_outbox WHERE id = $1 AND tenant_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(admin.tenant_id)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(status) = status else {
        return Err(ApiError::NotFound);
    };
    if status == NotificationOutboxStatus::Pending.as_str()
        || status == NotificationOutboxStatus::Sending.as_str()
    {
        return Err(ApiError::BusinessConflict(format!(
            "cannot delete outbox entry with status '{status}'"
        )));
    }

    sqlx::query("DELETE FROM notification_outbox WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    Ok(StatusCode::NO_CONTENT)
}

fn parse_outbox_channel(raw: &str) -> Result<String, ApiError> {
    match raw.trim() {
        "email" => Ok("email".to_string()),
        other => Err(ApiError::Validation(format!(
            "invalid outbox channel '{other}'"
        ))),
    }
}

fn apply_outbox_filter(
    qb: &mut QueryBuilder<'_, Postgres>,
    col: OutboxFilterColumn,
    spec: &FilterSpec,
) -> Result<(), ApiError> {
    let expr = col.sql_column();
    match col {
        OutboxFilterColumn::Channel => {
            apply_enum_filter(qb, expr, spec, parse_outbox_channel)?;
        }
        OutboxFilterColumn::Status => {
            apply_enum_filter(qb, expr, spec, |raw| {
                NotificationOutboxStatus::parse(raw).map(|s| s.as_str().to_string())
            })?;
        }
        OutboxFilterColumn::NotificationType => {
            apply_enum_filter(qb, expr, spec, |raw| {
                NotificationType::parse(raw.trim()).map(|t| t.as_str().to_string())
            })?;
        }
        OutboxFilterColumn::Recipient => match spec.op {
            FilterOp::Eq | FilterOp::Ne => {
                qb.push(" AND ");
                qb.push(expr);
                qb.push(if spec.op == FilterOp::Eq {
                    " = "
                } else {
                    " <> "
                });
                qb.push_bind(spec.value.clone());
            }
            FilterOp::Like => {
                qb.push(" AND ");
                qb.push(expr);
                qb.push(" ILIKE ");
                qb.push_bind(escape_ilike_pattern(&spec.value));
                qb.push(r" ESCAPE '\'");
            }
            other => return Err(unsupported_op_error(&spec.field, other)),
        },
        OutboxFilterColumn::TicketId => match spec.op {
            FilterOp::Eq | FilterOp::Ne => {
                let parsed = Uuid::parse_str(spec.value.trim()).map_err(|_| {
                    ApiError::Validation(format!(
                        "invalid UUID '{}' for field '{}'",
                        spec.value, spec.field
                    ))
                })?;
                qb.push(" AND ");
                qb.push(expr);
                qb.push(if spec.op == FilterOp::Eq {
                    " = "
                } else {
                    " <> "
                });
                qb.push_bind(parsed);
            }
            FilterOp::In => {
                let ids: Vec<Uuid> = spec
                    .value
                    .split(',')
                    .map(|raw| {
                        Uuid::parse_str(raw.trim()).map_err(|_| {
                            ApiError::Validation(format!(
                                "invalid UUID '{}' for field '{}'",
                                raw.trim(),
                                spec.field
                            ))
                        })
                    })
                    .collect::<Result<_, _>>()?;
                qb.push(" AND ");
                qb.push(expr);
                qb.push(" = ANY(");
                qb.push_bind(ids);
                qb.push(")");
            }
            other => return Err(unsupported_op_error(&spec.field, other)),
        },
        OutboxFilterColumn::CreatedAt => match spec.op {
            FilterOp::Eq
            | FilterOp::Ne
            | FilterOp::Lt
            | FilterOp::Lte
            | FilterOp::Gt
            | FilterOp::Gte => {
                let ts = parse_rfc3339_utc(spec.value.trim(), &spec.field)?;
                qb.push(" AND ");
                qb.push(expr);
                qb.push(sql_comparison_op(spec.op));
                qb.push_bind(ts);
            }
            other => return Err(unsupported_op_error(&spec.field, other)),
        },
    }

    Ok(())
}

fn apply_enum_filter<F>(
    qb: &mut QueryBuilder<'_, Postgres>,
    expr: &str,
    spec: &FilterSpec,
    parse: F,
) -> Result<(), ApiError>
where
    F: Fn(&str) -> Result<String, ApiError>,
{
    match spec.op {
        FilterOp::Eq | FilterOp::Ne => {
            let parsed = parse(&spec.value)?;
            qb.push(" AND ");
            qb.push(expr);
            qb.push(if spec.op == FilterOp::Eq {
                " = "
            } else {
                " <> "
            });
            qb.push_bind(parsed);
        }
        FilterOp::In => {
            let values: Vec<String> = spec.value.split(',').map(parse).collect::<Result<_, _>>()?;
            qb.push(" AND ");
            qb.push(expr);
            qb.push(" = ANY(");
            qb.push_bind(values);
            qb.push(")");
        }
        other => return Err(unsupported_op_error(&spec.field, other)),
    }
    Ok(())
}

fn apply_outbox_sort(
    qb: &mut QueryBuilder<'_, Postgres>,
    parsed_sort: &[(OutboxSortColumn, &SortSpec)],
) {
    if parsed_sort.is_empty() {
        qb.push(" ORDER BY created_at DESC, id DESC");
        return;
    }

    qb.push(" ORDER BY ");
    for (idx, (col, spec)) in parsed_sort.iter().enumerate() {
        if idx > 0 {
            qb.push(", ");
        }
        qb.push(col.sql_column());
        qb.push(if spec.descending { " DESC" } else { " ASC" });
    }
    let tie_dir = if parsed_sort.last().is_some_and(|(_, spec)| spec.descending) {
        " DESC"
    } else {
        " ASC"
    };
    qb.push(", id");
    qb.push(tie_dir);
}
