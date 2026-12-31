//! Transactional emission of unified in-app and outbound email notifications,
//! plus demotion and deactivation cleanup.

use std::collections::{HashMap, HashSet};

use serde_json::json;
use sqlx::{Postgres, QueryBuilder, Transaction};
use uuid::Uuid;

use crate::auth::{normalize_email, Role};
use crate::config::EmailWorkerConfig;
use crate::domain::{CommentVisibility, TicketType};
use crate::error::ApiError;
use crate::notifications::smtp::SMTP_SETTINGS_SINGLETON_ID;
use crate::notifications::{
    format_email_content, format_notification_content, sanitize_header_value, EmailContentInput,
    NotificationType, RequesterRequirement,
};
use crate::schema::TicketSchemaSnapshot;

/// Post-mutation ticket state, actor, and email-outbox runtime context for notification emission.
pub(crate) struct TicketNotificationContext<'a> {
    /// Identifier of the mutated ticket.
    pub ticket_id: Uuid,
    /// Tenant owning the ticket, its recipients, and the emitted notifications.
    pub tenant_id: Uuid,
    /// Human-readable ticket key (for example `INC-42`).
    pub ticket_key: &'a str,
    /// Immutable ticket type used to enforce portal visibility boundaries.
    pub ticket_type: TicketType,
    /// Current ticket title after the mutation.
    pub title: &'a str,
    /// Current ticket description (used as excerpt in `ticket_created` emails).
    pub description: &'a str,
    /// User who performed the mutation (always excluded from receiving notifications).
    pub actor_id: Uuid,
    /// Current direct assignee after the mutation, if any.
    pub current_assignee_id: Option<Uuid>,
    /// Current assignment group after the mutation, if any.
    pub current_assignee_group_id: Option<Uuid>,
    /// Current linked requester account after the mutation, if any.
    pub current_requester_id: Option<Uuid>,
    /// Optional configured `APP_BASE_URL` origin used for email deep links and `Message-ID` domain.
    pub app_base_url: Option<&'a str>,
    /// Email delivery retry and quota settings applied to newly enqueued `notification_outbox` rows.
    pub email_config: &'a EmailWorkerConfig,
    /// Maximum number of unique recipients notified by this event (prioritizing direct stakeholders).
    pub max_recipients_per_event: usize,
}

/// Ordered, deduplicated recipient list capped at `limit` entries while preserving precedence.
struct RecipientSet {
    entries: Vec<(Uuid, NotificationType)>,
    seen: HashSet<Uuid>,
    limit: usize,
    truncated: bool,
}

impl RecipientSet {
    fn new(limit: usize) -> Self {
        let cap = limit.max(1);
        Self {
            entries: Vec::new(),
            seen: HashSet::new(),
            limit: cap,
            truncated: false,
        }
    }

    fn insert(&mut self, user_id: Uuid, kind: NotificationType) {
        if self.seen.contains(&user_id) {
            return;
        }
        if self.entries.len() >= self.limit {
            self.truncated = true;
            return;
        }
        self.seen.insert(user_id);
        self.entries.push((user_id, kind));
    }

    fn remaining(&self) -> usize {
        self.limit.saturating_sub(self.entries.len())
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Specific ticket events produced by a single write operation.
#[derive(Default)]
pub(crate) struct TicketNotificationChange<'a> {
    /// Whether this mutation newly created the ticket (not an idempotent replay).
    pub ticket_created: bool,
    /// Newly assigned direct user when `assignee_id` changed to `Some(uid)`.
    pub newly_assigned_user_id: Option<Uuid>,
    /// Newly assigned group when `assignee_group_id` changed to `Some(gid)`.
    pub newly_assigned_group_id: Option<Uuid>,
    /// Newly added comment visibility and body excerpt, if any.
    pub comment_added: Option<(CommentVisibility, &'a str)>,
    /// `(from_priority, to_priority)` keys when priority escalated to a lower `display_order`.
    pub priority_escalated: Option<(&'a str, &'a str)>,
    /// `(from_status, to_status)` transition when status changed.
    pub status_changed: Option<(&'a str, &'a str)>,
}

#[derive(Debug, sqlx::FromRow)]
struct SmtpEnqueueSettingsRow {
    enabled: bool,
    host: Option<String>,
    from_email: Option<String>,
}

#[derive(Debug, sqlx::FromRow)]
struct RecipientMetaRow {
    id: Uuid,
    email: String,
    role: String,
}

#[derive(Debug, sqlx::FromRow)]
struct NotificationPrefRow {
    user_id: Uuid,
    notification_type: String,
    email_enabled: bool,
}

/// Notify `user_ids` (never the actor) of an approval event, described by `summary`.
///
/// The caller picks recipients whose role allows `kind`.
pub(crate) async fn emit_approval_notifications(
    tx: &mut Transaction<'_, Postgres>,
    schema: &TicketSchemaSnapshot,
    ctx: &TicketNotificationContext<'_>,
    kind: NotificationType,
    user_ids: &[Uuid],
    summary: &str,
) -> Result<(), ApiError> {
    let mut recipients = RecipientSet::new(ctx.max_recipients_per_event);
    for &user_id in user_ids.iter().filter(|&&id| id != ctx.actor_id) {
        recipients.insert(user_id, kind);
    }
    let change = TicketNotificationChange::default();
    deliver_notifications(tx, schema, ctx, &change, recipients, None, Some(summary)).await
}

/// Emit deduplicated in-app notifications and matching transactional `notification_outbox`
/// (`channel = 'email'`) rows inside the caller's PostgreSQL transaction.
///
/// Each eligible active recipient (never the actor) receives at most one notification and at most
/// one email per operation, chosen by strict precedence:
/// `ticket_assigned` > `ticket_group_assigned` > `ticket_created` >
/// `public_comment_added` / `internal_comment_added` > `priority_escalated` >
/// `ticket_status_changed`.
pub(crate) async fn emit_ticket_notifications(
    tx: &mut Transaction<'_, Postgres>,
    schema: &TicketSchemaSnapshot,
    ctx: &TicketNotificationContext<'_>,
    change: &TicketNotificationChange<'_>,
) -> Result<(), ApiError> {
    let status_change = change.status_changed.filter(|(from, to)| from != to);
    let priority_escalation = change.priority_escalated.filter(|(from, to)| from != to);
    if !change.ticket_created
        && change.newly_assigned_user_id.is_none()
        && change.newly_assigned_group_id.is_none()
        && change.comment_added.is_none()
        && priority_escalation.is_none()
        && status_change.is_none()
    {
        return Ok(());
    }

    let mut recipients = RecipientSet::new(ctx.max_recipients_per_event);
    let mut workbench_subscribers: Option<Vec<Uuid>> = None;
    let mut portal_subscribers: Option<Vec<Uuid>> = None;

    // 1. Direct user assignment (highest precedence; workbench only).
    if let Some(assignee_id) = change.newly_assigned_user_id {
        if assignee_id != ctx.actor_id {
            let eligible: bool = sqlx::query_scalar(
                "SELECT EXISTS (
                     SELECT 1
                     FROM users
                     WHERE id = $1
                       AND is_active = TRUE
                       AND role IN ('operator', 'admin')
                 )",
            )
            .bind(assignee_id)
            .fetch_one(&mut **tx)
            .await?;

            if eligible {
                recipients.insert(assignee_id, NotificationType::TicketAssigned);
            }
        }
    }

    // 2. Group assignment (precedence 2; workbench only).
    let mut group_info: Option<(Uuid, String)> = None;
    if let Some(group_id) = change.newly_assigned_group_id {
        if let Some(group_name) =
            sqlx::query_scalar::<_, String>("SELECT name FROM user_groups WHERE id = $1")
                .bind(group_id)
                .fetch_optional(&mut **tx)
                .await?
        {
            let fetch_limit =
                i64::try_from(recipients.remaining().saturating_add(1)).unwrap_or(i64::MAX);
            let member_ids: Vec<Uuid> = sqlx::query_scalar(
                "SELECT u.id
                 FROM user_group_members m
                 JOIN users u ON u.id = m.user_id
                 WHERE m.group_id = $1
                   AND u.is_active = TRUE
                   AND u.role IN ('operator', 'admin')
                   AND u.id <> $2
                 ORDER BY u.id ASC
                 LIMIT $3",
            )
            .bind(group_id)
            .bind(ctx.actor_id)
            .bind(fetch_limit)
            .fetch_all(&mut **tx)
            .await?;

            for member_id in member_ids {
                recipients.insert(member_id, NotificationType::TicketGroupAssigned);
            }
            group_info = Some((group_id, group_name));
        }
    }

    // 3. Ticket creation (precedence 3). Notify the direct portal requester before broad operator fan-out.
    if change.ticket_created {
        if ctx.ticket_type.is_portal() {
            if let Some(requester_id) = ctx.current_requester_id {
                if requester_id != ctx.actor_id {
                    let eligible: bool = sqlx::query_scalar(
                        "SELECT EXISTS (
                             SELECT 1
                             FROM users
                             WHERE id = $1
                               AND is_active = TRUE
                               AND role = 'requester'
                         )",
                    )
                    .bind(requester_id)
                    .fetch_one(&mut **tx)
                    .await?;
                    if eligible {
                        recipients.insert(requester_id, NotificationType::TicketCreated);
                    }
                }
            }
        }

        if ctx.current_assignee_id.is_none()
            && ctx.current_assignee_group_id.is_none()
            && recipients.remaining() > 0
        {
            let fetch_limit =
                i64::try_from(recipients.remaining().saturating_add(1)).unwrap_or(i64::MAX);
            let operator_ids: Vec<Uuid> = sqlx::query_scalar(
                "SELECT id
                 FROM users
                 WHERE is_active = TRUE
                   AND role IN ('operator', 'admin')
                   AND id <> $1
                   AND tenant_id = $2
                 ORDER BY id ASC
                 LIMIT $3",
            )
            .bind(ctx.actor_id)
            .bind(ctx.tenant_id)
            .bind(fetch_limit)
            .fetch_all(&mut **tx)
            .await?;
            for uid in operator_ids {
                recipients.insert(uid, NotificationType::TicketCreated);
            }
        }
    }

    // 4. Comment added (precedence 4). Internal notes never target portal recipients.
    if let Some((visibility, _)) = change.comment_added {
        let wb_ids =
            fetch_workbench_subscribers_cached(tx, ctx, &mut workbench_subscribers).await?;
        let kind = match visibility {
            CommentVisibility::Public => NotificationType::PublicCommentAdded,
            CommentVisibility::Internal => NotificationType::InternalCommentAdded,
        };
        for &uid in wb_ids {
            recipients.insert(uid, kind);
        }

        if visibility == CommentVisibility::Public && ctx.ticket_type.is_portal() {
            let p_ids = fetch_portal_subscribers_cached(tx, ctx, &mut portal_subscribers).await?;
            for &uid in p_ids {
                recipients.insert(uid, NotificationType::PublicCommentAdded);
            }
        }
    }

    // 5. Priority escalation (precedence 5; workbench only).
    if priority_escalation.is_some() {
        let wb_ids =
            fetch_workbench_subscribers_cached(tx, ctx, &mut workbench_subscribers).await?;
        for &uid in wb_ids {
            recipients.insert(uid, NotificationType::PriorityEscalated);
        }
    }

    // 6. Status change (lowest precedence).
    if status_change.is_some() {
        let wb_ids =
            fetch_workbench_subscribers_cached(tx, ctx, &mut workbench_subscribers).await?;
        for &uid in wb_ids {
            recipients.insert(uid, NotificationType::TicketStatusChanged);
        }

        if ctx.ticket_type.is_portal() {
            let p_ids = fetch_portal_subscribers_cached(tx, ctx, &mut portal_subscribers).await?;
            for &uid in p_ids {
                recipients.insert(uid, NotificationType::TicketStatusChanged);
            }
        }
    }

    let comment_body = change.comment_added.map(|(_, body)| body);
    deliver_notifications(
        tx,
        schema,
        ctx,
        change,
        recipients,
        group_info,
        comment_body,
    )
    .await
}

/// Store the in-app notifications of `recipients` and queue their emails.
///
/// `text` is the comment body, or the summary of an approval event.
async fn deliver_notifications(
    tx: &mut Transaction<'_, Postgres>,
    schema: &TicketSchemaSnapshot,
    ctx: &TicketNotificationContext<'_>,
    change: &TicketNotificationChange<'_>,
    recipients: RecipientSet,
    group_info: Option<(Uuid, String)>,
    text: Option<&str>,
) -> Result<(), ApiError> {
    if recipients.is_empty() {
        return Ok(());
    }
    let status_change = change.status_changed.filter(|(from, to)| from != to);
    let priority_escalation = change.priority_escalated.filter(|(from, to)| from != to);
    if recipients.truncated {
        tracing::warn!(
            ticket_id = %ctx.ticket_id,
            tenant_id = %ctx.tenant_id,
            max_recipients = recipients.limit,
            "notification recipient fan-out reached per-event limit; remaining recipients omitted"
        );
    }

    let status_labels = status_change.map(|(from_status, to_status)| {
        (
            from_status,
            to_status,
            schema.status_label(ctx.ticket_type, from_status),
            schema.status_label(ctx.ticket_type, to_status),
        )
    });
    let priority_labels = priority_escalation.map(|(from_priority, to_priority)| {
        (
            from_priority,
            to_priority,
            schema.priority_label(from_priority),
            schema.priority_label(to_priority),
        )
    });
    let mut formatted_content: HashMap<
        NotificationType,
        (String, Option<String>, serde_json::Value),
    > = HashMap::new();
    for &(_, kind) in &recipients.entries {
        formatted_content.entry(kind).or_insert_with(|| {
            let group_ref = match kind {
                NotificationType::TicketGroupAssigned => {
                    group_info.as_ref().map(|(id, name)| (*id, name.as_str()))
                }
                _ => None,
            };
            let status_ref = match kind {
                NotificationType::TicketStatusChanged => {
                    status_labels.as_ref().map(|(from_k, to_k, from_l, to_l)| {
                        (*from_k, *to_k, from_l.as_str(), to_l.as_str())
                    })
                }
                _ => None,
            };
            let priority_ref = match kind {
                NotificationType::PriorityEscalated => {
                    priority_labels
                        .as_ref()
                        .map(|(from_k, to_k, from_l, to_l)| {
                            (*from_k, *to_k, from_l.as_str(), to_l.as_str())
                        })
                }
                _ => None,
            };
            let comment_ref = match kind {
                NotificationType::PublicCommentAdded
                | NotificationType::InternalCommentAdded
                | NotificationType::ApprovalRequested
                | NotificationType::ApprovalDecided => text,
                _ => None,
            };
            format_notification_content(
                kind,
                ctx.ticket_key,
                ctx.ticket_type,
                ctx.title,
                group_ref,
                status_ref,
                priority_ref,
                comment_ref,
            )
        });
    }

    let notification_entries: Vec<(Uuid, Uuid, NotificationType)> = recipients
        .entries
        .iter()
        .map(|&(recipient_id, kind)| (Uuid::now_v7(), recipient_id, kind))
        .collect();

    let mut notif_qb = QueryBuilder::<Postgres>::new(
        "INSERT INTO notifications (id, user_id, ticket_id, actor_id, notification_type, title, body, payload, tenant_id) ",
    );
    notif_qb.push_values(
        notification_entries.iter(),
        |mut b, &(notification_id, recipient_id, kind)| {
            let (title, body, payload) = formatted_content
                .get(&kind)
                .expect("notification content formatted for every recipient kind");
            b.push_bind(notification_id)
                .push_bind(recipient_id)
                .push_bind(ctx.ticket_id)
                .push_bind(ctx.actor_id)
                .push_bind(kind.as_str())
                .push_bind(title.as_str())
                .push_bind(body.as_deref())
                .push_bind(payload)
                .push_bind(ctx.tenant_id);
        },
    );
    notif_qb.build().execute(&mut **tx).await?;

    let smtp_row: Option<SmtpEnqueueSettingsRow> = sqlx::query_as(
        "SELECT enabled, host, from_email
         FROM smtp_settings
         WHERE id = $1",
    )
    .bind(SMTP_SETTINGS_SINGLETON_ID)
    .fetch_optional(&mut **tx)
    .await?;

    let Some(smtp) = smtp_row else {
        return Ok(());
    };
    let host_present = smtp.host.as_deref().is_some_and(|h| !h.trim().is_empty());
    let from_email = smtp
        .from_email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty());
    if !smtp.enabled || !host_present || from_email.is_none() {
        return Ok(());
    }

    let recipient_ids: Vec<Uuid> = notification_entries
        .iter()
        .map(|(_, uid, _)| *uid)
        .collect();
    let actor_display_name: Option<String> =
        sqlx::query_scalar("SELECT display_name FROM users WHERE id = $1")
            .bind(ctx.actor_id)
            .fetch_optional(&mut **tx)
            .await?;

    let meta_rows: Vec<RecipientMetaRow> = sqlx::query_as(
        "SELECT id, email, role
         FROM users
         WHERE id = ANY($1)
           AND is_active = TRUE
           AND email_verified_at IS NOT NULL",
    )
    .bind(&recipient_ids)
    .fetch_all(&mut **tx)
    .await?;
    let recipient_meta: HashMap<Uuid, (String, Role)> = meta_rows
        .into_iter()
        .filter_map(|row| {
            let role = Role::parse(&row.role).ok()?;
            Some((row.id, (row.email, role)))
        })
        .collect();

    let pref_rows: Vec<NotificationPrefRow> = sqlx::query_as(
        "SELECT user_id, notification_type, email_enabled
         FROM user_notification_preferences
         WHERE user_id = ANY($1)",
    )
    .bind(&recipient_ids)
    .fetch_all(&mut **tx)
    .await?;
    let opted_out: HashSet<(Uuid, String)> = pref_rows
        .into_iter()
        .filter(|row| !row.email_enabled)
        .map(|row| (row.user_id, row.notification_type))
        .collect();

    let clean_ticket_key = sanitize_header_value(ctx.ticket_key.trim());
    let mut outbox_rows = Vec::with_capacity(notification_entries.len());
    for (notification_id, recipient_id, kind) in notification_entries {
        let Some((email, role)) = recipient_meta.get(&recipient_id) else {
            continue;
        };
        let trimmed_email = email.trim();
        if trimmed_email.is_empty() {
            continue;
        }
        // Defense-in-depth audience boundary check before enqueueing any outbound email.
        if !kind.is_allowed_for_role(*role) {
            continue;
        }
        if *role == Role::Requester {
            match kind.requester_requirement() {
                Some(RequesterRequirement::TicketAccess) if !ctx.ticket_type.is_portal() => {
                    continue;
                }
                Some(RequesterRequirement::TicketAccess | RequesterRequirement::Approver) => {}
                None => continue,
            }
        }
        if opted_out.contains(&(recipient_id, kind.as_str().to_string())) {
            continue;
        }

        let outbox_id = Uuid::now_v7();
        let group_name =
            if role.is_workbench_role() && kind == NotificationType::TicketGroupAssigned {
                group_info.as_ref().map(|(_, name)| name.as_str())
            } else {
                None
            };
        let status_label_pair = if kind == NotificationType::TicketStatusChanged {
            status_labels
                .as_ref()
                .map(|(_, _, from_l, to_l)| (from_l.as_str(), to_l.as_str()))
        } else {
            None
        };
        let priority_label_pair =
            if role.is_workbench_role() && kind == NotificationType::PriorityEscalated {
                priority_labels
                    .as_ref()
                    .map(|(_, _, from_l, to_l)| (from_l.as_str(), to_l.as_str()))
            } else {
                None
            };
        let email_comment_body = match kind {
            NotificationType::PublicCommentAdded
            | NotificationType::ApprovalRequested
            | NotificationType::ApprovalDecided => text,
            NotificationType::InternalCommentAdded if role.is_workbench_role() => text,
            _ => None,
        };

        let rendered = format_email_content(&EmailContentInput {
            outbox_id,
            kind,
            ticket_id: ctx.ticket_id,
            ticket_key: ctx.ticket_key,
            ticket_type: ctx.ticket_type,
            ticket_title: ctx.title,
            description: ctx.description,
            actor_display_name: actor_display_name.as_deref(),
            recipient_role: *role,
            group_name,
            status_change: status_label_pair,
            priority_change: priority_label_pair,
            comment_body: email_comment_body,
            app_base_url: ctx.app_base_url,
            smtp_from_email: from_email,
        });

        let mut payload = json!({
            "body": rendered.body,
            "message_id": rendered.message_id,
            "references": rendered.references,
            "ticket_key": clean_ticket_key,
        });
        if let Some(in_reply_to) = rendered.in_reply_to {
            payload["in_reply_to"] = json!(in_reply_to);
        }
        if let Some(deep_link) = rendered.deep_link {
            payload["deep_link"] = json!(deep_link);
        }

        outbox_rows.push((
            outbox_id,
            notification_id,
            recipient_id,
            kind.as_str(),
            trimmed_email.to_string(),
            rendered.subject,
            payload,
        ));
    }

    if !outbox_rows.is_empty() {
        // Serialize outbox quota checks per tenant so parallel writes cannot exceed daily or pending caps.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('outbox_quota:' || $1, 0))")
            .bind(ctx.tenant_id.to_string())
            .execute(&mut **tx)
            .await?;

        let (tenant_daily, tenant_pending): (i64, i64) = sqlx::query_as(
            "SELECT
                 COUNT(*) FILTER (WHERE created_at > NOW() - INTERVAL '24 hours') AS tenant_daily,
                 COUNT(*) FILTER (WHERE status = 'pending') AS tenant_pending
             FROM notification_outbox
             WHERE tenant_id = $1
               AND channel = 'email'",
        )
        .bind(ctx.tenant_id)
        .fetch_one(&mut **tx)
        .await?;

        let tenant_daily_rem = (ctx.email_config.max_per_tenant_per_day - tenant_daily).max(0);
        let tenant_pending_rem = (ctx.email_config.max_pending_per_tenant - tenant_pending).max(0);
        let mut tenant_remaining = tenant_daily_rem.min(tenant_pending_rem);

        if tenant_remaining == 0 {
            tracing::warn!(
                tenant_id = %ctx.tenant_id,
                tenant_daily,
                tenant_pending,
                max_per_tenant_per_day = ctx.email_config.max_per_tenant_per_day,
                max_pending_per_tenant = ctx.email_config.max_pending_per_tenant,
                skipped = outbox_rows.len(),
                "skipping outbound email enqueue because tenant email quota or pending cap is reached"
            );
            return Ok(());
        }

        let unique_recipients: Vec<String> = outbox_rows
            .iter()
            .map(|(_, _, _, _, email, _, _)| normalize_email(email))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        let recipient_counts_rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT lower(trim(recipient)) AS norm_recipient, COUNT(*) AS cnt
             FROM notification_outbox
             WHERE tenant_id = $1
               AND channel = 'email'
               AND lower(trim(recipient)) = ANY($2)
               AND created_at > NOW() - INTERVAL '24 hours'
             GROUP BY lower(trim(recipient))",
        )
        .bind(ctx.tenant_id)
        .bind(&unique_recipients)
        .fetch_all(&mut **tx)
        .await?;
        let mut recipient_daily_counts: HashMap<String, i64> =
            recipient_counts_rows.into_iter().collect();

        let mut allowed_rows = Vec::with_capacity(outbox_rows.len());
        let mut skipped_for_tenant = 0_usize;
        let mut skipped_for_recipient = 0_usize;

        for row in outbox_rows {
            if tenant_remaining <= 0 {
                skipped_for_tenant += 1;
                continue;
            }
            let norm_email = normalize_email(&row.4);
            let count = recipient_daily_counts.entry(norm_email).or_insert(0);
            if *count >= ctx.email_config.max_per_recipient_per_day {
                skipped_for_recipient += 1;
                continue;
            }
            *count += 1;
            tenant_remaining -= 1;
            allowed_rows.push(row);
        }

        if skipped_for_tenant > 0 || skipped_for_recipient > 0 {
            tracing::warn!(
                tenant_id = %ctx.tenant_id,
                skipped_for_tenant,
                skipped_for_recipient,
                max_per_tenant_per_day = ctx.email_config.max_per_tenant_per_day,
                max_per_recipient_per_day = ctx.email_config.max_per_recipient_per_day,
                max_pending_per_tenant = ctx.email_config.max_pending_per_tenant,
                "partially skipped outbound email enqueue due to email quotas"
            );
        }

        if !allowed_rows.is_empty() {
            let mut outbox_qb = QueryBuilder::<Postgres>::new(
                "INSERT INTO notification_outbox (
                     id, channel, notification_id, ticket_id, recipient_user_id,
                     notification_type, recipient, subject, payload, status, attempts, max_attempts,
                     tenant_id
                 ) ",
            );
            outbox_qb.push_values(
                allowed_rows,
                |mut b,
                 (outbox_id, notification_id, recipient_id, kind_str, email, subject, payload)| {
                    b.push_bind(outbox_id)
                        .push_bind("email")
                        .push_bind(notification_id)
                        .push_bind(ctx.ticket_id)
                        .push_bind(recipient_id)
                        .push_bind(kind_str)
                        .push_bind(email)
                        .push_bind(subject)
                        .push_bind(payload)
                        .push_bind("pending")
                        .push_bind(0_i32)
                        .push_bind(ctx.email_config.max_attempts)
                        .push_bind(ctx.tenant_id);
                },
            );
            outbox_qb.build().execute(&mut **tx).await?;
        }
    }

    Ok(())
}

async fn fetch_workbench_subscribers_cached<'a>(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &TicketNotificationContext<'_>,
    cache: &'a mut Option<Vec<Uuid>>,
) -> Result<&'a [Uuid], ApiError> {
    if cache.is_none() {
        let fetch_limit = i64::try_from(ctx.max_recipients_per_event.max(1).saturating_add(1))
            .unwrap_or(i64::MAX);
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT u.id
             FROM users u
             WHERE u.id IN (
                 SELECT $2::uuid WHERE $2::uuid IS NOT NULL
                 UNION
                 SELECT m.user_id
                 FROM user_group_members m
                 WHERE $3::uuid IS NOT NULL AND m.group_id = $3
                 UNION
                 SELECT w.user_id
                 FROM ticket_watchers w
                 WHERE w.ticket_id = $4
                   AND w.role = 'watcher'
                   AND w.user_id IS NOT NULL
             )
               AND u.is_active = TRUE
               AND u.role IN ('operator', 'admin')
               AND u.id <> $1
             ORDER BY
                 CASE
                     WHEN u.id = $2::uuid THEN 0
                     WHEN EXISTS (
                         SELECT 1
                         FROM ticket_watchers w
                         WHERE w.ticket_id = $4
                           AND w.role = 'watcher'
                           AND w.user_id = u.id
                     ) THEN 1
                     ELSE 2
                 END ASC,
                 u.id ASC
             LIMIT $5",
        )
        .bind(ctx.actor_id)
        .bind(ctx.current_assignee_id)
        .bind(ctx.current_assignee_group_id)
        .bind(ctx.ticket_id)
        .bind(fetch_limit)
        .fetch_all(&mut **tx)
        .await?;
        *cache = Some(ids);
    }
    Ok(cache.as_deref().unwrap_or(&[]))
}

async fn fetch_portal_subscribers_cached<'a>(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &TicketNotificationContext<'_>,
    cache: &'a mut Option<Vec<Uuid>>,
) -> Result<&'a [Uuid], ApiError> {
    if cache.is_none() {
        let fetch_limit = i64::try_from(ctx.max_recipients_per_event.max(1).saturating_add(1))
            .unwrap_or(i64::MAX);
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT sub.id
             FROM (
                 SELECT u.id, 0 AS priority
                 FROM users u
                 WHERE u.id = $2
                   AND u.is_active = TRUE
                   AND u.role = 'requester'
                   AND u.id <> $1
                 UNION
                 SELECT u.id, 1 AS priority
                 FROM ticket_watchers w
                 JOIN users u ON u.tenant_id = w.tenant_id AND lower(trim(u.email)) = w.email
                 WHERE w.ticket_id = $3
                   AND w.role = 'participant'
                   AND u.is_active = TRUE
                   AND u.role = 'requester'
                   AND u.id <> $1
             ) sub
             GROUP BY sub.id
             ORDER BY MIN(sub.priority) ASC, sub.id ASC
             LIMIT $4",
        )
        .bind(ctx.actor_id)
        .bind(ctx.current_requester_id)
        .bind(ctx.ticket_id)
        .bind(fetch_limit)
        .fetch_all(&mut **tx)
        .await?;
        *cache = Some(ids);
    }
    Ok(cache.as_deref().unwrap_or(&[]))
}

/// Build the SQL predicate selecting rows a demoted user may no longer retain.
///
/// Both `notifications` and pending `notification_outbox` rows use this exact rule:
/// keep rows tied to a ticket whose type either only requires approver status (`$2`,
/// verified against pending approval steps at send time) or requires portal ticket access
/// (`$3`) and satisfies `portal_predicate`; delete everything else.
fn demoted_user_purge_predicate(alias: &str, portal_predicate: &str) -> String {
    format!(
        "NOT (
             {alias}.ticket_id IS NOT NULL
             AND (
                 {alias}.notification_type = ANY($2)
                 OR (
                     {alias}.notification_type = ANY($3)
                     AND EXISTS (
                         SELECT 1
                         FROM tickets t
                         WHERE t.id = {alias}.ticket_id
                           AND {portal_predicate}
                     )
                 )
             )
         )"
    )
}

/// Delete workbench-only and portal-inaccessible in-app notifications and pending outbox rows
/// when a user loses workbench access.
pub(crate) async fn purge_workbench_notifications_for_demoted_user(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> Result<(), ApiError> {
    let mut approver_types = Vec::new();
    let mut ticket_access_types = Vec::new();
    for &kind in NotificationType::allowed_for_role(Role::Requester) {
        match kind.requester_requirement() {
            Some(RequesterRequirement::Approver) => approver_types.push(kind.as_str()),
            Some(RequesterRequirement::TicketAccess) => ticket_access_types.push(kind.as_str()),
            None => {}
        }
    }

    let portal_predicate = crate::portal::routes::portal_access_predicate("t", 1);

    let notif_predicate = demoted_user_purge_predicate("n", &portal_predicate);
    let notif_sql = format!(
        "DELETE FROM notifications n
         WHERE n.user_id = $1
           AND {notif_predicate}"
    );
    sqlx::query(&notif_sql)
        .bind(user_id)
        .bind(&approver_types)
        .bind(&ticket_access_types)
        .execute(&mut **tx)
        .await?;

    let outbox_predicate = demoted_user_purge_predicate("o", &portal_predicate);
    let outbox_sql = format!(
        "DELETE FROM notification_outbox o
         WHERE o.recipient_user_id = $1
           AND o.status = 'pending'
           AND {outbox_predicate}"
    );
    sqlx::query(&outbox_sql)
        .bind(user_id)
        .bind(&approver_types)
        .bind(&ticket_access_types)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Delete still-pending outbound notification outbox rows for a deactivated user while keeping
/// terminal audit records intact.
pub(crate) async fn purge_pending_outbox_for_deactivated_user(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> Result<(), ApiError> {
    sqlx::query(
        "DELETE FROM notification_outbox
         WHERE recipient_user_id = $1
           AND status = 'pending'",
    )
    .bind(user_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Delete still-pending outbound notification outbox rows when a user's email address is replaced
/// so queued messages are never delivered to the old mailbox.
pub(crate) async fn purge_pending_outbox_for_email_change(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> Result<(), ApiError> {
    sqlx::query(
        "DELETE FROM notification_outbox
         WHERE recipient_user_id = $1
           AND status = 'pending'",
    )
    .bind(user_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
