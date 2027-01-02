//! Applies the rules to queued ticket changes, in the background.
//!
//! Every API instance runs a worker, but only the one that holds the advisory lock works. Each event
//! is one transaction that also removes it from the queue, so it is applied exactly once.
//!
//! Rules react to the changes of other rules. Within one cascade, which is everything that follows
//! from a change by a person or an integration, a rule runs at most once per ticket, and at most
//! [`MAX_DEPTH`] rules run one after another.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::types::Json as SqlJson;
use sqlx::{PgPool, Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use super::rules::{
    evaluate, texts, AutomationAction, AutomationCondition, AutomationTrigger, Facts,
};
use super::{automation_user, ChangeOrigin};
use crate::auth::{Role, TenantUser};
use crate::config::Config;
use crate::domain::CommentVisibility;
use crate::error::ApiError;
use crate::schema::TicketSchemaSnapshot;
use crate::sync::upload::{apply_ops_with_schema, CrudOp};
use crate::tickets::truncate_audit_diffs;
use crate::tickets::write::put_op;

/// PostgreSQL transaction-level advisory lock key (`0x6b696e65745f6175` = `"kinet_au"`).
pub const AUTOMATION_ADVISORY_LOCK_ID: i64 = 0x6b69_6e65_745f_6175;

const POLL_INTERVAL: Duration = Duration::from_secs(1);
/// How often an event is tried when something else than the rules themselves goes wrong.
const MAX_ATTEMPTS: i32 = 5;
const MAX_DEPTH: i32 = 5;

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
}

/// A rule as far as running it is concerned.
#[derive(sqlx::FromRow)]
pub(super) struct Rule {
    pub(super) id: Uuid,
    pub(super) trigger_type: AutomationTrigger,
    pub(super) conditions: SqlJson<Vec<AutomationCondition>>,
    pub(super) actions: SqlJson<Vec<AutomationAction>>,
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
struct TicketRow {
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
    async fn lock(
        tx: &mut Transaction<'_, Postgres>,
        tenant_id: Uuid,
        ticket_id: Uuid,
    ) -> Result<Self, ApiError> {
        // Not `FOR UPDATE`, which would block comments of others while this waits for their lock on
        // the comment limit.
        sqlx::query_as(
            "SELECT t.ticket_type, t.status, t.priority, t.title, t.description, t.assignee_id,
                    t.assignee_group_id, t.requester_id,
                    COALESCE(t.requester_email, u.email) AS requester_email, t.details, t.version
             FROM tickets t LEFT JOIN users u ON u.id = t.requester_id
             WHERE t.id = $1 AND t.tenant_id = $2
             FOR NO KEY UPDATE OF t",
        )
        .bind(ticket_id)
        .bind(tenant_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(ApiError::NotFound)
    }

    fn details(&self) -> Map<String, Value> {
        self.details.as_object().cloned().unwrap_or_default()
    }

    fn facts(&self, comment: Option<&CommentFacts>) -> Facts {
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
        .map(|(field, value)| (field.to_string(), texts(&value)))
        .collect();
        for (key, value) in self.details() {
            facts.insert(format!("details.{key}"), texts(&value));
        }
        if let Some(comment) = comment {
            let by_requester =
                comment.author_role == "requester" || self.requester_id == Some(comment.author_id);
            let author = if by_requester { "requester" } else { "staff" };
            facts.insert("comment_author".to_string(), vec![author.to_string()]);
            let visibility = comment.visibility.clone().into_iter().collect();
            facts.insert("comment_visibility".to_string(), visibility);
        }
        facts
    }

    fn value(&self, field: &str) -> Value {
        match field {
            "status" => json!(self.status),
            "priority" => json!(self.priority),
            "assignee_id" => json!(self.assignee_id),
            "assignee_group_id" => json!(self.assignee_group_id),
            _ => {
                let key = field.strip_prefix("details.").unwrap_or(field);
                self.details.get(key).cloned().unwrap_or_default()
            }
        }
    }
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
    /// `cascade_id` and `depth` are those of the event; `is_last_try` turns unexpected errors into
    /// a failure of the rule.
    pub(super) async fn run(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        rule: &Rule,
        ticket_id: Uuid,
        comment: Option<&CommentFacts>,
        (cascade_id, depth): (Uuid, i32),
        is_last_try: bool,
    ) -> Result<Outcome, ApiError> {
        let ticket = TicketRow::lock(tx, self.user.tenant_id, ticket_id).await?;
        let conditions = evaluate(&rule.conditions, &ticket.facts(comment));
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
        .bind(ticket_id)
        .fetch_one(&mut **tx)
        .await?;
        if has_run {
            let message = "the rule already ran for the same original change".to_string();
            return Ok(outcome(skipped, Vec::new(), Some(message)));
        }

        let origin = ChangeOrigin {
            rule_id: rule.id,
            cascade_id,
            depth: depth + 1,
        };
        let mut savepoint = sqlx::Acquire::begin(&mut **tx).await?;
        origin.set(&mut savepoint).await?;
        match self
            .apply(&mut savepoint, &rule.actions, ticket_id, &ticket)
            .await
        {
            Ok(applied) => {
                // What the transaction does next is not the rule's doing.
                sqlx::query("SELECT set_config('kinet.automation', '', TRUE)")
                    .execute(&mut *savepoint)
                    .await?;
                savepoint.commit().await?;
                if applied.is_empty() {
                    let message = "the ticket has these values already".to_string();
                    return Ok(outcome(skipped, applied, Some(message)));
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
        actions: &[AutomationAction],
        ticket_id: Uuid,
        ticket: &TicketRow,
    ) -> Result<Vec<AppliedAction>, ApiError> {
        let mut applied = Vec::new();
        let mut data = Map::new();
        let mut details = Map::new();
        for action in actions {
            let AutomationAction::SetField { field, value } = action else {
                continue;
            };
            let before = ticket.value(field);
            if before == *value {
                continue;
            }
            match field.strip_prefix("details.") {
                Some(key) => details.insert(key.to_string(), value.clone()),
                None => data.insert(field.clone(), value.clone()),
            };
            applied.push(AppliedAction::SetField {
                field: field.clone(),
                before: truncate_audit_diffs(&before),
                after: truncate_audit_diffs(value),
            });
        }
        if !details.is_empty() {
            data.insert("details".to_string(), Value::Object(details));
        }

        let mut ops = Vec::new();
        if !data.is_empty() {
            ops.push(CrudOp {
                op: "PATCH".to_string(),
                table: "tickets".to_string(),
                id: ticket_id,
                data: Some(data),
                previous: None,
                expected_version: Some(ticket.version),
            });
        }
        for action in actions {
            let AutomationAction::AddComment { visibility, body } = action else {
                continue;
            };
            let data = json!({ "ticket_id": ticket_id, "visibility": visibility, "body": body });
            ops.push(put_op("ticket_comments", Uuid::now_v7(), &data)?);
            let body = match truncate_audit_diffs(&json!(body)) {
                Value::String(body) => body,
                _ => String::new(),
            };
            applied.push(AppliedAction::AddComment {
                visibility: *visibility,
                body,
            });
        }
        apply_ops_with_schema(tx, &self.schema, self.config, self.user, None, &ops).await?;
        Ok(applied)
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
    let triggers = AutomationTrigger::of_audit_action(&event.action);
    let triggers: Vec<&str> = triggers.iter().map(|trigger| trigger.as_str()).collect();
    let rules: Vec<Rule> = sqlx::query_as(
        "SELECT id, trigger_type, conditions, actions
         FROM automation_rules
         WHERE tenant_id = $1 AND enabled AND trigger_type = ANY($2)
         ORDER BY execution_order, id",
    )
    .bind(event.tenant_id)
    .bind(&triggers)
    .fetch_all(&mut **tx)
    .await?;
    if rules.is_empty() {
        return Ok(());
    }
    let runner = Runner::new(tx, config, event.tenant_id).await?;
    let is_last_try = event.attempts + 1 >= MAX_ATTEMPTS;
    let comment = (event.action == "comment_added").then_some(&event.comment);
    for rule in rules {
        let outcome = runner
            .run(
                tx,
                &rule,
                event.ticket_id,
                comment,
                (event.cascade_id, event.depth),
                is_last_try,
            )
            .await?;
        let Some(status) = outcome.status else {
            continue;
        };
        sqlx::query(
            "INSERT INTO automation_executions
                 (id, tenant_id, rule_id, ticket_id, trigger_event, cascade_id, status,
                  actions_applied, error_message)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(Uuid::now_v7())
        .bind(event.tenant_id)
        .bind(rule.id)
        .bind(event.ticket_id)
        .bind(rule.trigger_type.as_str())
        .bind(event.cascade_id)
        .bind(status)
        .bind(SqlJson(outcome.applied))
        .bind(outcome.message)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Spawn the background task that applies the rules for as long as the API runs.
pub fn spawn_automation_worker(pool: PgPool, config: Arc<Config>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if let Err(err) = process_pending(&pool, &config).await {
                if pool.is_closed() {
                    return;
                }
                tracing::warn!(error = ?err, "applying automation rules failed");
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    })
}
