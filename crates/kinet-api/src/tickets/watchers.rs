//! Ticket watchers (operators following a ticket) and request participants (email addresses a
//! requester shared a portal ticket with), stored together in `ticket_watchers`.

use serde_json::json;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::auth::Role;
use crate::error::ApiError;

/// The target ticket plus the user being added (`None` columns when the user does not exist).
#[derive(Debug, sqlx::FromRow)]
struct WatcherTargetRow {
    is_archived: bool,
    user_role: Option<String>,
    user_is_active: Option<bool>,
}

/// Validate and insert one `watcher` row for `user_id`, logging `watcher_added`.
///
/// The user must be an active operator or admin. Re-adding an existing `(ticket_id, user_id)`
/// pair is a no-op.
pub(crate) async fn add_ticket_watcher(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    ticket_id: Uuid,
    user_id: Uuid,
    actor_id: Uuid,
    request_id: Option<&str>,
) -> Result<(), ApiError> {
    // Lock the ticket so a concurrent archive sweep or reopen cannot change `is_archived`
    // between this read and the insert below.
    let ticket: WatcherTargetRow = sqlx::query_as(
        "SELECT t.is_archived, u.role AS user_role, u.is_active AS user_is_active
         FROM tickets t
         LEFT JOIN users u ON u.id = $2
         WHERE t.id = $1
           AND t.tenant_id = (SELECT tenant_id FROM users WHERE id = $2)
         FOR UPDATE OF t",
    )
    .bind(ticket_id)
    .bind(user_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound)?;

    let (Some(user_role), Some(is_active)) = (ticket.user_role.as_deref(), ticket.user_is_active)
    else {
        return Err(ApiError::Validation(format!(
            "referenced user_id '{user_id}' does not exist"
        )));
    };
    if !is_active {
        return Err(ApiError::Validation(format!(
            "referenced user_id '{user_id}' is inactive"
        )));
    }
    if !Role::parse(user_role)?.is_workbench_role() {
        return Err(ApiError::Validation(
            "watchers must be operators or admins".to_string(),
        ));
    }

    let inserted: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO ticket_watchers (id, ticket_id, user_id, role, is_archived, tenant_id)
         VALUES ($1, $2, $3, 'watcher', $4, (SELECT tenant_id FROM tickets WHERE id = $2))
         ON CONFLICT DO NOTHING
         RETURNING id",
    )
    .bind(id)
    .bind(ticket_id)
    .bind(user_id)
    .bind(ticket.is_archived)
    .fetch_optional(&mut **tx)
    .await?;

    if inserted.is_some() {
        crate::tickets::insert_ticket_audit_log(
            tx,
            ticket_id,
            actor_id,
            "watcher_added",
            &json!({ "user_id": { "before": null, "after": user_id } }),
            request_id,
        )
        .await?;
    }
    Ok(())
}

/// Insert one `participant` row sharing `ticket_id` with the normalized `email`, logging
/// `participant_added`. The caller must hold the ticket's row lock and pass its archive state.
///
/// The address is stored whether or not an account uses it, so callers learn nothing about
/// other users. Returns the participant's row ID; re-adding an address returns the existing one.
pub(crate) async fn add_ticket_participant(
    tx: &mut Transaction<'_, Postgres>,
    ticket_id: Uuid,
    ticket_is_archived: bool,
    email: &str,
    actor_id: Uuid,
    request_id: Option<&str>,
) -> Result<Uuid, ApiError> {
    let inserted: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO ticket_watchers (id, ticket_id, email, role, is_archived, tenant_id)
         VALUES ($1, $2, $3, 'participant', $4, (SELECT tenant_id FROM tickets WHERE id = $2))
         ON CONFLICT DO NOTHING
         RETURNING id",
    )
    .bind(Uuid::now_v7())
    .bind(ticket_id)
    .bind(email)
    .bind(ticket_is_archived)
    .fetch_optional(&mut **tx)
    .await?;

    let Some(id) = inserted else {
        return Ok(sqlx::query_scalar(
            "SELECT id FROM ticket_watchers WHERE ticket_id = $1 AND email = $2",
        )
        .bind(ticket_id)
        .bind(email)
        .fetch_one(&mut **tx)
        .await?);
    };
    crate::tickets::insert_ticket_audit_log(
        tx,
        ticket_id,
        actor_id,
        "participant_added",
        &json!({ "email": { "before": null, "after": email } }),
        request_id,
    )
    .await?;
    Ok(id)
}

/// Delete one `ticket_watchers` row by ID, logging `watcher_removed` (with the user ID) or
/// `participant_removed` (with the email). Deleting a missing row is a no-op.
pub(crate) async fn delete_ticket_watcher(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    actor_id: Uuid,
    request_id: Option<&str>,
) -> Result<(), ApiError> {
    let row: Option<(Uuid, Option<Uuid>, Option<String>, String)> = sqlx::query_as(
        "DELETE FROM ticket_watchers WHERE id = $1 RETURNING ticket_id, user_id, email, role",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;

    if let Some((ticket_id, user_id, email, role)) = row {
        let changes = match email {
            Some(email) => json!({ "email": { "before": email, "after": null } }),
            None => json!({ "user_id": { "before": user_id, "after": null } }),
        };
        crate::tickets::insert_ticket_audit_log(
            tx,
            ticket_id,
            actor_id,
            &format!("{role}_removed"),
            &changes,
            request_id,
        )
        .await?;
    }
    Ok(())
}
