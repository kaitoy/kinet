//! In-app system notifications core types and formatting helpers.

pub(crate) mod emit;
pub mod routes;
pub mod smtp;

pub use routes::router;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::domain::TicketType;
use crate::error::ApiError;

const MAX_BODY_CHARS: usize = 200;

/// Supported in-app system notification event types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotificationType {
    /// A ticket was assigned directly to the recipient user.
    TicketAssigned,
    /// A ticket was assigned to a group the recipient belongs to.
    TicketGroupAssigned,
    /// A ticket's workflow status changed.
    TicketStatusChanged,
}

impl NotificationType {
    /// Parse a snake_case notification type string into [`NotificationType`].
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw {
            "ticket_assigned" => Ok(Self::TicketAssigned),
            "ticket_group_assigned" => Ok(Self::TicketGroupAssigned),
            "ticket_status_changed" => Ok(Self::TicketStatusChanged),
            other => Err(ApiError::Validation(format!(
                "invalid notification_type '{other}'"
            ))),
        }
    }

    /// Return the snake_case wire and database representation of this notification type.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::TicketAssigned => "ticket_assigned",
            Self::TicketGroupAssigned => "ticket_group_assigned",
            Self::TicketStatusChanged => "ticket_status_changed",
        }
    }
}

/// Serialized notification record returned by the notifications REST API.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NotificationRecord {
    /// Unique identifier of the notification.
    pub id: Uuid,
    /// Identifier of the ticket associated with this notification.
    pub ticket_id: Uuid,
    /// Identifier of the user who triggered the notification, if any.
    pub actor_id: Option<Uuid>,
    /// Event category describing why this notification was emitted.
    pub notification_type: NotificationType,
    /// Short human-readable summary shown as the notification heading.
    pub title: String,
    /// Optional secondary detail line (truncated to 200 Unicode scalar values plus ellipsis).
    pub body: Option<String>,
    /// Structured metadata describing the ticket, group, or status transition.
    #[schema(value_type = Object)]
    pub payload: Value,
    /// Whether the recipient has marked this notification as read.
    pub read: bool,
    /// Timestamp when the notification was created.
    pub created_at: DateTime<Utc>,
}

/// Paginated list of notifications and unread badge count for the authenticated user.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NotificationListResponse {
    /// Page of notifications ordered newest first.
    pub items: Vec<NotificationRecord>,
    /// Total number of notifications matching the active filter.
    pub total: i64,
    /// Total number of unread notifications for the recipient.
    pub unread_count: i64,
    /// Maximum number of items requested for this page.
    pub limit: i64,
    /// Zero-based pagination offset.
    pub offset: i64,
}

/// Request body for updating a single notification's read state.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct UpdateNotificationRequest {
    /// Target read state (`true` to mark read, `false` to mark unread).
    pub read: bool,
}

/// Response body returned after marking all unread notifications as read.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MarkAllReadResponse {
    /// Number of notifications transitioned from unread to read.
    pub updated_count: i64,
}

/// Truncate `text` to at most `max_chars` Unicode scalar values, appending `"…"` when truncated.
fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

/// Build the `(title, body, payload)` tuple for a notification event.
pub(crate) fn format_notification_content(
    kind: NotificationType,
    ticket_key: &str,
    ticket_type: TicketType,
    ticket_title: &str,
    group: Option<(Uuid, &str)>,
    status_change: Option<(&str, &str, &str, &str)>,
) -> (String, Option<String>, Value) {
    let mut payload = json!({
        "ticket_key": ticket_key,
        "ticket_type": ticket_type.as_str(),
        "ticket_title": ticket_title,
    });

    let trimmed_title = ticket_title.trim();
    let default_body = if trimmed_title.is_empty() {
        None
    } else {
        Some(truncate_chars(trimmed_title, MAX_BODY_CHARS))
    };

    match kind {
        NotificationType::TicketAssigned => {
            let title = format!("{ticket_key} assigned to you");
            (title, default_body, payload)
        }
        NotificationType::TicketGroupAssigned => {
            let title = if let Some((group_id, group_name)) = group {
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("group_id".to_string(), json!(group_id.to_string()));
                    obj.insert("group_name".to_string(), json!(group_name));
                }
                format!("{ticket_key} assigned to {group_name}")
            } else {
                format!("{ticket_key} assigned to group")
            };
            (title, default_body, payload)
        }
        NotificationType::TicketStatusChanged => {
            if let Some((from_status, to_status, from_status_label, to_status_label)) =
                status_change
            {
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("from_status".to_string(), json!(from_status));
                    obj.insert("to_status".to_string(), json!(to_status));
                    obj.insert("from_status_label".to_string(), json!(from_status_label));
                    obj.insert("to_status_label".to_string(), json!(to_status_label));
                }
                let title = format!("{ticket_key} status changed to {to_status_label}");
                let body = if trimmed_title.is_empty() {
                    Some(format!("{from_status_label} → {to_status_label}"))
                } else {
                    let truncated_title = truncate_chars(trimmed_title, MAX_BODY_CHARS);
                    Some(format!(
                        "{truncated_title} ({from_status_label} → {to_status_label})"
                    ))
                };
                (title, body, payload)
            } else {
                let title = format!("{ticket_key} status changed");
                (title, default_body, payload)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::TicketType;
    use crate::error::ApiError;
    use uuid::Uuid;

    #[test]
    fn formats_ticket_assigned_notification() {
        let (title, body, payload) = format_notification_content(
            NotificationType::TicketAssigned,
            "INC-42",
            TicketType::Incident,
            "Database latency spike",
            None,
            None,
        );

        assert_eq!(title, "INC-42 assigned to you");
        assert_eq!(body.as_deref(), Some("Database latency spike"));
        assert_eq!(payload["ticket_key"], "INC-42");
        assert_eq!(payload["ticket_type"], "incident");
        assert_eq!(payload["ticket_title"], "Database latency spike");
    }

    #[test]
    fn formats_ticket_group_assigned_notification() {
        let group_id = Uuid::now_v7();
        let (title, body, payload) = format_notification_content(
            NotificationType::TicketGroupAssigned,
            "INC-42",
            TicketType::Incident,
            "Database latency spike",
            Some((group_id, "Platform Ops")),
            None,
        );

        assert_eq!(title, "INC-42 assigned to Platform Ops");
        assert_eq!(body.as_deref(), Some("Database latency spike"));
        assert_eq!(payload["ticket_key"], "INC-42");
        assert_eq!(payload["ticket_type"], "incident");
        assert_eq!(payload["ticket_title"], "Database latency spike");
        assert_eq!(payload["group_id"], group_id.to_string());
        assert_eq!(payload["group_name"], "Platform Ops");
    }

    #[test]
    fn formats_ticket_status_changed_notification() {
        let (title, body, payload) = format_notification_content(
            NotificationType::TicketStatusChanged,
            "REQ-18",
            TicketType::Request,
            "VPN access",
            None,
            Some(("new", "in_progress", "New", "In Progress")),
        );

        assert_eq!(title, "REQ-18 status changed to In Progress");
        assert_eq!(body.as_deref(), Some("VPN access (New → In Progress)"));
        assert_eq!(payload["ticket_key"], "REQ-18");
        assert_eq!(payload["ticket_type"], "request");
        assert_eq!(payload["ticket_title"], "VPN access");
        assert_eq!(payload["from_status"], "new");
        assert_eq!(payload["to_status"], "in_progress");
        assert_eq!(payload["from_status_label"], "New");
        assert_eq!(payload["to_status_label"], "In Progress");
        assert!(payload.get("group_id").is_none());
        assert!(payload.get("group_name").is_none());

        let (_, trimmed_body, _) = format_notification_content(
            NotificationType::TicketStatusChanged,
            "REQ-18",
            TicketType::Request,
            "  VPN access  ",
            None,
            Some(("new", "in_progress", "New", "In Progress")),
        );
        assert_eq!(
            trimmed_body.as_deref(),
            Some("VPN access (New → In Progress)")
        );

        let (_, empty_title_body, _) = format_notification_content(
            NotificationType::TicketStatusChanged,
            "REQ-18",
            TicketType::Request,
            "   ",
            None,
            Some(("new", "in_progress", "New", "In Progress")),
        );
        assert_eq!(empty_title_body.as_deref(), Some("New → In Progress"));
    }

    #[test]
    fn truncates_multibyte_unicode_body_and_parses_notification_type() {
        let long_title = "あ".repeat(250);
        let (_, body, _) = format_notification_content(
            NotificationType::TicketAssigned,
            "INC-99",
            TicketType::Incident,
            &long_title,
            None,
            None,
        );

        let expected = format!("{}…", "あ".repeat(200));
        assert_eq!(body.as_deref(), Some(expected.as_str()));
        assert_eq!(body.as_ref().unwrap().chars().count(), 201);

        let (_, status_body, _) = format_notification_content(
            NotificationType::TicketStatusChanged,
            "INC-99",
            TicketType::Incident,
            &long_title,
            None,
            Some(("new", "in_progress", "New", "In Progress")),
        );
        let expected_status_body = format!("{}… (New → In Progress)", "あ".repeat(200));
        assert_eq!(status_body.as_deref(), Some(expected_status_body.as_str()));

        assert_eq!(
            NotificationType::parse("ticket_assigned").unwrap(),
            NotificationType::TicketAssigned
        );
        assert_eq!(
            NotificationType::parse("ticket_group_assigned").unwrap(),
            NotificationType::TicketGroupAssigned
        );
        assert_eq!(
            NotificationType::parse("ticket_status_changed").unwrap(),
            NotificationType::TicketStatusChanged
        );
        assert_eq!(NotificationType::TicketAssigned.as_str(), "ticket_assigned");
        assert_eq!(
            NotificationType::TicketGroupAssigned.as_str(),
            "ticket_group_assigned"
        );
        assert_eq!(
            NotificationType::TicketStatusChanged.as_str(),
            "ticket_status_changed"
        );

        let err = NotificationType::parse("unknown_type").unwrap_err();
        assert!(matches!(err, ApiError::Validation(_)));
    }
}
