//! Transactional emission of in-app ticket notifications and role-demotion cleanup.

use std::collections::BTreeMap;

use sqlx::{Postgres, QueryBuilder, Transaction};
use uuid::Uuid;

use crate::domain::TicketType;
use crate::error::ApiError;
use crate::notifications::{format_notification_content, NotificationType};
use crate::schema::TicketSchemaSnapshot;

/// Post-mutation ticket state and actor context for notification emission.
pub(crate) struct TicketNotificationContext<'a> {
    /// Identifier of the mutated ticket.
    pub ticket_id: Uuid,
    /// Human-readable ticket key (for example `INC-42`).
    pub ticket_key: &'a str,
    /// Immutable ticket type used to enforce portal visibility boundaries.
    pub ticket_type: TicketType,
    /// Current ticket title after the mutation.
    pub title: &'a str,
    /// User who performed the mutation (always excluded from receiving notifications).
    pub actor_id: Uuid,
    /// Current direct assignee after the mutation, if any.
    pub current_assignee_id: Option<Uuid>,
    /// Current assignment group after the mutation, if any.
    pub current_assignee_group_id: Option<Uuid>,
    /// Current linked requester account after the mutation, if any.
    pub current_requester_id: Option<Uuid>,
}

/// Specific ticket events produced by a single write operation.
pub(crate) struct TicketNotificationChange<'a> {
    /// Newly assigned direct user when `assignee_id` changed to `Some(uid)`.
    pub newly_assigned_user_id: Option<Uuid>,
    /// Newly assigned group when `assignee_group_id` changed to `Some(gid)`.
    pub newly_assigned_group_id: Option<Uuid>,
    /// `(from_status, to_status)` transition when status changed.
    pub status_changed: Option<(&'a str, &'a str)>,
}

/// Emit deduplicated in-app notifications for a ticket mutation inside the caller's transaction.
///
/// Each eligible active recipient (never the actor) receives at most one notification per
/// operation, with precedence `ticket_assigned` > `ticket_group_assigned` > `ticket_status_changed`.
pub(crate) async fn emit_ticket_notifications(
    tx: &mut Transaction<'_, Postgres>,
    schema: &TicketSchemaSnapshot,
    ctx: &TicketNotificationContext<'_>,
    change: &TicketNotificationChange<'_>,
) -> Result<(), ApiError> {
    let status_change = change.status_changed.filter(|(from, to)| from != to);
    if change.newly_assigned_user_id.is_none()
        && change.newly_assigned_group_id.is_none()
        && status_change.is_none()
    {
        return Ok(());
    }

    // Precedence: TicketAssigned > TicketGroupAssigned > TicketStatusChanged.
    let mut recipients: BTreeMap<Uuid, NotificationType> = BTreeMap::new();

    // 1. Direct user assignment (highest precedence).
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

    // 2. Group assignment (second precedence).
    let mut group_info: Option<(Uuid, String)> = None;
    if let Some(group_id) = change.newly_assigned_group_id {
        if let Some(group_name) =
            sqlx::query_scalar::<_, String>("SELECT name FROM user_groups WHERE id = $1")
                .bind(group_id)
                .fetch_optional(&mut **tx)
                .await?
        {
            let member_ids: Vec<Uuid> = sqlx::query_scalar(
                "SELECT u.id
                 FROM user_group_members m
                 JOIN users u ON u.id = m.user_id
                 WHERE m.group_id = $1
                   AND u.is_active = TRUE
                   AND u.role IN ('operator', 'admin')
                   AND u.id <> $2",
            )
            .bind(group_id)
            .bind(ctx.actor_id)
            .fetch_all(&mut **tx)
            .await?;

            for member_id in member_ids {
                recipients
                    .entry(member_id)
                    .or_insert(NotificationType::TicketGroupAssigned);
            }
            group_info = Some((group_id, group_name));
        }
    }

    // 3. Status change (lowest precedence).
    if status_change.is_some() {
        let workbench_ids: Vec<Uuid> = sqlx::query_scalar(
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
               AND u.id <> $1",
        )
        .bind(ctx.actor_id)
        .bind(ctx.current_assignee_id)
        .bind(ctx.current_assignee_group_id)
        .bind(ctx.ticket_id)
        .fetch_all(&mut **tx)
        .await?;

        for uid in workbench_ids {
            recipients
                .entry(uid)
                .or_insert(NotificationType::TicketStatusChanged);
        }

        if ctx.ticket_type.is_portal() {
            let portal_ids: Vec<Uuid> = sqlx::query_scalar(
                "SELECT u.id
                 FROM users u
                 WHERE u.id = $2
                   AND u.is_active = TRUE
                   AND u.role = 'requester'
                   AND u.id <> $1
                 UNION
                 SELECT u.id
                 FROM ticket_watchers w
                 JOIN users u ON lower(trim(u.email)) = w.email
                 WHERE w.ticket_id = $3
                   AND w.role = 'participant'
                   AND u.is_active = TRUE
                   AND u.role = 'requester'
                   AND u.id <> $1",
            )
            .bind(ctx.actor_id)
            .bind(ctx.current_requester_id)
            .bind(ctx.ticket_id)
            .fetch_all(&mut **tx)
            .await?;

            for uid in portal_ids {
                recipients
                    .entry(uid)
                    .or_insert(NotificationType::TicketStatusChanged);
            }
        }
    }

    if recipients.is_empty() {
        return Ok(());
    }

    let assigned_content = recipients
        .values()
        .any(|k| *k == NotificationType::TicketAssigned)
        .then(|| {
            format_notification_content(
                NotificationType::TicketAssigned,
                ctx.ticket_key,
                ctx.ticket_type,
                ctx.title,
                None,
                None,
            )
        });

    let group_assigned_content = recipients
        .values()
        .any(|k| *k == NotificationType::TicketGroupAssigned)
        .then(|| {
            let group_ref = group_info.as_ref().map(|(id, name)| (*id, name.as_str()));
            format_notification_content(
                NotificationType::TicketGroupAssigned,
                ctx.ticket_key,
                ctx.ticket_type,
                ctx.title,
                group_ref,
                None,
            )
        });

    let status_changed_content = status_change
        .filter(|_| {
            recipients
                .values()
                .any(|k| *k == NotificationType::TicketStatusChanged)
        })
        .map(|(from_status, to_status)| {
            let from_label = schema.status_label(ctx.ticket_type, from_status);
            let to_label = schema.status_label(ctx.ticket_type, to_status);
            format_notification_content(
                NotificationType::TicketStatusChanged,
                ctx.ticket_key,
                ctx.ticket_type,
                ctx.title,
                None,
                Some((from_status, to_status, &from_label, &to_label)),
            )
        });

    let mut qb = QueryBuilder::<Postgres>::new(
        "INSERT INTO notifications (id, user_id, ticket_id, actor_id, notification_type, title, body, payload) ",
    );
    qb.push_values(recipients, |mut b, (recipient_id, kind)| {
        let (title, body, payload) = match kind {
            NotificationType::TicketAssigned => assigned_content
                .as_ref()
                .expect("assigned content formatted when recipients contain TicketAssigned"),
            NotificationType::TicketGroupAssigned => group_assigned_content
                .as_ref()
                .expect("group content formatted when recipients contain TicketGroupAssigned"),
            NotificationType::TicketStatusChanged => status_changed_content
                .as_ref()
                .expect("status content formatted when recipients contain TicketStatusChanged"),
        };
        b.push_bind(Uuid::now_v7())
            .push_bind(recipient_id)
            .push_bind(ctx.ticket_id)
            .push_bind(ctx.actor_id)
            .push_bind(kind.as_str())
            .push_bind(title.as_str())
            .push_bind(body.as_deref())
            .push_bind(payload);
    });
    qb.build().execute(&mut **tx).await?;

    Ok(())
}

/// Delete workbench-only and portal-inaccessible notifications when a user loses workbench access.
pub(crate) async fn purge_workbench_notifications_for_demoted_user(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> Result<(), ApiError> {
    let portal_predicate = crate::portal::routes::portal_access_predicate("t", 1);
    let sql = format!(
        "DELETE FROM notifications n
         WHERE n.user_id = $1
           AND (
               n.notification_type IN ('ticket_assigned', 'ticket_group_assigned')
               OR NOT EXISTS (
                   SELECT 1
                   FROM tickets t
                   WHERE t.id = n.ticket_id
                     AND {portal_predicate}
               )
           )"
    );
    sqlx::query(&sql).bind(user_id).execute(&mut **tx).await?;
    Ok(())
}
