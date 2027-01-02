//! In-app and outbound email notification core types, role filtering, and formatting helpers.

pub mod admin_routes;
pub(crate) mod emit;
pub mod hub;
pub mod preferences;
pub mod routes;
pub mod smtp;
pub mod worker;

use axum::http::Uri;
use axum::Router;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::Role;
use crate::domain::TicketType;
use crate::error::ApiError;
use crate::AppState;

/// Build the combined router for user notifications, email preferences, and admin SMTP/outbox endpoints.
pub fn router() -> Router<AppState> {
    routes::router()
        .merge(preferences::router())
        .merge(admin_routes::router())
}

/// Move notifications with a transaction ID that this PostgreSQL cluster has not reached yet before
/// all others, and return how many there were.
///
/// They come from a dump of a cluster that had counted further. Event streams would hold them back,
/// and send them to agents again once this cluster gets there. Run this before serving requests.
pub async fn reset_restored_positions(conn: &mut PgConnection) -> Result<u64, sqlx::Error> {
    // Never matches a notification that another instance is adding: the statement does not see it.
    let reset = sqlx::query(
        "UPDATE notifications SET xact_id = '0'
         WHERE xact_id >= pg_snapshot_xmax(pg_current_snapshot())",
    );
    Ok(reset.execute(conn).await?.rows_affected())
}

const MAX_BODY_CHARS: usize = 200;
const MAX_EMAIL_TITLE_CHARS: usize = 120;
const MAX_EMAIL_DESCRIPTION_CHARS: usize = 1000;
const MAX_EMAIL_COMMENT_CHARS: usize = 2000;
const EMAIL_FOOTER: &str =
    "Manage your email notification preferences in your kinet profile settings.";

const ALL_NOTIFICATION_TYPES: [NotificationType; 10] = [
    NotificationType::TicketCreated,
    NotificationType::TicketAssigned,
    NotificationType::TicketGroupAssigned,
    NotificationType::TicketStatusChanged,
    NotificationType::PublicCommentAdded,
    NotificationType::InternalCommentAdded,
    NotificationType::PriorityEscalated,
    NotificationType::ApprovalRequested,
    NotificationType::ApprovalDecided,
    NotificationType::AutomationAlert,
];

/// Condition a [`Role::Requester`] recipient must satisfy to receive a [`NotificationType`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RequesterRequirement {
    /// The requester must be able to open the ticket in the portal.
    TicketAccess,
    /// The requester must be an approver of a pending approval step on the ticket.
    Approver,
}

/// Supported unified in-app and outbound email notification event types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotificationType {
    /// A new ticket was created.
    TicketCreated,
    /// A ticket was assigned directly to the recipient user.
    TicketAssigned,
    /// A ticket was assigned to a group the recipient belongs to.
    TicketGroupAssigned,
    /// A ticket's workflow status changed.
    TicketStatusChanged,
    /// A public comment was added to a ticket.
    PublicCommentAdded,
    /// An internal workbench-only note was added to a ticket.
    InternalCommentAdded,
    /// A ticket's priority was escalated to a more urgent level.
    PriorityEscalated,
    /// The recipient is asked to approve or reject an approval step.
    ApprovalRequested,
    /// An approval step of a ticket was approved or rejected.
    ApprovalDecided,
    /// An automation rule sent a message about a ticket.
    AutomationAlert,
}

impl NotificationType {
    /// Parse a snake_case notification type string into [`NotificationType`].
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw {
            "ticket_created" => Ok(Self::TicketCreated),
            "ticket_assigned" => Ok(Self::TicketAssigned),
            "ticket_group_assigned" => Ok(Self::TicketGroupAssigned),
            "ticket_status_changed" => Ok(Self::TicketStatusChanged),
            "public_comment_added" => Ok(Self::PublicCommentAdded),
            "internal_comment_added" => Ok(Self::InternalCommentAdded),
            "priority_escalated" => Ok(Self::PriorityEscalated),
            "approval_requested" => Ok(Self::ApprovalRequested),
            "approval_decided" => Ok(Self::ApprovalDecided),
            "automation_alert" => Ok(Self::AutomationAlert),
            other => Err(ApiError::Validation(format!(
                "invalid notification_type '{other}'"
            ))),
        }
    }

    /// Return the snake_case wire and database representation of this notification type.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::TicketCreated => "ticket_created",
            Self::TicketAssigned => "ticket_assigned",
            Self::TicketGroupAssigned => "ticket_group_assigned",
            Self::TicketStatusChanged => "ticket_status_changed",
            Self::PublicCommentAdded => "public_comment_added",
            Self::InternalCommentAdded => "internal_comment_added",
            Self::PriorityEscalated => "priority_escalated",
            Self::ApprovalRequested => "approval_requested",
            Self::ApprovalDecided => "approval_decided",
            Self::AutomationAlert => "automation_alert",
        }
    }

    /// Return what a [`Role::Requester`] needs to receive this notification, or `None` if it is
    /// restricted to workbench roles.
    pub const fn requester_requirement(self) -> Option<RequesterRequirement> {
        match self {
            Self::TicketCreated | Self::TicketStatusChanged | Self::PublicCommentAdded => {
                Some(RequesterRequirement::TicketAccess)
            }
            Self::ApprovalRequested => Some(RequesterRequirement::Approver),
            Self::TicketAssigned
            | Self::TicketGroupAssigned
            | Self::InternalCommentAdded
            | Self::PriorityEscalated
            | Self::ApprovalDecided
            | Self::AutomationAlert => None,
        }
    }

    /// Return the notification event types allowed for `role` in canonical order.
    pub fn allowed_for_role(role: Role) -> impl Iterator<Item = NotificationType> {
        ALL_NOTIFICATION_TYPES
            .into_iter()
            .filter(move |kind| kind.is_allowed_for_role(role))
    }

    /// Return whether `self` is permitted to be delivered to a user with `role`.
    pub const fn is_allowed_for_role(self, role: Role) -> bool {
        match role {
            Role::SuperAdmin => false,
            Role::Requester => self.requester_requirement().is_some(),
            Role::Operator | Role::Admin => true,
        }
    }
}

/// Return the web app path at which a user with `role` opens a ticket.
pub(crate) fn ticket_path(role: Role, ticket_id: Uuid) -> String {
    let workspace = if role.is_workbench_role() {
        "ops"
    } else {
        "portal"
    };
    format!("/{workspace}/tickets/{ticket_id}")
}

/// Return the web app path a notification leads to for a recipient with `role`.
pub(crate) fn notification_path(kind: NotificationType, role: Role, ticket_id: Uuid) -> String {
    if !role.is_workbench_role()
        && kind.requester_requirement() == Some(RequesterRequirement::Approver)
    {
        // Approvers may not be able to open the ticket itself.
        "/portal/approvals".to_string()
    } else {
        ticket_path(role, ticket_id)
    }
}

/// Serialized notification record returned by the notifications REST API.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NotificationRecord {
    /// Unique identifier of the notification.
    pub id: Uuid,
    /// Identifier of the ticket associated with this notification.
    pub ticket_id: Uuid,
    /// Web app path the notification leads to for the recipient's role.
    pub path: String,
    /// Identifier of the user who triggered the notification, if any.
    pub actor_id: Option<Uuid>,
    /// Event category describing why this notification was emitted.
    pub notification_type: NotificationType,
    /// Short human-readable summary shown as the notification heading.
    pub title: String,
    /// Optional secondary detail line (truncated to 200 Unicode scalar values plus ellipsis).
    pub body: Option<String>,
    /// Structured metadata describing the ticket, group, status, or priority transition.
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

/// Rendered plain-text email content and RFC 5322 threading metadata ready for the delivery outbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RenderedEmailContent {
    /// CR/LF-free email subject prefixed with `[{ticket_key}]`.
    pub subject: String,
    /// Audience-filtered plain-text email body.
    pub body: String,
    /// Unique per-email `Message-ID` header value (`<notif-{outbox_id}@{domain}>`).
    pub message_id: String,
    /// `In-Reply-To` header value referencing the ticket thread root (`None` for `ticket_created`).
    pub in_reply_to: Option<String>,
    /// `References` header values in thread order (always includes `<ticket-{ticket_id}@{domain}>`).
    pub references: Vec<String>,
    /// Optional role-appropriate deep link when `APP_BASE_URL` is configured.
    pub deep_link: Option<String>,
}

/// Input parameters for rendering a single outbound email notification.
pub(crate) struct EmailContentInput<'a> {
    /// Unique identifier of the `notification_outbox` row being enqueued.
    pub outbox_id: Uuid,
    /// Event category being rendered.
    pub kind: NotificationType,
    /// Ticket UUID used in the thread root ID and deep link.
    pub ticket_id: Uuid,
    /// Human-readable ticket key (for example `INQ-12`).
    pub ticket_key: &'a str,
    /// Ticket classification used in the `ticket_created` subject line.
    pub ticket_type: TicketType,
    /// Current ticket title.
    pub ticket_title: &'a str,
    /// Current ticket description (included as excerpt for `ticket_created`).
    pub description: &'a str,
    /// Display name of the user who triggered the event, when available.
    pub actor_display_name: Option<&'a str>,
    /// Recipient role used to enforce audience filtering and deep-link routing.
    pub recipient_role: Role,
    /// Assigned group name (rendered for workbench recipients on `ticket_group_assigned` only).
    pub group_name: Option<&'a str>,
    /// `(from_label, to_label)` status labels for `ticket_status_changed`.
    pub status_change: Option<(&'a str, &'a str)>,
    /// `(from_label, to_label)` priority labels for `priority_escalated` (workbench only).
    pub priority_change: Option<(&'a str, &'a str)>,
    /// Raw comment body excerpt for comment notifications (internal notes are workbench only),
    /// or the summary of an approval event or automation alert. Other types ignore it.
    pub comment_body: Option<&'a str>,
    /// Optional configured `APP_BASE_URL` origin.
    pub app_base_url: Option<&'a str>,
    /// Optional configured `smtp_settings.from_email` used as `Message-ID` domain fallback.
    pub smtp_from_email: Option<&'a str>,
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

/// Strip CR and LF characters so untrusted values cannot inject SMTP headers.
pub(crate) fn sanitize_header_value(raw: &str) -> String {
    raw.chars().filter(|&c| c != '\r' && c != '\n').collect()
}

const fn ticket_type_label(ticket_type: TicketType) -> &'static str {
    match ticket_type {
        TicketType::Incident => "Incident",
        TicketType::ChangeRequest => "Change Request",
        TicketType::Inquiry => "Inquiry",
        TicketType::Problem => "Problem",
        TicketType::Release => "Release",
        TicketType::Request => "Request",
    }
}

pub(crate) fn resolve_message_id_domain(
    app_base_url: Option<&str>,
    smtp_from_email: Option<&str>,
) -> String {
    if let Some(base) = app_base_url.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(uri) = base.parse::<Uri>() {
            if let Some(host) = uri
                .host()
                .map(sanitize_header_value)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && !s.chars().any(char::is_whitespace))
            {
                return host;
            }
        }
    }

    if let Some(from) = smtp_from_email.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((_, domain)) = from.rsplit_once('@') {
            let cleaned: String = sanitize_header_value(domain)
                .chars()
                .filter(|c| !c.is_whitespace() && *c != '<' && *c != '>')
                .collect();
            if !cleaned.is_empty() {
                return cleaned;
            }
        }
    }

    "kinet.local".to_string()
}

/// Build the `(title, body, payload)` tuple for an in-app notification event.
#[allow(clippy::too_many_arguments)]
pub(crate) fn format_notification_content(
    kind: NotificationType,
    ticket_key: &str,
    ticket_type: TicketType,
    ticket_title: &str,
    group: Option<(Uuid, &str)>,
    status_change: Option<(&str, &str, &str, &str)>,
    priority_change: Option<(&str, &str, &str, &str)>,
    comment_body: Option<&str>,
) -> (String, Option<String>, Value) {
    let trimmed_title = ticket_title.trim();
    let truncated_payload_title = truncate_chars(trimmed_title, MAX_BODY_CHARS);
    let mut payload = json!({
        "ticket_key": ticket_key,
        "ticket_type": ticket_type.as_str(),
        "ticket_title": truncated_payload_title,
    });

    let default_body = if trimmed_title.is_empty() {
        None
    } else {
        Some(truncated_payload_title)
    };

    match kind {
        NotificationType::TicketCreated => (format!("{ticket_key} created"), default_body, payload),
        NotificationType::TicketAssigned => (
            format!("{ticket_key} assigned to you"),
            default_body,
            payload,
        ),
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
                (
                    format!("{ticket_key} status changed"),
                    default_body,
                    payload,
                )
            }
        }
        NotificationType::PublicCommentAdded => {
            let body = comment_body
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| truncate_chars(s, MAX_BODY_CHARS))
                .or(default_body);
            (format!("New comment on {ticket_key}"), body, payload)
        }
        NotificationType::InternalCommentAdded => {
            let body = comment_body
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| truncate_chars(s, MAX_BODY_CHARS))
                .or(default_body);
            (format!("New internal note on {ticket_key}"), body, payload)
        }
        NotificationType::ApprovalRequested
        | NotificationType::ApprovalDecided
        | NotificationType::AutomationAlert => {
            let title = match kind {
                NotificationType::ApprovalRequested => {
                    format!("Your approval is requested on {ticket_key}")
                }
                NotificationType::ApprovalDecided => format!("Approval decided on {ticket_key}"),
                _ => format!("Automation alert on {ticket_key}"),
            };
            let body = comment_body
                .map(|s| truncate_chars(s, MAX_BODY_CHARS))
                .or(default_body);
            (title, body, payload)
        }
        NotificationType::PriorityEscalated => {
            if let Some((from_priority, to_priority, from_label, to_label)) = priority_change {
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("from_priority".to_string(), json!(from_priority));
                    obj.insert("to_priority".to_string(), json!(to_priority));
                    obj.insert("from_priority_label".to_string(), json!(from_label));
                    obj.insert("to_priority_label".to_string(), json!(to_label));
                }
                let title = format!("{ticket_key} priority escalated to {to_label}");
                let body = if trimmed_title.is_empty() {
                    Some(format!("{from_label} → {to_label}"))
                } else {
                    let truncated_title = truncate_chars(trimmed_title, MAX_BODY_CHARS);
                    Some(format!("{truncated_title} ({from_label} → {to_label})"))
                };
                (title, body, payload)
            } else {
                (
                    format!("{ticket_key} priority escalated"),
                    default_body,
                    payload,
                )
            }
        }
    }
}

/// Render audience-filtered subject, plain-text body, deep link, and threading headers for email delivery.
pub(crate) fn format_email_content(input: &EmailContentInput<'_>) -> RenderedEmailContent {
    let is_workbench = input.recipient_role.is_workbench_role();
    let clean_key = sanitize_header_value(input.ticket_key.trim());
    let clean_title_full = sanitize_header_value(input.ticket_title).trim().to_string();
    let short_title = truncate_chars(&clean_title_full, MAX_EMAIL_TITLE_CHARS);
    let clean_group = if is_workbench {
        input
            .group_name
            .map(|g| sanitize_header_value(g).trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    let clean_actor = input
        .actor_display_name
        .map(|name| sanitize_header_value(name).trim().to_string())
        .filter(|s| !s.is_empty());
    let by_actor = clean_actor
        .as_deref()
        .map(|name| format!(" by {name}"))
        .unwrap_or_default();

    let title_suffix = if short_title.is_empty() {
        String::new()
    } else {
        format!(": {short_title}")
    };

    let subject_action = match input.kind {
        NotificationType::TicketCreated => {
            format!("New {}", ticket_type_label(input.ticket_type))
        }
        NotificationType::TicketAssigned => "Assigned to you".to_string(),
        NotificationType::TicketGroupAssigned => match clean_group.as_deref() {
            Some(group_name) => format!("Assigned to {group_name}"),
            None => "Assigned to group".to_string(),
        },
        NotificationType::TicketStatusChanged => match input.status_change {
            Some((_, to_label)) => {
                let clean_to = sanitize_header_value(to_label.trim());
                format!("Status changed to {clean_to}")
            }
            None => "Status changed".to_string(),
        },
        NotificationType::PublicCommentAdded => "New comment".to_string(),
        NotificationType::InternalCommentAdded => "New internal note".to_string(),
        NotificationType::ApprovalRequested => "Approval requested".to_string(),
        NotificationType::ApprovalDecided => "Approval decided".to_string(),
        NotificationType::AutomationAlert => "Automation alert".to_string(),
        NotificationType::PriorityEscalated => {
            if is_workbench {
                match input.priority_change {
                    Some((_, to_label)) => {
                        let clean_to = sanitize_header_value(to_label.trim());
                        format!("Priority escalated to {clean_to}")
                    }
                    None => "Priority escalated".to_string(),
                }
            } else {
                "Ticket update".to_string()
            }
        }
    };
    let subject = format!("[{clean_key}] {subject_action}{title_suffix}");

    let summary_title_suffix = if short_title.is_empty() {
        String::new()
    } else {
        format!(": {short_title}")
    };
    let summary_line = match input.kind {
        NotificationType::TicketCreated => {
            format!("{clean_key} was created{by_actor}{summary_title_suffix}")
        }
        NotificationType::TicketAssigned => {
            format!("{clean_key} was assigned to you{by_actor}{summary_title_suffix}")
        }
        NotificationType::TicketGroupAssigned => match clean_group.as_deref() {
            Some(group_name) => {
                format!("{clean_key} was assigned to {group_name}{by_actor}{summary_title_suffix}")
            }
            None => {
                format!("{clean_key} was assigned to a group{by_actor}{summary_title_suffix}")
            }
        },
        NotificationType::TicketStatusChanged => {
            format!("Status changed on {clean_key}{by_actor}{summary_title_suffix}")
        }
        NotificationType::PublicCommentAdded => {
            format!("New comment on {clean_key}{by_actor}{summary_title_suffix}")
        }
        NotificationType::ApprovalRequested => {
            format!("Your approval is requested on {clean_key}{summary_title_suffix}")
        }
        NotificationType::ApprovalDecided => {
            format!("Approval decided on {clean_key}{by_actor}{summary_title_suffix}")
        }
        NotificationType::AutomationAlert => {
            format!("Automation alert on {clean_key}{summary_title_suffix}")
        }
        NotificationType::InternalCommentAdded => {
            if is_workbench {
                format!("New internal note on {clean_key}{by_actor}{summary_title_suffix}")
            } else {
                format!("Update on {clean_key}{summary_title_suffix}")
            }
        }
        NotificationType::PriorityEscalated => {
            if is_workbench {
                format!("Priority escalated on {clean_key}{by_actor}{summary_title_suffix}")
            } else {
                format!("Update on {clean_key}{summary_title_suffix}")
            }
        }
    };

    let mut sections = vec![summary_line];

    match input.kind {
        NotificationType::TicketCreated => {
            let trimmed_desc = input.description.trim();
            if !trimmed_desc.is_empty() {
                sections.push(truncate_chars(trimmed_desc, MAX_EMAIL_DESCRIPTION_CHARS));
            }
        }
        NotificationType::TicketAssigned => {}
        NotificationType::TicketGroupAssigned => {
            if let Some(group_name) = clean_group.as_deref() {
                sections.push(format!("Group: {group_name}"));
            }
        }
        NotificationType::TicketStatusChanged => {
            if let Some((from_label, to_label)) = input.status_change {
                sections.push(format!("Status: {from_label} -> {to_label}"));
            }
        }
        NotificationType::PublicCommentAdded
        | NotificationType::ApprovalRequested
        | NotificationType::ApprovalDecided
        | NotificationType::AutomationAlert => {
            if let Some(comment) = input.comment_body.map(str::trim).filter(|s| !s.is_empty()) {
                sections.push(truncate_chars(comment, MAX_EMAIL_COMMENT_CHARS));
            }
        }
        NotificationType::InternalCommentAdded => {
            if is_workbench {
                let note = input
                    .comment_body
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| truncate_chars(s, MAX_EMAIL_COMMENT_CHARS));
                if let Some(excerpt) = note {
                    sections.push(format!("[Internal Note]\n{excerpt}"));
                } else {
                    sections.push("[Internal Note]".to_string());
                }
            }
        }
        NotificationType::PriorityEscalated => {
            if is_workbench {
                if let Some((from_label, to_label)) = input.priority_change {
                    sections.push(format!("Priority: {from_label} -> {to_label}"));
                }
            }
        }
    }

    let deep_link = input
        .app_base_url
        .map(str::trim)
        .map(|s| s.trim_end_matches('/'))
        .filter(|s| !s.is_empty())
        .map(|base| {
            let path = notification_path(input.kind, input.recipient_role, input.ticket_id);
            format!("{base}{path}")
        });
    if let Some(ref url) = deep_link {
        sections.push(format!("View ticket: {url}"));
    }

    sections.push(EMAIL_FOOTER.to_string());

    let domain = resolve_message_id_domain(input.app_base_url, input.smtp_from_email);
    let thread_root = format!("<ticket-{}@{domain}>", input.ticket_id);
    let message_id = format!("<notif-{}@{domain}>", input.outbox_id);
    let in_reply_to = (input.kind != NotificationType::TicketCreated).then(|| thread_root.clone());
    let references = vec![thread_root];

    RenderedEmailContent {
        subject,
        body: sections.join("\n\n"),
        message_id,
        in_reply_to,
        references,
        deep_link,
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
            None,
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
            None,
            None,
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
            None,
            None,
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
            None,
            None,
        );
        assert_eq!(empty_title_body.as_deref(), Some("New → In Progress"));
    }

    #[test]
    fn truncates_multibyte_unicode_body_and_parses_notification_type() {
        let long_title = "あ".repeat(250);
        let (_, body, payload) = format_notification_content(
            NotificationType::TicketAssigned,
            "INC-99",
            TicketType::Incident,
            &long_title,
            None,
            None,
            None,
            None,
        );

        let expected = format!("{}…", "あ".repeat(200));
        assert_eq!(body.as_deref(), Some(expected.as_str()));
        assert_eq!(body.as_ref().unwrap().chars().count(), 201);
        assert_eq!(payload["ticket_title"].as_str(), Some(expected.as_str()));

        let (_, status_body, _) = format_notification_content(
            NotificationType::TicketStatusChanged,
            "INC-99",
            TicketType::Incident,
            &long_title,
            None,
            Some(("new", "in_progress", "New", "In Progress")),
            None,
            None,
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

    #[test]
    fn role_allowed_notification_types_enforces_portal_boundary() {
        use crate::auth::Role;

        let allowed = |role| NotificationType::allowed_for_role(role).collect::<Vec<_>>();
        assert_eq!(
            allowed(Role::Requester),
            [
                NotificationType::TicketCreated,
                NotificationType::TicketStatusChanged,
                NotificationType::PublicCommentAdded,
                NotificationType::ApprovalRequested,
            ]
        );
        assert!(NotificationType::TicketCreated.is_allowed_for_role(Role::Requester));
        assert!(NotificationType::TicketStatusChanged.is_allowed_for_role(Role::Requester));
        assert!(NotificationType::PublicCommentAdded.is_allowed_for_role(Role::Requester));
        assert!(!NotificationType::TicketAssigned.is_allowed_for_role(Role::Requester));
        assert!(!NotificationType::TicketGroupAssigned.is_allowed_for_role(Role::Requester));
        assert!(!NotificationType::InternalCommentAdded.is_allowed_for_role(Role::Requester));
        assert!(!NotificationType::PriorityEscalated.is_allowed_for_role(Role::Requester));
        assert!(!NotificationType::ApprovalDecided.is_allowed_for_role(Role::Requester));

        let all_types = [
            NotificationType::TicketCreated,
            NotificationType::TicketAssigned,
            NotificationType::TicketGroupAssigned,
            NotificationType::TicketStatusChanged,
            NotificationType::PublicCommentAdded,
            NotificationType::InternalCommentAdded,
            NotificationType::PriorityEscalated,
            NotificationType::ApprovalRequested,
            NotificationType::ApprovalDecided,
            NotificationType::AutomationAlert,
        ];
        assert_eq!(allowed(Role::Operator), all_types);
        assert_eq!(allowed(Role::Admin), all_types);
        assert!(allowed(Role::SuperAdmin).is_empty());
        for kind in all_types {
            assert!(kind.is_allowed_for_role(Role::Operator));
            assert!(kind.is_allowed_for_role(Role::Admin));
            assert_eq!(NotificationType::parse(kind.as_str()).unwrap(), kind);
        }
    }

    #[test]
    fn requester_requirement_separates_ticket_access_from_approver_types() {
        for kind in [
            NotificationType::TicketCreated,
            NotificationType::TicketStatusChanged,
            NotificationType::PublicCommentAdded,
        ] {
            assert_eq!(
                kind.requester_requirement(),
                Some(RequesterRequirement::TicketAccess)
            );
        }
        assert_eq!(
            NotificationType::ApprovalRequested.requester_requirement(),
            Some(RequesterRequirement::Approver)
        );
    }

    #[test]
    fn approval_request_email_links_requesters_to_the_approvals_page() {
        use crate::auth::Role;

        let approval_email = format_email_content(&EmailContentInput {
            outbox_id: Uuid::now_v7(),
            kind: NotificationType::ApprovalRequested,
            ticket_id: Uuid::now_v7(),
            ticket_key: "CHG-10",
            ticket_type: TicketType::ChangeRequest,
            ticket_title: "DB migration",
            description: "",
            actor_display_name: Some("Ops"),
            recipient_role: Role::Requester,
            group_name: None,
            status_change: None,
            priority_change: None,
            comment_body: Some("Security sign-off"),
            app_base_url: Some("https://kinet.example.com"),
            smtp_from_email: None,
        });
        assert_eq!(
            approval_email.deep_link.as_deref(),
            Some("https://kinet.example.com/portal/approvals")
        );
    }

    #[test]
    fn formats_email_subjects_threading_headers_and_sanitizes_crlf_and_multibyte() {
        use crate::auth::Role;

        let ticket_id = Uuid::now_v7();
        let outbox_id = Uuid::now_v7();
        let injected_title = "Outage\r\nBcc: evil@example.com";
        let injected_group = "Platform\r\nBcc: evil@example.com Ops";

        let created = format_email_content(&EmailContentInput {
            outbox_id,
            kind: NotificationType::TicketCreated,
            ticket_id,
            ticket_key: "INQ-12",
            ticket_type: TicketType::Inquiry,
            ticket_title: injected_title,
            description: "Need help with VPN access.",
            actor_display_name: Some("Alice"),
            recipient_role: Role::Requester,
            group_name: None,
            status_change: None,
            priority_change: None,
            comment_body: None,
            app_base_url: Some("https://kinet.example.com:8443"),
            smtp_from_email: Some("noreply@fallback.example"),
        });

        assert!(created.subject.starts_with("[INQ-12] New Inquiry: "));
        assert!(!created.subject.contains('\r'));
        assert!(!created.subject.contains('\n'));
        assert_eq!(
            created.message_id,
            format!("<notif-{outbox_id}@kinet.example.com>")
        );
        assert!(created.in_reply_to.is_none());
        assert_eq!(
            created.references,
            vec![format!("<ticket-{ticket_id}@kinet.example.com>")]
        );
        assert_eq!(
            created.deep_link.as_deref(),
            Some(format!("https://kinet.example.com:8443/portal/tickets/{ticket_id}").as_str())
        );
        assert!(created.body.contains(&format!(
            "View ticket: https://kinet.example.com:8443/portal/tickets/{ticket_id}"
        )));
        assert!(created.body.contains("Need help with VPN access."));
        assert!(created.body.contains(
            "Manage your email notification preferences in your kinet profile settings."
        ));

        let group_assigned = format_email_content(&EmailContentInput {
            outbox_id,
            kind: NotificationType::TicketGroupAssigned,
            ticket_id,
            ticket_key: "INC-7",
            ticket_type: TicketType::Incident,
            ticket_title: injected_title,
            description: "",
            actor_display_name: Some("Bob"),
            recipient_role: Role::Operator,
            group_name: Some(injected_group),
            status_change: None,
            priority_change: None,
            comment_body: None,
            app_base_url: None,
            smtp_from_email: Some("noreply@relay.example.org"),
        });

        assert!(group_assigned.subject.starts_with("[INC-7] Assigned to "));
        assert!(!group_assigned.subject.contains('\r'));
        assert!(!group_assigned.subject.contains('\n'));
        assert_eq!(
            group_assigned.message_id,
            format!("<notif-{outbox_id}@relay.example.org>")
        );
        assert_eq!(
            group_assigned.in_reply_to.as_deref(),
            Some(format!("<ticket-{ticket_id}@relay.example.org>").as_str())
        );
        assert_eq!(
            group_assigned.references,
            vec![format!("<ticket-{ticket_id}@relay.example.org>")]
        );
        assert!(group_assigned.deep_link.is_none());
        assert!(!group_assigned.body.contains("View ticket:"));
        assert!(group_assigned.body.contains("Group: "));

        // 300-char Japanese title truncates cleanly on char boundaries to 120 chars + ellipsis.
        let jp_title = "あ".repeat(300);
        let jp_email = format_email_content(&EmailContentInput {
            outbox_id,
            kind: NotificationType::PriorityEscalated,
            ticket_id,
            ticket_key: "INC-88",
            ticket_type: TicketType::Incident,
            ticket_title: &jp_title,
            description: "",
            actor_display_name: None,
            recipient_role: Role::Admin,
            group_name: None,
            status_change: None,
            priority_change: Some(("Low", "Urgent")),
            comment_body: None,
            app_base_url: Some("https://kinet.example.com"),
            smtp_from_email: None,
        });
        assert_eq!(
            jp_email.subject,
            format!(
                "[INC-88] Priority escalated to Urgent: {}…",
                "あ".repeat(120)
            )
        );
        assert!(jp_email.body.contains(&format!(
            "Priority escalated on INC-88: {}…",
            "あ".repeat(120)
        )));
        assert!(!jp_email.body.contains(&jp_title));
        assert_eq!(
            jp_email.deep_link.as_deref(),
            Some(format!("https://kinet.example.com/ops/tickets/{ticket_id}").as_str())
        );
        assert!(jp_email.body.contains("Priority: Low -> Urgent"));

        // Falls back to kinet.local when neither app_base_url nor smtp_from_email is provided.
        let fallback = format_email_content(&EmailContentInput {
            outbox_id,
            kind: NotificationType::InternalCommentAdded,
            ticket_id,
            ticket_key: "INC-9",
            ticket_type: TicketType::Incident,
            ticket_title: "Follow-up",
            description: "",
            actor_display_name: Some("Ops"),
            recipient_role: Role::Operator,
            group_name: None,
            status_change: None,
            priority_change: None,
            comment_body: Some("Root cause looks like DNS."),
            app_base_url: None,
            smtp_from_email: None,
        });
        assert_eq!(fallback.subject, "[INC-9] New internal note: Follow-up");
        assert_eq!(
            fallback.message_id,
            format!("<notif-{outbox_id}@kinet.local>")
        );
        assert!(fallback.body.contains("[Internal Note]"));
        assert!(fallback.body.contains("Root cause looks like DNS."));
    }

    #[test]
    fn requester_email_body_never_contains_internal_fields_or_group_names() {
        use crate::auth::Role;

        let ticket_id = Uuid::now_v7();
        let outbox_id = Uuid::now_v7();
        let secret_group = "Tier 3 Security Escalation";
        let secret_note = "INTERNAL_ONLY_TOKEN_99";

        for (kind, status_change, comment_body) in [
            (NotificationType::TicketCreated, None, None),
            (
                NotificationType::TicketStatusChanged,
                Some(("New", "In Progress")),
                None,
            ),
            (
                NotificationType::PublicCommentAdded,
                None,
                Some("We are looking into your question."),
            ),
        ] {
            let rendered = format_email_content(&EmailContentInput {
                outbox_id,
                kind,
                ticket_id,
                ticket_key: "INQ-50",
                ticket_type: TicketType::Inquiry,
                ticket_title: "Password reset help",
                description: "Cannot sign in after rotation.",
                actor_display_name: Some("Agent"),
                recipient_role: Role::Requester,
                group_name: Some(secret_group),
                status_change,
                priority_change: Some(("Low", "Urgent")),
                comment_body,
                app_base_url: Some("https://kinet.example.com"),
                smtp_from_email: Some("noreply@kinet.example.com"),
            });

            assert!(!rendered.subject.contains(secret_group));
            assert!(!rendered.body.contains(secret_group));
            assert!(!rendered.body.contains("Group:"));
            assert!(!rendered.body.contains("Priority:"));
            assert!(!rendered.body.contains("Urgent"));
            assert!(!rendered.body.contains("[Internal Note]"));
            assert!(!rendered.body.contains(secret_note));
            assert!(rendered
                .deep_link
                .as_deref()
                .unwrap()
                .contains("/portal/tickets/"));
        }

        // Defense-in-depth: even if a workbench-only kind is accidentally passed with Role::Requester,
        // internal note text, group names, and priority details stay out of the rendered body.
        let internal_defense = format_email_content(&EmailContentInput {
            outbox_id,
            kind: NotificationType::InternalCommentAdded,
            ticket_id,
            ticket_key: "INQ-50",
            ticket_type: TicketType::Inquiry,
            ticket_title: "Password reset help",
            description: "",
            actor_display_name: Some("Agent"),
            recipient_role: Role::Requester,
            group_name: Some(secret_group),
            status_change: None,
            priority_change: Some(("Low", "Urgent")),
            comment_body: Some(secret_note),
            app_base_url: Some("https://kinet.example.com"),
            smtp_from_email: Some("noreply@kinet.example.com"),
        });
        assert!(!internal_defense.body.contains(secret_note));
        assert!(!internal_defense.body.contains("[Internal Note]"));
        assert!(!internal_defense.body.contains(secret_group));
        assert!(!internal_defense.body.contains("Priority:"));
    }
}
