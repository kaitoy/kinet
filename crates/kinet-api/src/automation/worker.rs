//! Applies the rules to queued ticket changes, in the background.
//!
//! Every API instance runs a worker, but only the one that holds the advisory lock works. Each event
//! is one transaction that also removes it from the queue, so it is applied exactly once.
//!
//! Rules react to the changes of other rules. Within one cascade, which is everything that follows
//! from a change by a person or an integration, a rule runs at most once per ticket, updates a linked
//! ticket at most once and only if it has not run on it, and at most [`MAX_DEPTH`] rules run one after
//! another.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::types::Json as SqlJson;
use sqlx::{PgPool, Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use super::idle::run_idle_rules;
use super::routes::AutomationRuleRequest;
use super::rules::{
    all_match, ensure_active_assignee, evaluate, parse_uuid, AutomationAction, AutomationCondition,
    AutomationTrigger, Facts, LinkedComment,
};
use super::{automation_user, set_origin};
use crate::auth::{Role, TenantUser};
use crate::config::Config;
use crate::domain::{CommentVisibility, LinkType, TicketType, MAX_COMMENT_BODY_CHARS};
use crate::error::ApiError;
use crate::notifications::emit::emit_direct_notifications;
use crate::notifications::NotificationType;
use crate::schema::TicketSchemaSnapshot;
use crate::sync::upload::{apply_ops_with_schema, CrudOp};
use crate::tickets::change::{ChangeContext, LockedTicket};
use crate::tickets::write::{comment_op, edit_op};
use crate::tickets::{truncate_audit_diffs, truncate_audit_text};

/// PostgreSQL transaction-level advisory lock key (`0x6b696e65745f6175` = `"kinet_au"`).
pub const AUTOMATION_ADVISORY_LOCK_ID: i64 = 0x6b69_6e65_745f_6175;

const POLL_INTERVAL: Duration = Duration::from_secs(1);
const IDLE_INTERVAL: Duration = Duration::from_secs(300);
/// How often an event is tried when something else than the rules themselves goes wrong.
const MAX_ATTEMPTS: i32 = 5;
const MAX_DEPTH: i32 = 5;
/// Linked tickets that one action changes at most.
const MAX_LINKED_TICKETS: usize = 100;

/// What became of a rule whose conditions matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum AutomationStatus {
    /// The actions were applied.
    Matched,
    /// There was nothing to change, or the rule had run already for the same original change.
    Skipped,
    /// An action was refused, so none was applied.
    Failed,
}

/// Something that a rule did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AppliedAction {
    /// A field got another value.
    SetField {
        /// Name of the field, as in the rule.
        field: String,
        /// Value before.
        before: Value,
        /// Value after.
        after: Value,
    },
    /// A comment was added.
    AddComment {
        /// Who can see it.
        visibility: CommentVisibility,
        /// Its text, which may be shortened.
        body: String,
    },
    /// A linked ticket was changed, or refused to be.
    UpdateLinkedTicket {
        /// The linked ticket.
        ticket_id: Uuid,
        /// Its key.
        ticket_key: String,
        /// Its new status, if that changed.
        status: Option<StatusChange>,
        /// Text of the comment it got, which may be shortened.
        comment: Option<String>,
        /// Why it was not changed at all.
        error: Option<String>,
    },
    /// Users were notified.
    Notify {
        /// Number of users.
        recipients: usize,
        /// What they were told.
        message: String,
    },
}

/// Status of a linked ticket before and after a rule changed it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct StatusChange {
    /// Status before.
    pub before: String,
    /// Status after.
    pub after: String,
}

/// A rule as far as running it is concerned.
#[derive(sqlx::FromRow)]
pub(super) struct Rule {
    pub(super) id: Uuid,
    pub(super) tenant_id: Uuid,
    pub(super) trigger_type: AutomationTrigger,
    pub(super) idle_hours: Option<i32>,
    pub(super) conditions: SqlJson<Vec<AutomationCondition>>,
    pub(super) actions: SqlJson<Vec<AutomationAction>>,
}

impl Rule {
    pub(super) const COLUMNS: &str = "id, tenant_id, trigger_type, idle_hours, conditions, actions";

    /// A valid rule that is only tried out.
    pub(super) fn unsaved(rule: AutomationRuleRequest, tenant_id: Uuid) -> Self {
        Self {
            id: Uuid::now_v7(),
            tenant_id,
            trigger_type: rule.trigger_type,
            idle_hours: rule.idle_hours,
            conditions: SqlJson(rule.conditions),
            actions: SqlJson(rule.actions),
        }
    }
}

/// Comment that set a rule off.
#[derive(sqlx::FromRow)]
pub(super) struct CommentFacts {
    pub(super) visibility: Option<String>,
    pub(super) author_id: Uuid,
    pub(super) author_role: String,
}

/// Who and what rules run with in one transaction.
pub(super) struct Runner<'a> {
    config: &'a Config,
    schema: TicketSchemaSnapshot,
    user: TenantUser,
}

/// Result of looking at a rule.
pub(super) struct Outcome {
    /// Whether each condition matched.
    pub(super) conditions: Vec<bool>,
    /// `None` if the conditions did not match.
    pub(super) status: Option<AutomationStatus>,
    pub(super) applied: Vec<AppliedAction>,
    pub(super) message: Option<String>,
}

#[derive(sqlx::FromRow)]
pub(super) struct TicketRow {
    pub(super) id: Uuid,
    ticket_key: String,
    ticket_type: String,
    status: String,
    priority: String,
    title: String,
    description: String,
    assignee_id: Option<Uuid>,
    assignee_group_id: Option<Uuid>,
    requester_id: Option<Uuid>,
    requester_email: Option<String>,
    details: Value,
    version: i32,
}

impl TicketRow {
    /// Select list over a ticket `t` and the user `u` who requested it, if they have an account.
    pub(super) const COLUMNS: &str =
        "t.id, t.ticket_key, t.ticket_type, t.status, t.priority, t.title, t.description,
         t.assignee_id, t.assignee_group_id, t.requester_id,
         COALESCE(t.requester_email, u.email) AS requester_email, t.details, t.version";

    pub(super) async fn lock(
        tx: &mut Transaction<'_, Postgres>,
        tenant_id: Uuid,
        ticket_id: Uuid,
    ) -> Result<Self, ApiError> {
        sqlx::query_as(&format!(
            "SELECT {}
             FROM tickets t LEFT JOIN users u ON u.id = t.requester_id
             WHERE t.id = $1 AND t.tenant_id = $2
             FOR NO KEY UPDATE OF t",
            Self::COLUMNS
        ))
        .bind(ticket_id)
        .bind(tenant_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(ApiError::NotFound)
    }

    pub(super) fn facts(&self, comment: Option<&CommentFacts>) -> Facts {
        let domain = self.requester_email.as_deref().and_then(|email| {
            let (_, domain) = email.rsplit_once('@')?;
            Some(domain)
        });
        let mut facts: Facts = [
            ("ticket_type", json!(self.ticket_type)),
            ("status", json!(self.status)),
            ("priority", json!(self.priority)),
            ("assignee_id", json!(self.assignee_id)),
            ("assignee_group_id", json!(self.assignee_group_id)),
            ("requester_email_domain", json!(domain)),
            ("title", json!(self.title)),
            ("description", json!(self.description)),
        ]
        .into_iter()
        .map(|(field, value)| (field.to_string(), value))
        .collect();
        for (key, value) in self.details.as_object().into_iter().flatten() {
            facts.insert(format!("details.{key}"), value.clone());
        }
        if let Some(comment) = comment {
            let by_requester =
                comment.author_role == "requester" || self.requester_id == Some(comment.author_id);
            let author = if by_requester { "requester" } else { "staff" };
            facts.insert("comment_author".to_string(), json!(author));
            facts.insert("comment_visibility".to_string(), json!(comment.visibility));
        }
        facts
    }
}

/// What differs between two states of a ticket.
fn field_changes(before: &TicketRow, after: &TicketRow) -> Vec<AppliedAction> {
    let (before, after) = (before.facts(None), after.facts(None));
    let fields: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    fields
        .into_iter()
        .filter_map(|field| {
            let value = |facts: &Facts| facts.get(field).cloned().unwrap_or_default();
            let (before, after) = (value(&before), value(&after));
            (before != after).then(|| AppliedAction::SetField {
                field: field.clone(),
                before: truncate_audit_diffs(&before),
                after: truncate_audit_diffs(&after),
            })
        })
        .collect()
}

/// Fill in the placeholders of a comment or message.
fn render(template: &str, ticket: &TicketRow) -> String {
    // The title last, so that it is not searched for placeholders.
    template
        .replace("{{ticket_key}}", &ticket.ticket_key)
        .replace("{{title}}", &ticket.title)
}

/// Fill in the placeholders of a comment. What they make too long is cut off.
fn render_comment(template: &str, ticket: &TicketRow) -> String {
    let body = render(template, ticket);
    body.chars().take(MAX_COMMENT_BODY_CHARS).collect()
}

/// Whether the domain rules refused a change, and would again.
fn is_refusal(err: &ApiError) -> bool {
    matches!(
        err,
        ApiError::Validation(_)
            | ApiError::BusinessConflict(_)
            | ApiError::Conflict { .. }
            | ApiError::NotFound
            | ApiError::Forbidden
    )
}

impl<'a> Runner<'a> {
    pub(super) async fn new(
        tx: &mut Transaction<'_, Postgres>,
        config: &'a Config,
        tenant_id: Uuid,
    ) -> Result<Self, ApiError> {
        Ok(Self {
            config,
            schema: TicketSchemaSnapshot::load_tx(tx, tenant_id).await?,
            user: TenantUser {
                user_id: automation_user(tx, tenant_id).await?,
                role: Role::Operator,
                tenant_id,
            },
        })
    }

    pub(super) fn schema(&self) -> &TicketSchemaSnapshot {
        &self.schema
    }

    /// Run a rule on a ticket if its conditions match. Either all of its changes stay in `tx` or none.
    ///
    /// `ticket` has to be locked and up to date, its linked tickets [too](Self::lock_linked), and `facts`
    /// are what conditions see of it. Only a rule that [matched](AutomationStatus::Matched) makes them outdated.
    ///
    /// `cascade_id` and `depth` are those of the event; `is_last_try` turns unexpected errors into
    /// a failure of the rule.
    pub(super) async fn run(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        rule: &Rule,
        ticket: &TicketRow,
        facts: &Facts,
        (cascade_id, depth): (Uuid, i32),
        is_last_try: bool,
    ) -> Result<Outcome, ApiError> {
        let conditions = evaluate(&rule.conditions, facts);
        let matched = conditions.iter().all(|matched| *matched);
        let outcome = |status, applied, message| Outcome {
            conditions,
            status,
            applied,
            message,
        };
        let skipped = Some(AutomationStatus::Skipped);
        if !matched {
            return Ok(outcome(None, Vec::new(), None));
        }
        if depth >= MAX_DEPTH {
            let message = format!("stopped after {MAX_DEPTH} rules that set each other off");
            return Ok(outcome(skipped, Vec::new(), Some(message)));
        }
        let has_run: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM automation_executions
                 WHERE cascade_id = $1 AND rule_id = $2 AND ticket_id = $3 AND status = 'matched')",
        )
        .bind(cascade_id)
        .bind(rule.id)
        .bind(ticket.id)
        .fetch_one(&mut **tx)
        .await?;
        if has_run {
            let message = "the rule already ran for the same original change".to_string();
            return Ok(outcome(skipped, Vec::new(), Some(message)));
        }

        let origin =
            json!({ "rule_id": rule.id, "cascade_id": cascade_id, "depth": depth + 1 }).to_string();
        let mut savepoint = sqlx::Acquire::begin(&mut **tx).await?;
        set_origin(&mut savepoint, &origin).await?;
        match self
            .apply(&mut savepoint, rule, cascade_id, ticket, facts)
            .await
        {
            Ok(applied) => {
                // What the transaction does next is not the rule's doing.
                set_origin(&mut savepoint, "").await?;
                savepoint.commit().await?;
                if applied.is_empty() {
                    let message = "there was nothing to change".to_string();
                    return Ok(outcome(skipped, applied, Some(message)));
                }
                let refusal = |action: &AppliedAction| match action {
                    AppliedAction::UpdateLinkedTicket { error, .. } => error.clone(),
                    _ => None,
                };
                if applied.iter().all(|action| refusal(action).is_some()) {
                    let message = applied.first().and_then(refusal);
                    return Ok(outcome(Some(AutomationStatus::Failed), applied, message));
                }
                Ok(outcome(Some(AutomationStatus::Matched), applied, None))
            }
            Err(err) if is_last_try || is_refusal(&err) => {
                savepoint.rollback().await?;
                let message = if is_refusal(&err) {
                    err.to_string()
                } else {
                    tracing::error!(error = ?err, rule_id = %rule.id, "automation rule failed");
                    "internal error".to_string()
                };
                Ok(outcome(
                    Some(AutomationStatus::Failed),
                    Vec::new(),
                    Some(message),
                ))
            }
            Err(err) => Err(err),
        }
    }

    async fn apply(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        rule: &Rule,
        cascade_id: Uuid,
        ticket: &TicketRow,
        facts: &Facts,
    ) -> Result<Vec<AppliedAction>, ApiError> {
        let actions = &rule.actions.0;
        let mut data = Map::new();
        let mut details = Map::new();
        for action in actions {
            let AutomationAction::SetField { field, value } = action else {
                continue;
            };
            if facts.get(field).unwrap_or(&Value::Null) == value {
                continue;
            }
            if let ("assignee_id", Value::String(id)) = (field.as_str(), value) {
                let user_id = parse_uuid(field, id)?;
                ensure_active_assignee(tx, self.user.tenant_id, user_id).await?;
            }
            match field.strip_prefix("details.") {
                Some(key) => details.insert(key.to_string(), value.clone()),
                None => data.insert(field.clone(), value.clone()),
            };
        }
        if !details.is_empty() {
            data.insert("details".to_string(), Value::Object(details));
        }

        let mut ops = Vec::new();
        let mut comments = Vec::new();
        if !data.is_empty() {
            ops.push(edit_op(ticket.id, ticket.version, data));
        }
        for action in actions {
            let AutomationAction::AddComment { visibility, body } = action else {
                continue;
            };
            let body = render_comment(body, ticket);
            ops.push(comment_op(ticket.id, *visibility, &body)?);
            comments.push(AppliedAction::AddComment {
                visibility: *visibility,
                body: truncate_audit_text(&body),
            });
        }
        let mut applied = Vec::new();
        if !ops.is_empty() {
            self.apply_ops(tx, &ops).await?;
            // Not what the rule asked for: an edit can also send the ticket back for approval.
            let after = TicketRow::lock(tx, self.user.tenant_id, ticket.id).await?;
            applied = field_changes(ticket, &after);
            applied.extend(comments);
        }

        for action in actions {
            match action {
                AutomationAction::UpdateLinkedTickets {
                    ticket_types,
                    link_types,
                    status,
                    comment,
                } => {
                    let run = (rule.id, cascade_id);
                    let linked = self
                        .linked_tickets(tx, run, ticket.id, ticket_types, link_types)
                        .await?;
                    for linked_id in linked {
                        applied.extend(
                            self.update_linked(tx, ticket, linked_id, status.as_deref(), comment)
                                .await?,
                        );
                    }
                }
                AutomationAction::Notify {
                    user_ids,
                    group_ids,
                    message,
                } => {
                    let message = render(message, ticket);
                    let recipients = self
                        .notify(tx, ticket.id, user_ids, group_ids, &message)
                        .await?;
                    if recipients > 0 {
                        applied.push(AppliedAction::Notify {
                            recipients,
                            message: truncate_audit_text(&message),
                        });
                    }
                }
                AutomationAction::SetField { .. } | AutomationAction::AddComment { .. } => {}
            }
        }
        Ok(applied)
    }

    async fn apply_ops(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        ops: &[CrudOp],
    ) -> Result<(), ApiError> {
        apply_ops_with_schema(tx, &self.schema, self.config, self.user, None, ops).await?;
        Ok(())
    }

    /// Lock all linked tickets that `rules` may update when they run on a ticket.
    ///
    /// This has to happen before the first of them runs: a change that sends emails locks the tenant's
    /// email quota until the end of the transaction, and whoever saves one of these tickets meanwhile
    /// would wait for the quota while the rules wait for the ticket.
    pub(super) async fn lock_linked(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        rules: &[Rule],
        cascade_id: Uuid,
        ticket_id: Uuid,
    ) -> Result<(), ApiError> {
        let mut linked = BTreeSet::new();
        for rule in rules {
            for action in rule.actions.iter() {
                if let AutomationAction::UpdateLinkedTickets {
                    ticket_types,
                    link_types,
                    ..
                } = action
                {
                    let run = (rule.id, cascade_id);
                    linked.extend(
                        self.linked_tickets(tx, run, ticket_id, ticket_types, link_types)
                            .await?,
                    );
                }
            }
        }
        if linked.is_empty() {
            return Ok(());
        }
        sqlx::query(
            "SELECT 1 FROM tickets WHERE id = ANY($1) AND tenant_id = $2
             ORDER BY id FOR NO KEY UPDATE",
        )
        .bind(linked.into_iter().collect::<Vec<_>>())
        .bind(self.user.tenant_id)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    /// Open tickets that are linked with a ticket in either direction, always in the same order.
    ///
    /// Leaves out those that the rule has run on or updated in the same cascade. Otherwise, each of
    /// 100 tickets that got a comment could send one back.
    async fn linked_tickets(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        (rule_id, cascade_id): (Uuid, Uuid),
        ticket_id: Uuid,
        ticket_types: &[TicketType],
        link_types: &[LinkType],
    ) -> Result<Vec<Uuid>, ApiError> {
        let ticket_types: Vec<&str> = ticket_types.iter().map(TicketType::as_str).collect();
        let link_types: Vec<&str> = link_types.iter().map(LinkType::as_str).collect();
        let linked: Vec<(Uuid, String, String)> = sqlx::query_as(
            "SELECT DISTINCT t.id, t.ticket_type, t.status
             FROM ticket_links l
             JOIN tickets t ON t.id = CASE WHEN l.source_ticket_id = $1
                                           THEN l.target_ticket_id ELSE l.source_ticket_id END
             WHERE (l.source_ticket_id = $1 OR l.target_ticket_id = $1)
               AND l.tenant_id = $2 AND t.tenant_id = $2 AND NOT t.is_archived
               AND (cardinality($3::text[]) = 0 OR t.ticket_type = ANY($3))
               AND (cardinality($4::text[]) = 0 OR l.link_type = ANY($4))
               AND NOT EXISTS (
                   SELECT 1 FROM automation_executions e
                   WHERE e.cascade_id = $5 AND e.rule_id = $6 AND e.status = 'matched'
                     AND (e.ticket_id = t.id
                          OR e.actions_applied @> jsonb_build_array(jsonb_build_object(
                                 'type', 'update_linked_ticket', 'ticket_id', t.id, 'error', NULL))))
             ORDER BY t.id",
        )
        .bind(ticket_id)
        .bind(self.user.tenant_id)
        .bind(ticket_types)
        .bind(link_types)
        .bind(cascade_id)
        .bind(rule_id)
        .fetch_all(&mut **tx)
        .await?;
        let mut open = Vec::new();
        for (id, ticket_type, status) in linked {
            if !self
                .schema
                .is_closed_status(TicketType::parse(&ticket_type)?, &status)
            {
                open.push(id);
            }
        }
        if open.len() > MAX_LINKED_TICKETS {
            tracing::warn!(%ticket_id, linked = open.len(), "too many linked tickets for a rule");
            open.truncate(MAX_LINKED_TICKETS);
        }
        Ok(open)
    }

    /// Change a ticket that is linked with `source`. If it refuses, it stays as it is, and the result
    /// says why. Returns `None` if there is nothing to change.
    async fn update_linked(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        source: &TicketRow,
        linked_id: Uuid,
        status: Option<&str>,
        comment: &Option<LinkedComment>,
    ) -> Result<Option<AppliedAction>, ApiError> {
        let linked = TicketRow::lock(tx, self.user.tenant_id, linked_id).await?;
        let status = status.filter(|status| *status != linked.status);
        let mut ops = Vec::new();
        if let Some(status) = status {
            let data = Map::from_iter([("status".to_string(), json!(status))]);
            ops.push(edit_op(linked_id, linked.version, data));
        }
        let comment = comment
            .as_ref()
            .map(|comment| (comment.visibility, render_comment(&comment.body, source)));
        if let Some((visibility, body)) = &comment {
            ops.push(comment_op(linked_id, *visibility, body)?);
        }
        if ops.is_empty() {
            return Ok(None);
        }

        let mut savepoint = sqlx::Acquire::begin(&mut **tx).await?;
        let (status, comment, error) = match self.apply_ops(&mut savepoint, &ops).await {
            Ok(()) => {
                savepoint.commit().await?;
                let status = status.map(|after| StatusChange {
                    before: linked.status,
                    after: after.to_string(),
                });
                let comment = comment.map(|(_, body)| truncate_audit_text(&body));
                (status, comment, None)
            }
            Err(err) if is_refusal(&err) => {
                savepoint.rollback().await?;
                (None, None, Some(err.to_string()))
            }
            Err(err) => return Err(err),
        };
        Ok(Some(AppliedAction::UpdateLinkedTicket {
            ticket_id: linked_id,
            ticket_key: linked.ticket_key,
            status,
            comment,
            error,
        }))
    }

    /// Send a message about a ticket to users and the members of groups. Returns how many got it.
    async fn notify(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        ticket_id: Uuid,
        user_ids: &[Uuid],
        group_ids: &[Uuid],
        message: &str,
    ) -> Result<usize, ApiError> {
        let recipients: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM users
             WHERE tenant_id = $1 AND is_active AND role IN ('operator', 'admin')
               AND (id = ANY($2) OR id IN (
                   SELECT m.user_id
                   FROM user_group_members m JOIN user_groups g ON g.id = m.group_id
                   WHERE m.group_id = ANY($3) AND g.is_active))
             ORDER BY id",
        )
        .bind(self.user.tenant_id)
        .bind(user_ids)
        .bind(group_ids)
        .fetch_all(&mut **tx)
        .await?;
        let ctx = ChangeContext {
            schema: &self.schema,
            config: self.config,
            tenant_id: self.user.tenant_id,
            actor_id: self.user.user_id,
            request_id: None,
        };
        // As it is after the changes of the rule.
        let ticket = LockedTicket::lock(tx, self.user.tenant_id, ticket_id).await?;
        emit_direct_notifications(
            tx,
            &self.schema,
            &ticket.notification_context(&ctx)?,
            NotificationType::AutomationAlert,
            &recipients,
            message,
        )
        .await
    }
}

#[derive(sqlx::FromRow)]
struct Event {
    id: i64,
    tenant_id: Uuid,
    cascade_id: Uuid,
    depth: i32,
    attempts: i32,
    ticket_id: Uuid,
    action: String,
    #[sqlx(flatten)]
    comment: CommentFacts,
}

/// Apply the rules to all queued changes, including those that the rules make. Returns the number of
/// changes, which is 0 while another instance works on them.
pub async fn process_pending(pool: &PgPool, config: &Config) -> Result<usize, ApiError> {
    let mut processed = 0;
    while process_next(pool, config).await? {
        processed += 1;
    }
    Ok(processed)
}

async fn process_next(pool: &PgPool, config: &Config) -> Result<bool, ApiError> {
    let mut tx = pool.begin().await?;
    let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
        .bind(AUTOMATION_ADVISORY_LOCK_ID)
        .fetch_one(&mut *tx)
        .await?;
    if !acquired {
        return Ok(false);
    }
    // ponytail: one worker and one queue for all tenants, so a bulk change of one delays the others;
    // lock per tenant if that hurts.
    let event: Option<Event> = sqlx::query_as(
        "SELECT e.id, e.tenant_id, e.cascade_id, e.depth, e.attempts, a.ticket_id, a.action,
                a.diffs #>> '{visibility,after}' AS visibility, a.actor_id AS author_id,
                u.role AS author_role
         FROM automation_events e
         JOIN ticket_audit_logs a ON a.id = e.audit_log_id
         JOIN users u ON u.id = a.actor_id
         ORDER BY e.attempts, e.id
         LIMIT 1",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(event) = event else {
        return Ok(false);
    };

    match process(&mut tx, config, &event).await {
        Ok(()) => {
            delete_event(&mut *tx, event.id).await?;
            tx.commit().await?;
            Ok(true)
        }
        Err(err) if event.attempts + 1 >= MAX_ATTEMPTS => {
            tx.rollback().await?;
            tracing::error!(error = ?err, event_id = event.id, "automation event dropped");
            delete_event(pool, event.id).await?;
            Ok(true)
        }
        Err(err) => {
            tx.rollback().await?;
            sqlx::query("UPDATE automation_events SET attempts = attempts + 1 WHERE id = $1")
                .bind(event.id)
                .execute(pool)
                .await?;
            Err(err)
        }
    }
}

async fn delete_event(
    executor: impl sqlx::PgExecutor<'_>,
    event_id: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM automation_events WHERE id = $1")
        .bind(event_id)
        .execute(executor)
        .await?;
    Ok(())
}

async fn process(
    tx: &mut Transaction<'_, Postgres>,
    config: &Config,
    event: &Event,
) -> Result<(), ApiError> {
    let rules: Vec<Rule> = sqlx::query_as(&format!(
        "SELECT {} FROM automation_rules
         WHERE tenant_id = $1 AND enabled AND trigger_type = ANY($2)
         ORDER BY execution_order, id",
        Rule::COLUMNS
    ))
    .bind(event.tenant_id)
    .bind(AutomationTrigger::of_audit_action(&event.action))
    .fetch_all(&mut **tx)
    .await?;
    if rules.is_empty() {
        return Ok(());
    }
    let comment = (event.action == "comment_added").then_some(&event.comment);
    let mut ticket = TicketRow::lock(tx, event.tenant_id, event.ticket_id).await?;
    let mut facts = ticket.facts(comment);
    // The first rule to match sees the ticket as it is now, so without one nothing happens.
    if !rules.iter().any(|rule| all_match(&rule.conditions, &facts)) {
        return Ok(());
    }
    let runner = Runner::new(tx, config, event.tenant_id).await?;
    runner
        .lock_linked(tx, &rules, event.cascade_id, event.ticket_id)
        .await?;
    let is_last_try = event.attempts + 1 >= MAX_ATTEMPTS;
    for rule in rules {
        let outcome = runner
            .run(
                tx,
                &rule,
                &ticket,
                &facts,
                (event.cascade_id, event.depth),
                is_last_try,
            )
            .await?;
        let status = log_outcome(tx, &rule, event.ticket_id, event.cascade_id, outcome).await?;
        if status == Some(AutomationStatus::Matched) {
            ticket = TicketRow::lock(tx, event.tenant_id, event.ticket_id).await?;
            facts = ticket.facts(comment);
        }
    }
    Ok(())
}

/// Store what became of a rule, unless its conditions did not match. Returns its status.
pub(super) async fn log_outcome(
    tx: &mut Transaction<'_, Postgres>,
    rule: &Rule,
    ticket_id: Uuid,
    cascade_id: Uuid,
    outcome: Outcome,
) -> Result<Option<AutomationStatus>, sqlx::Error> {
    let Some(status) = outcome.status else {
        return Ok(None);
    };
    sqlx::query(
        "INSERT INTO automation_executions
             (id, tenant_id, rule_id, ticket_id, trigger_event, cascade_id, status,
              actions_applied, error_message)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(Uuid::now_v7())
    .bind(rule.tenant_id)
    .bind(rule.id)
    .bind(ticket_id)
    .bind(rule.trigger_type.as_str())
    .bind(cascade_id)
    .bind(status)
    .bind(SqlJson(outcome.applied))
    .bind(outcome.message)
    .execute(&mut **tx)
    .await?;
    Ok(Some(status))
}

/// Spawn the background task that applies the rules for as long as the API runs.
pub fn spawn_automation_worker(pool: PgPool, config: Arc<Config>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut next_idle_run = tokio::time::Instant::now();
        loop {
            let mut result = process_pending(&pool, &config).await;
            if result.is_ok() && tokio::time::Instant::now() >= next_idle_run {
                next_idle_run = tokio::time::Instant::now() + IDLE_INTERVAL;
                result = run_idle_rules(&pool, &config).await;
            }
            if let Err(err) = result {
                if pool.is_closed() {
                    return;
                }
                tracing::warn!(error = ?err, "applying automation rules failed");
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    })
}
