//! The one place that moves a ticket to another status.
//!
//! Only creating a ticket and synced edits (`sync/upload.rs`), which merge many columns in one
//! update, write the status themselves.

use serde_json::json;
use sqlx::{Postgres, Transaction};

use super::change::{ChangeContext, LockedTicket};
use super::{insert_ticket_audit_log, unarchive_ticket_relations};
use crate::approvals::{after_status_write, plan_move, PatchPlan};
use crate::domain::CommentVisibility;
use crate::error::ApiError;
use crate::notifications::emit::{emit_ticket_notifications, TicketNotificationChange};

/// Move a ticket to the planned status, log and notify about it, and update its approval steps.
///
/// `ticket` is the row as it is before the move. `plan` tells that approvals allow the move, see [`PatchPlan`]. A closed ticket that moves to an open status is
/// reopened, which also restores it from the archive. A comment stored along with the move goes in
/// `comment_added`, so that both share one notification.
pub(crate) async fn transition_status(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ChangeContext<'_>,
    ticket: &LockedTicket,
    plan: &PatchPlan,
    comment_added: Option<(CommentVisibility, &str)>,
) -> Result<(), ApiError> {
    let ticket_type = ticket.ticket_type()?;
    let target = plan.status();
    let closes = ctx.schema.is_closed_status(ticket_type, target);
    let reopens = !closes && ctx.schema.is_closed_status(ticket_type, &ticket.status);
    sqlx::query(
        "UPDATE tickets
         SET status = $2,
             closed_at = CASE WHEN $3 THEN NOW() END,
             is_archived = is_archived AND NOT $4,
             version = version + 1,
             updated_at = NOW()
         WHERE id = $1",
    )
    .bind(ticket.id)
    .bind(target)
    .bind(closes)
    .bind(reopens)
    .execute(&mut **tx)
    .await?;

    let mut diffs = json!({ "status": { "before": ticket.status, "after": target } });
    if reopens {
        unarchive_ticket_relations(tx, ticket.id).await?;
        if ticket.is_archived {
            diffs["is_archived"] = json!({ "before": true, "after": false });
        }
    }
    insert_ticket_audit_log(
        tx,
        ticket.id,
        ctx.actor_id,
        if reopens {
            "reopened"
        } else {
            "status_changed"
        },
        &diffs,
        ctx.request_id,
    )
    .await?;
    emit_ticket_notifications(
        tx,
        ctx.schema,
        &ticket.notification_context(ctx)?,
        &TicketNotificationChange {
            comment_added,
            status_changed: Some((&ticket.status, target)),
            ..Default::default()
        },
    )
    .await?;
    after_status_write(tx, ctx, ticket.id, ticket_type, true, plan.effects()).await
}

/// What became of a move by [`try_transition`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Transition {
    /// The ticket has the new status.
    Moved,
    /// It had that status already.
    Unchanged,
    /// The status does not exist or was deactivated, with the message that says so.
    Unavailable(String),
    /// Approvals forbid the move for now.
    NeedsApproval,
}

/// Move a ticket to `target` if possible, for moves that follow from something else, which stands
/// even when they are not. Nothing is stored or announced unless the ticket [`Transition::Moved`].
///
/// `ticket` and `comment_added` are those of [`transition_status`].
pub(crate) async fn try_transition(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ChangeContext<'_>,
    ticket: &LockedTicket,
    target: &str,
    comment_added: Option<(CommentVisibility, &str)>,
) -> Result<Transition, ApiError> {
    if ticket.status == target {
        return Ok(Transition::Unchanged);
    }
    if let Err(err) = ctx
        .schema
        .validate_status(ticket.ticket_type()?, target, None)
    {
        return Ok(Transition::Unavailable(err.to_string()));
    }
    let Some(plan) = plan_move(tx, ctx, ticket, target).await? else {
        return Ok(Transition::NeedsApproval);
    };
    transition_status(tx, ctx, ticket, &plan, comment_added).await?;
    Ok(Transition::Moved)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_files(&path, files);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
    }

    /// Whether the source has an `UPDATE tickets` statement that sets `status`.
    fn writes_ticket_status(source: &str) -> bool {
        let source = source.split_whitespace().collect::<Vec<_>>().join(" ");
        source.split("UPDATE tickets ").skip(1).any(|statement| {
            let assignments = statement.split(" WHERE ").next().unwrap_or_default();
            assignments.contains(" status = ") || assignments.contains("\"status = ")
        })
    }

    #[test]
    fn only_transitions_and_synced_edits_write_the_status() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        let mut writers: Vec<String> = files
            .iter()
            .filter(|path| writes_ticket_status(&std::fs::read_to_string(path).unwrap()))
            .map(|path| {
                let path = path.strip_prefix(&src).unwrap();
                path.to_string_lossy().replace('\\', "/")
            })
            .collect();
        writers.sort();
        assert_eq!(
            writers,
            ["sync/upload.rs", "tickets/status.rs"],
            "call `transition_status` instead, so that approvals cannot be bypassed"
        );
    }
}
