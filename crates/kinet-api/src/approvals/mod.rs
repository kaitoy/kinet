//! Multi-step approvals of Change Requests and Requests.
//!
//! An active policy whose criteria match a ticket attaches one approval step when the ticket
//! enters the policy's trigger status. Until the step passes, the ticket cannot enter the gated
//! statuses. Status changes therefore go through [`transition_status`], with a [`PatchPlan`] that
//! says whether approvals allow them. Creating a ticket and synced edits write the status
//! themselves, so they must do both halves:
//!
//! 1. [`gate_error`] or [`plan_patch`] before the write, to reject or redirect the status;
//! 2. [`after_status_write`] after it, to attach, restart, or cancel steps.
//!
//! Callers hold the ticket's row lock, which also serializes decisions on its steps.

pub mod policies;
pub mod routes;

use chrono::Utc;
use serde_json::{json, Map, Value};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use self::routes::ApprovalVote;
use crate::config::Config;
use crate::domain::TicketType;
use crate::error::ApiError;
use crate::notifications::emit::{emit_approval_notifications, TicketNotificationContext};
use crate::notifications::NotificationType;
use crate::schema::TicketSchemaSnapshot;
use crate::tickets::insert_ticket_audit_log;
use crate::tickets::status::transition_status;
use crate::AppState;

/// Build the router for approval policies, ticket approval steps, and decisions.
pub fn router() -> axum::Router<AppState> {
    policies::router().merge(routes::router())
}

/// Who changes a ticket, and the settings the change needs.
#[derive(Clone, Copy)]
pub(crate) struct ApprovalContext<'a> {
    pub schema: &'a TicketSchemaSnapshot,
    pub config: &'a Config,
    pub tenant_id: Uuid,
    pub actor_id: Uuid,
    pub request_id: Option<&'a str>,
}

/// Locked ticket row, with the columns that approvals and status changes depend on.
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct ApprovalTicket {
    pub(crate) id: Uuid,
    tenant_id: Uuid,
    ticket_key: String,
    ticket_type: String,
    title: String,
    description: String,
    pub(crate) status: String,
    details: Value,
    assignee_id: Option<Uuid>,
    assignee_group_id: Option<Uuid>,
    requester_id: Option<Uuid>,
    pub(crate) is_archived: bool,
}

impl ApprovalTicket {
    /// Load a ticket of the tenant and lock its row.
    pub(crate) async fn lock(
        tx: &mut Transaction<'_, Postgres>,
        tenant_id: Uuid,
        ticket_id: Uuid,
    ) -> Result<Self, ApiError> {
        sqlx::query_as(
            "SELECT id, tenant_id, ticket_key, ticket_type, title, description, status, details,
                    assignee_id, assignee_group_id, requester_id, is_archived
             FROM tickets
             WHERE id = $1 AND tenant_id = $2
             FOR UPDATE",
        )
        .bind(ticket_id)
        .bind(tenant_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(ApiError::NotFound)
    }

    pub(crate) fn ticket_type(&self) -> Result<TicketType, ApiError> {
        Ok(TicketType::parse(&self.ticket_type)?)
    }

    pub(crate) fn details(&self) -> Map<String, Value> {
        self.details.as_object().cloned().unwrap_or_default()
    }

    pub(crate) fn notification_context<'a>(
        &'a self,
        ctx: &ApprovalContext<'a>,
    ) -> Result<TicketNotificationContext<'a>, ApiError> {
        Ok(TicketNotificationContext {
            ticket_id: self.id,
            tenant_id: self.tenant_id,
            ticket_key: &self.ticket_key,
            ticket_type: self.ticket_type()?,
            title: &self.title,
            description: &self.description,
            actor_id: ctx.actor_id,
            current_assignee_id: self.assignee_id,
            current_assignee_group_id: self.assignee_group_id,
            current_requester_id: self.requester_id,
            app_base_url: ctx.config.app_base_url.as_deref(),
            email_config: &ctx.config.email_worker,
            max_recipients_per_event: ctx.config.notification_max_recipients_per_event,
        })
    }
}

/// A step that has not been cancelled.
#[derive(Debug, Clone, sqlx::FromRow)]
struct LiveStep {
    id: Uuid,
    policy_id: Option<Uuid>,
    from_policy: bool,
    step_order: i32,
    title: String,
    trigger_status: String,
    gated_statuses: Vec<String>,
    on_approved_status: Option<String>,
    on_rejected_status: Option<String>,
    quorum_mode: String,
    required_count: i32,
    status: String,
    requested_by: Uuid,
    is_stale: bool,
    has_approval: bool,
    has_decision: bool,
}

impl LiveStep {
    fn passed(&self) -> bool {
        matches!(self.status.as_str(), "approved" | "overridden")
    }

    fn pending(&self) -> bool {
        self.status == "pending"
    }
}

#[derive(Debug, sqlx::FromRow)]
struct PolicyRule {
    id: Uuid,
    name: String,
    criteria: Value,
    trigger_status: String,
    gated_statuses: Vec<String>,
    on_approved_status: Option<String>,
    on_rejected_status: Option<String>,
    quorum_mode: String,
    required_count: i32,
    step_order: i32,
}

impl PolicyRule {
    fn as_step(&self) -> NewStep<'_> {
        NewStep {
            policy_id: Some(self.id),
            step_order: self.step_order,
            title: &self.name,
            trigger_status: &self.trigger_status,
            gated_statuses: &self.gated_statuses,
            on_approved_status: self.on_approved_status.as_deref(),
            on_rejected_status: self.on_rejected_status.as_deref(),
            quorum_mode: &self.quorum_mode,
            required_count: self.required_count,
        }
    }
}

/// Rules of a step about to be attached.
struct NewStep<'a> {
    policy_id: Option<Uuid>,
    step_order: i32,
    title: &'a str,
    trigger_status: &'a str,
    gated_statuses: &'a [String],
    on_approved_status: Option<&'a str>,
    on_rejected_status: Option<&'a str>,
    quorum_mode: &'a str,
    /// Used by `min_count` only.
    required_count: i32,
}

/// Whether tickets of this type can have approvals.
pub(crate) const fn supports_approvals(ticket_type: TicketType) -> bool {
    matches!(ticket_type, TicketType::ChangeRequest | TicketType::Request)
}

fn is_emergency_change(ticket_type: TicketType, details: &Map<String, Value>) -> bool {
    ticket_type == TicketType::ChangeRequest
        && details.get("change_type").and_then(Value::as_str) == Some("emergency")
}

/// Compare free text loosely, so `Access ` cannot dodge a policy for `access`.
fn criteria_match(criteria: &Value, details: &Map<String, Value>) -> bool {
    fn text(value: &Value) -> String {
        match value {
            Value::String(s) => s.trim().to_lowercase(),
            other => other.to_string(),
        }
    }
    criteria.as_object().is_some_and(|criteria| {
        criteria.iter().all(|(key, expected)| {
            let expected = text(expected);
            match details.get(key) {
                Some(Value::Array(items)) => items.iter().any(|item| text(item) == expected),
                Some(actual) => text(actual) == expected,
                None => false,
            }
        })
    })
}

/// Number of approvals a step with `approvers` approvers needs.
fn required_approvals(quorum_mode: &str, min_count: i32, approvers: usize) -> i32 {
    match quorum_mode {
        "any" => 1,
        "all" => i32::try_from(approvers).unwrap_or(i32::MAX).max(1),
        _ => min_count.max(1),
    }
}

/// Outcome of the votes: the quorum is reached, can no longer be reached, or is still open.
///
/// Only a rejection can fail a step. One with too few approvers stays pending until an admin
/// changes them.
fn quorum_outcome(
    required: i64,
    approved: i64,
    rejected: i64,
    pending: i64,
) -> Option<&'static str> {
    if approved >= required {
        Some("approved")
    } else if rejected > 0 && approved + pending < required {
        Some("rejected")
    } else {
        None
    }
}

/// Order of the pending steps whose turn it is.
///
/// `ACTIONABLE` in `routes.rs` and the workbench's SQLite queries express the same rule.
fn current_order(steps: &[LiveStep]) -> Option<i32> {
    steps
        .iter()
        .filter(|s| s.pending())
        .map(|s| s.step_order)
        .min()
}

/// Follow the gates back from `status` to the first trigger status that none of them holds, or
/// return `None` when `status` itself is free. `gates` are pairs of gated and trigger statuses.
fn earliest_trigger<'a>(gates: &[(&[String], &'a str)], status: &str) -> Option<&'a str> {
    let mut target = None;
    // Bounded, because two policies may gate each other's trigger status.
    for _ in gates {
        let current = target.unwrap_or(status);
        let Some((_, trigger)) = gates
            .iter()
            .find(|(gated, _)| gated.iter().any(|s| s == current))
        else {
            break;
        };
        target = Some(*trigger);
    }
    target
}

async fn live_steps(
    tx: &mut Transaction<'_, Postgres>,
    ticket_id: Uuid,
) -> Result<Vec<LiveStep>, ApiError> {
    Ok(sqlx::query_as(
        "SELECT a.id, a.policy_id, a.from_policy, a.step_order, a.title, a.trigger_status,
                a.gated_statuses, a.on_approved_status, a.on_rejected_status, a.quorum_mode,
                a.required_count, a.status, a.requested_by, a.is_stale,
                EXISTS (SELECT 1 FROM ticket_approval_decisions d
                        WHERE d.approval_id = a.id AND d.decision = 'approved') AS has_approval,
                EXISTS (SELECT 1 FROM ticket_approval_decisions d
                        WHERE d.approval_id = a.id AND d.decision <> 'pending') AS has_decision
         FROM ticket_approvals a
         WHERE a.ticket_id = $1 AND a.status <> 'cancelled'
         ORDER BY a.step_order, a.id",
    )
    .bind(ticket_id)
    .fetch_all(&mut **tx)
    .await?)
}

async fn matching_policies(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
    ticket_type: TicketType,
    details: &Map<String, Value>,
) -> Result<Vec<PolicyRule>, ApiError> {
    let mut policies: Vec<PolicyRule> = sqlx::query_as(
        "SELECT id, name, criteria, trigger_status, gated_statuses, on_approved_status,
                on_rejected_status, quorum_mode, required_count, step_order
         FROM approval_policies
         WHERE tenant_id = $1 AND ticket_type = $2 AND is_active
         ORDER BY step_order, id",
    )
    .bind(tenant_id)
    .bind(ticket_type.as_str())
    .fetch_all(&mut **tx)
    .await?;
    policies.retain(|policy| criteria_match(&policy.criteria, details));
    Ok(policies)
}

/// Explain why the ticket may not move from `from` (`None` when it is being created) to `to`,
/// or return `None` when it may.
///
/// Moving between two statuses behind the same gate is free, so tickets that were already past
/// it when a policy appeared are not stuck.
fn find_blocker(
    schema: &TicketSchemaSnapshot,
    ticket_type: TicketType,
    steps: &[LiveStep],
    policies: &[PolicyRule],
    from: Option<&str>,
    to: &str,
) -> Option<String> {
    let enters = |gated: &[String]| {
        gated.iter().any(|s| s == to) && !from.is_some_and(|from| gated.iter().any(|s| s == from))
    };
    let to_label = schema.status_label(ticket_type, to);
    if let Some(step) = steps
        .iter()
        .find(|step| !step.passed() && enters(&step.gated_statuses))
    {
        return Some(format!(
            "'{}' must be approved before the ticket can move to '{to_label}' (currently {})",
            step.title, step.status
        ));
    }
    policies
        .iter()
        .find(|policy| {
            enters(&policy.gated_statuses)
                && !steps.iter().any(|step| step.policy_id == Some(policy.id))
        })
        .map(|policy| {
            format!(
                "approval policy '{}' applies: move the ticket to '{}' to request approval before '{to_label}'",
                policy.name,
                schema.status_label(ticket_type, &policy.trigger_status)
            )
        })
}

/// Explain why approvals forbid moving a ticket from `from` (`None` when it is being created) to
/// `to`, or return `None` when they do not.
pub(crate) async fn gate_error(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ApprovalContext<'_>,
    ticket_id: Uuid,
    ticket_type: TicketType,
    details: &Map<String, Value>,
    from: Option<&str>,
    to: &str,
) -> Result<Option<String>, ApiError> {
    if !supports_approvals(ticket_type) {
        return Ok(None);
    }
    let steps = match from {
        Some(_) => live_steps(tx, ticket_id).await?,
        None => Vec::new(),
    };
    let policies = matching_policies(tx, ctx.tenant_id, ticket_type, details).await?;
    Ok(find_blocker(
        ctx.schema,
        ticket_type,
        &steps,
        &policies,
        from,
        to,
    ))
}

/// Status and details of a ticket before or after an edit.
#[derive(Clone, Copy)]
pub(crate) struct TicketState<'a> {
    pub status: &'a str,
    pub details: &'a Map<String, Value>,
}

/// What approvals make of a status change or another ticket edit.
///
/// Comes from [`plan_patch`] or [`plan_move`], which check the gates. The fields are private so that
/// [`PatchPlan::without_approval`] is the only way around them.
#[derive(Debug)]
pub(crate) struct PatchPlan {
    status: String,
    effects: ApprovalEffects,
}

impl PatchPlan {
    fn moving_to(status: &str) -> Self {
        Self {
            status: status.to_string(),
            effects: ApprovalEffects::default(),
        }
    }

    /// Move to `status` whether or not it needs approval. For deliberate exceptions only.
    pub(crate) fn without_approval(status: &str) -> Self {
        Self::moving_to(status)
    }

    /// Status to store, which differs from the requested one when approval has to restart.
    pub(crate) fn status(&self) -> &str {
        &self.status
    }

    /// What to pass to [`after_status_write`].
    pub(crate) fn effects(&self) -> &ApprovalEffects {
        &self.effects
    }
}

/// Consequences of an edit for the approval steps, besides those of the new status.
#[derive(Debug, Default)]
pub(crate) struct ApprovalEffects {
    /// Void the approvals given so far.
    restart: bool,
    /// Void them only once the closed ticket is reopened.
    mark_stale: bool,
    /// Policies the edit made apply. Those triggered by the current status attach their step.
    new_policies: Vec<Uuid>,
}

/// Plan moving a ticket to `status`, or return `None` when approvals forbid it.
pub(crate) async fn plan_move(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ApprovalContext<'_>,
    ticket: &ApprovalTicket,
    status: &str,
) -> Result<Option<PatchPlan>, ApiError> {
    let blocked = gate_error(
        tx,
        ctx,
        ticket.id,
        ticket.ticket_type()?,
        &ticket.details(),
        Some(&ticket.status),
        status,
    )
    .await?;
    Ok(blocked.is_none().then(|| PatchPlan::moving_to(status)))
}

/// Decide the status an edited ticket ends up in.
///
/// `content_changed` tells whether the title, description, or details changed. Such an edit voids
/// approvals already given and sends a ticket that is past the gate back to be approved again.
/// When the ticket is closed, this happens as soon as it is reopened.
///
/// # Errors
/// [`ApiError::BusinessConflict`] when the requested status still needs approval.
pub(crate) async fn plan_patch(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ApprovalContext<'_>,
    ticket_id: Uuid,
    ticket_type: TicketType,
    old: TicketState<'_>,
    new: TicketState<'_>,
    content_changed: bool,
) -> Result<PatchPlan, ApiError> {
    let schema = ctx.schema;
    let mut plan = PatchPlan::moving_to(new.status);
    if !supports_approvals(ticket_type) || (!content_changed && old.status == new.status) {
        return Ok(plan);
    }
    let steps = live_steps(tx, ticket_id).await?;
    let policies = matching_policies(tx, ctx.tenant_id, ticket_type, new.details).await?;
    let was_closed = schema.is_closed_status(ticket_type, old.status);
    let mut send_back_to = None;

    if schema.is_closed_status(ticket_type, new.status) {
        plan.effects.mark_stale = content_changed;
    } else if content_changed || (was_closed && steps.iter().any(|step| step.is_stale)) {
        // Reopened tickets are handled by `find_blocker` and by their new status.
        let new_policies: Vec<&PolicyRule> = policies
            .iter()
            .filter(|policy| {
                !was_closed
                    && !criteria_match(&policy.criteria, old.details)
                    && !steps.iter().any(|step| step.policy_id == Some(policy.id))
            })
            .collect();
        let emergency = is_emergency_change(ticket_type, new.details);
        let overridden = steps.iter().any(|step| step.status == "overridden");
        if !(emergency && overridden) {
            let mut gates: Vec<(&[String], &str)> = steps
                .iter()
                .filter(|s| s.status == "overridden" || (s.status != "rejected" && s.has_approval))
                .map(|s| (s.gated_statuses.as_slice(), s.trigger_status.as_str()))
                .collect();
            plan.effects.restart = !gates.is_empty();
            // The edit can also make a policy apply to a ticket that is already past its gate.
            gates.extend(
                new_policies
                    .iter()
                    .map(|p| (p.gated_statuses.as_slice(), p.trigger_status.as_str())),
            );
            send_back_to = earliest_trigger(&gates, new.status);
            plan.effects.restart |= send_back_to.is_some();
        }
        plan.effects.new_policies = new_policies.iter().map(|policy| policy.id).collect();
    }

    if let Some(trigger) = send_back_to {
        plan.status = if schema.has_active_open_status(ticket_type, trigger) {
            trigger.to_string()
        } else {
            schema.default_initial_status(ticket_type)?.to_string()
        };
    } else if old.status != new.status {
        if let Some(reason) = find_blocker(
            schema,
            ticket_type,
            &steps,
            &policies,
            Some(old.status),
            new.status,
        ) {
            if was_closed && new.status == schema.reopen_target_status(ticket_type)? {
                // Reopening must stay possible, so start over instead.
                plan.status = schema.default_initial_status(ticket_type)?.to_string();
            } else {
                return Err(ApiError::BusinessConflict(reason));
            }
        }
    }
    Ok(plan)
}

/// Bring the approval steps of a ticket in line with the status that was just written.
///
/// Set `status_changed` also for a new ticket. `effects` comes from [`PatchPlan::effects`].
pub(crate) async fn after_status_write(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ApprovalContext<'_>,
    ticket_id: Uuid,
    ticket_type: TicketType,
    status_changed: bool,
    effects: &ApprovalEffects,
) -> Result<(), ApiError> {
    let restart = effects.restart;
    if !supports_approvals(ticket_type)
        || !(status_changed || restart || effects.mark_stale || !effects.new_policies.is_empty())
    {
        return Ok(());
    }
    let ticket = ApprovalTicket::lock(tx, ctx.tenant_id, ticket_id).await?;
    let steps = live_steps(tx, ticket_id).await?;
    if ctx.schema.is_closed_status(ticket_type, &ticket.status) {
        if effects.mark_stale {
            sqlx::query(
                "UPDATE ticket_approvals SET is_stale = TRUE
                 WHERE ticket_id = $1 AND status <> 'cancelled'",
            )
            .bind(ticket_id)
            .execute(&mut **tx)
            .await?;
        }
        // Policies attach their steps again, but nothing would bring back one added by hand.
        for step in steps.iter().filter(|s| s.pending() && s.from_policy) {
            cancel_step(tx, ctx, &ticket, step, "ticket closed").await?;
        }
        return Ok(());
    }

    let details = ticket.details();
    let emergency = is_emergency_change(ticket_type, &details);
    let reason = if restart {
        "ticket changed after approval"
    } else {
        "approval requested again"
    };
    let mut requested = Vec::new();
    let mut kept_policies = Vec::new();
    for step in &steps {
        let affected = restart || (status_changed && step.trigger_status == ticket.status);
        let undecided_ad_hoc = !step.from_policy && step.pending() && !step.has_decision;
        if affected && undecided_ad_hoc {
            // Kept, but part of the new round.
            requested.push(step.id);
        }
        if !affected || undecided_ad_hoc || (step.status == "overridden" && emergency) {
            kept_policies.extend(step.policy_id);
            continue;
        }
        cancel_step(tx, ctx, &ticket, step, reason).await?;
        if !step.from_policy {
            let approvers = approver_ids(tx, step.id).await?;
            let copy = NewStep {
                policy_id: None,
                step_order: step.step_order,
                title: &step.title,
                trigger_status: &step.trigger_status,
                gated_statuses: &step.gated_statuses,
                on_approved_status: None,
                on_rejected_status: None,
                quorum_mode: &step.quorum_mode,
                required_count: step.required_count,
            };
            requested.push(insert_step(tx, ctx, &ticket, &copy, &approvers).await?);
        }
    }

    for policy in matching_policies(tx, ctx.tenant_id, ticket_type, &details).await? {
        let entered = status_changed || restart || effects.new_policies.contains(&policy.id);
        if !entered || policy.trigger_status != ticket.status || kept_policies.contains(&policy.id)
        {
            continue;
        }
        let (users, groups): (Vec<Uuid>, Vec<Uuid>) = sqlx::query_as(
            "SELECT COALESCE(array_agg(user_id) FILTER (WHERE user_id IS NOT NULL), '{}'),
                    COALESCE(array_agg(group_id) FILTER (WHERE group_id IS NOT NULL), '{}')
             FROM approval_policy_approvers WHERE policy_id = $1",
        )
        .bind(policy.id)
        .fetch_one(&mut **tx)
        .await?;
        let approvers = expand_approvers(tx, ctx.tenant_id, &users, &groups).await?;
        requested.push(insert_step(tx, ctx, &ticket, &policy.as_step(), &approvers).await?);
    }
    if requested.is_empty() {
        return Ok(());
    }
    let steps = live_steps(tx, ticket_id).await?;
    notify_current_approvers(tx, ctx, &ticket, &steps, |step| {
        requested.contains(&step.id)
    })
    .await
}

/// Everyone asked to decide on a step, whether or not they voted.
async fn approver_ids(
    tx: &mut Transaction<'_, Postgres>,
    approval_id: Uuid,
) -> Result<Vec<Uuid>, ApiError> {
    Ok(sqlx::query_scalar(
        "SELECT approver_id FROM ticket_approval_decisions WHERE approval_id = $1 ORDER BY id",
    )
    .bind(approval_id)
    .fetch_all(&mut **tx)
    .await?)
}

/// Active users among `users` and the members of the active groups in `groups`, without duplicates.
async fn expand_approvers(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
    users: &[Uuid],
    groups: &[Uuid],
) -> Result<Vec<Uuid>, ApiError> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM users
         WHERE tenant_id = $1 AND is_active
           AND (id = ANY($2)
                OR id IN (SELECT m.user_id
                          FROM user_group_members m
                          JOIN user_groups g ON g.id = m.group_id
                          WHERE g.tenant_id = $1 AND g.is_active AND g.id = ANY($3)))
         ORDER BY id",
    )
    .bind(tenant_id)
    .bind(users)
    .bind(groups)
    .fetch_all(&mut **tx)
    .await?)
}

async fn insert_step(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ApprovalContext<'_>,
    ticket: &ApprovalTicket,
    step: &NewStep<'_>,
    approvers: &[Uuid],
) -> Result<Uuid, ApiError> {
    let id = Uuid::now_v7();
    let required = required_approvals(step.quorum_mode, step.required_count, approvers.len());
    sqlx::query(
        "INSERT INTO ticket_approvals (
             id, tenant_id, ticket_id, policy_id, from_policy, step_order, title, trigger_status,
             gated_statuses, on_approved_status, on_rejected_status, quorum_mode, required_count,
             requested_by, is_archived
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(id)
    .bind(ticket.tenant_id)
    .bind(ticket.id)
    .bind(step.policy_id)
    .bind(step.policy_id.is_some())
    .bind(step.step_order)
    .bind(step.title)
    .bind(step.trigger_status)
    .bind(step.gated_statuses)
    .bind(step.on_approved_status)
    .bind(step.on_rejected_status)
    .bind(step.quorum_mode)
    .bind(required)
    .bind(ctx.actor_id)
    .bind(ticket.is_archived)
    .execute(&mut **tx)
    .await?;
    insert_approvers(tx, ticket, id, approvers).await?;
    log(
        tx,
        ctx,
        ticket,
        "approval_requested",
        json!({
            "approval": { "before": null, "after": step.title },
            "approver_ids": { "before": null, "after": approvers },
            "required_count": { "before": null, "after": required },
        }),
    )
    .await?;
    Ok(id)
}

/// Add pending decisions for `approvers`; existing ones stay as they are.
async fn insert_approvers(
    tx: &mut Transaction<'_, Postgres>,
    ticket: &ApprovalTicket,
    approval_id: Uuid,
    approvers: &[Uuid],
) -> Result<(), ApiError> {
    let ids: Vec<Uuid> = approvers.iter().map(|_| Uuid::now_v7()).collect();
    sqlx::query(
        "INSERT INTO ticket_approval_decisions (id, tenant_id, approval_id, approver_id, is_archived)
         SELECT new.id, $3, $4, new.approver_id, $5
         FROM unnest($1::uuid[], $2::uuid[]) AS new (id, approver_id)
         ON CONFLICT (approval_id, approver_id) DO NOTHING",
    )
    .bind(&ids)
    .bind(approvers)
    .bind(ticket.tenant_id)
    .bind(approval_id)
    .bind(ticket.is_archived)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn log(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ApprovalContext<'_>,
    ticket: &ApprovalTicket,
    action: &str,
    diffs: Value,
) -> Result<(), ApiError> {
    insert_ticket_audit_log(tx, ticket.id, ctx.actor_id, action, &diffs, ctx.request_id).await?;
    Ok(())
}

async fn set_step_status(
    tx: &mut Transaction<'_, Postgres>,
    step_id: Uuid,
    status: &str,
) -> Result<(), ApiError> {
    sqlx::query(
        "UPDATE ticket_approvals
         SET status = $2, decided_at = COALESCE(decided_at, NOW())
         WHERE id = $1",
    )
    .bind(step_id)
    .bind(status)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn cancel_step(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ApprovalContext<'_>,
    ticket: &ApprovalTicket,
    step: &LiveStep,
    reason: &str,
) -> Result<(), ApiError> {
    set_step_status(tx, step.id, "cancelled").await?;
    log(
        tx,
        ctx,
        ticket,
        "approval_cancelled",
        json!({
            "approval": { "before": step.title, "after": step.title },
            "approval_status": { "before": step.status, "after": "cancelled" },
            "reason": { "before": null, "after": reason },
        }),
    )
    .await
}

/// Ask the approvers of the steps whose turn it is, limited to the steps `wanted` accepts.
/// `steps` are the ticket's current live steps.
async fn notify_current_approvers(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ApprovalContext<'_>,
    ticket: &ApprovalTicket,
    steps: &[LiveStep],
    wanted: impl Fn(&LiveStep) -> bool,
) -> Result<(), ApiError> {
    let current = current_order(steps);
    for step in steps
        .iter()
        .filter(|s| s.pending() && Some(s.step_order) == current && wanted(s))
    {
        let approvers: Vec<Uuid> = sqlx::query_scalar(
            "SELECT d.approver_id
             FROM ticket_approval_decisions d
             JOIN users u ON u.id = d.approver_id
             WHERE d.approval_id = $1 AND d.decision = 'pending' AND u.is_active
             ORDER BY d.id",
        )
        .bind(step.id)
        .fetch_all(&mut **tx)
        .await?;
        emit_approval_notifications(
            tx,
            ctx.schema,
            &ticket.notification_context(ctx)?,
            NotificationType::ApprovalRequested,
            &approvers,
            &step.title,
        )
        .await?;
    }
    Ok(())
}

/// Record the caller's vote on a step and apply its consequences.
///
/// # Errors
/// [`ApiError::NotFound`] unless the caller is an approver of the step in their tenant, and
/// [`ApiError::BusinessConflict`] when the step is not waiting for their vote.
pub(crate) async fn decide(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ApprovalContext<'_>,
    approval_id: Uuid,
    vote: ApprovalVote,
    comment: Option<&str>,
) -> Result<(), ApiError> {
    let ticket_id: Uuid = sqlx::query_scalar(
        "SELECT a.ticket_id
         FROM ticket_approvals a
         JOIN ticket_approval_decisions d ON d.approval_id = a.id
         WHERE a.id = $1 AND a.tenant_id = $2 AND d.approver_id = $3",
    )
    .bind(approval_id)
    .bind(ctx.tenant_id)
    .bind(ctx.actor_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    let ticket = ApprovalTicket::lock(tx, ctx.tenant_id, ticket_id).await?;
    let conflict = |message: &str| Err(ApiError::BusinessConflict(message.to_string()));
    if ctx
        .schema
        .is_closed_status(ticket.ticket_type()?, &ticket.status)
    {
        return conflict("the ticket is closed");
    }

    let steps = live_steps(tx, ticket_id).await?;
    let Some(step) = steps.iter().find(|s| s.id == approval_id && s.pending()) else {
        return conflict("this approval is no longer pending");
    };
    if current_order(&steps) != Some(step.step_order) {
        return conflict("an earlier approval step is still pending");
    }
    let decision = match vote {
        ApprovalVote::Approve => "approved",
        ApprovalVote::Reject => "rejected",
    };
    let updated = sqlx::query(
        "UPDATE ticket_approval_decisions
         SET decision = $3, comment = $4, decided_at = $5
         WHERE approval_id = $1 AND approver_id = $2 AND decision = 'pending'",
    )
    .bind(approval_id)
    .bind(ctx.actor_id)
    .bind(decision)
    .bind(comment)
    .bind(Utc::now())
    .execute(&mut **tx)
    .await?;
    if updated.rows_affected() == 0 {
        // Also covers an approver removed while this request waited for the ticket lock.
        return conflict("you have already decided on this approval");
    }
    log(
        tx,
        ctx,
        &ticket,
        &format!("approval_{decision}"),
        json!({
            "approval": { "before": step.title, "after": step.title },
            "decision": { "before": "pending", "after": decision },
            "comment": { "before": null, "after": comment },
        }),
    )
    .await?;
    resolve_step(tx, ctx, &ticket, step, comment).await
}

/// Close `step` if its votes settle it, then move on to the next step or status.
async fn resolve_step(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ApprovalContext<'_>,
    ticket: &ApprovalTicket,
    step: &LiveStep,
    comment: Option<&str>,
) -> Result<(), ApiError> {
    let (required, approved, rejected, pending): (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT a.required_count::bigint,
                COUNT(*) FILTER (WHERE d.decision = 'approved'),
                COUNT(*) FILTER (WHERE d.decision = 'rejected'),
                COUNT(*) FILTER (WHERE d.decision = 'pending')
         FROM ticket_approvals a
         LEFT JOIN ticket_approval_decisions d ON d.approval_id = a.id
         WHERE a.id = $1
         GROUP BY a.id",
    )
    .bind(step.id)
    .fetch_one(&mut **tx)
    .await?;
    let Some(outcome) = quorum_outcome(required, approved, rejected, pending) else {
        return Ok(());
    };
    set_step_status(tx, step.id, outcome).await?;

    let interested: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM users
         WHERE id = ANY($1) AND is_active AND role IN ('operator', 'admin')",
    )
    .bind([Some(step.requested_by), ticket.assignee_id])
    .fetch_all(&mut **tx)
    .await?;
    let mut summary = format!("{}: {outcome}", step.title);
    if let Some(comment) = comment {
        summary = format!("{summary} - {comment}");
    }
    emit_approval_notifications(
        tx,
        ctx.schema,
        &ticket.notification_context(ctx)?,
        NotificationType::ApprovalDecided,
        &interested,
        &summary,
    )
    .await?;

    if outcome == "rejected" {
        for other in live_steps(tx, ticket.id).await? {
            // Steps added by hand wait for the next round, since nothing would add them again.
            if other.pending() && other.from_policy && other.trigger_status == step.trigger_status {
                cancel_step(tx, ctx, ticket, &other, "another step was rejected").await?;
            }
        }
        if let Some(target) = &step.on_rejected_status {
            auto_transition(tx, ctx, ticket, &step.trigger_status, target).await?;
        }
        return Ok(());
    }
    advance(tx, ctx, ticket, step).await
}

/// After `step` passed or was cancelled: ask the next approvers, or move the ticket when every
/// step requested in the same status has passed.
async fn advance(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ApprovalContext<'_>,
    ticket: &ApprovalTicket,
    step: &LiveStep,
) -> Result<(), ApiError> {
    let steps = live_steps(tx, ticket.id).await?;
    // Steps of the same order already know that it is their turn.
    notify_current_approvers(tx, ctx, ticket, &steps, |s| s.step_order > step.step_order).await?;

    let round: Vec<&LiveStep> = steps
        .iter()
        .filter(|s| s.trigger_status == step.trigger_status)
        .collect();
    if !round.iter().all(|s| s.passed()) {
        return Ok(());
    }
    let last_order = round
        .iter()
        .filter(|s| s.from_policy)
        .map(|s| s.step_order)
        .max();
    let target = round
        .iter()
        .filter(|s| Some(s.step_order) == last_order)
        .find_map(|s| s.on_approved_status.as_deref());
    if let Some(target) = target {
        auto_transition(tx, ctx, ticket, &step.trigger_status, target).await?;
    }
    Ok(())
}

/// Move a ticket that is still in `trigger_status` to `target`. The decision stands even when
/// the move is impossible (`target` was deactivated, or another gate blocks it).
async fn auto_transition(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &ApprovalContext<'_>,
    ticket: &ApprovalTicket,
    trigger_status: &str,
    target: &str,
) -> Result<(), ApiError> {
    let ticket_type = ticket.ticket_type()?;
    if ticket.status != trigger_status || target == ticket.status {
        return Ok(());
    }
    if ctx
        .schema
        .validate_status(ticket_type, target, None)
        .is_err()
    {
        tracing::warn!(ticket_id = %ticket.id, target, "approval target status is not available");
        return Ok(());
    }
    match plan_move(tx, ctx, ticket, target).await? {
        Some(plan) => transition_status(tx, ctx, ticket, &plan, None).await,
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quorum_settles_only_when_the_result_is_certain() {
        // (required, approved, rejected, pending)
        assert_eq!(quorum_outcome(1, 1, 0, 2), Some("approved"));
        assert_eq!(quorum_outcome(1, 0, 2, 1), None);
        assert_eq!(quorum_outcome(1, 0, 3, 0), Some("rejected"));
        assert_eq!(quorum_outcome(3, 2, 1, 0), Some("rejected"));
        assert_eq!(quorum_outcome(3, 0, 1, 2), Some("rejected"));
        assert_eq!(quorum_outcome(2, 1, 1, 1), None);
        assert_eq!(quorum_outcome(2, 2, 1, 0), Some("approved"));
        // Too few approvers never reject by themselves, and never approve either.
        assert_eq!(quorum_outcome(1, 0, 0, 0), None);
        assert_eq!(quorum_outcome(3, 1, 0, 1), None);

        assert_eq!(required_approvals("any", 5, 3), 1);
        assert_eq!(required_approvals("all", 1, 3), 3);
        assert_eq!(required_approvals("all", 1, 0), 1);
        assert_eq!(required_approvals("min_count", 2, 3), 2);
    }

    #[test]
    fn a_ticket_goes_back_to_the_earliest_trigger() {
        let scheduled = ["scheduled".to_string()];
        let running = ["in_progress".to_string()];
        let gates = [(&running[..], "scheduled"), (&scheduled[..], "submitted")];
        assert_eq!(earliest_trigger(&gates, "in_progress"), Some("submitted"));
        assert_eq!(earliest_trigger(&gates, "draft"), None);
        assert_eq!(earliest_trigger(&[], "in_progress"), None);
        // Gates in a circle end somewhere.
        let circle = [(&running[..], "scheduled"), (&scheduled[..], "in_progress")];
        assert!(earliest_trigger(&circle, "in_progress").is_some());
    }

    #[test]
    fn criteria_ignore_case_and_need_every_entry() {
        let details = json!({ "request_category": " Access", "risk": "high", "tags": ["a", "b"] });
        let details = details.as_object().unwrap();
        for matching in [
            json!({}),
            json!({ "request_category": "access" }),
            json!({ "request_category": "ACCESS", "risk": "high" }),
            json!({ "tags": "b" }),
        ] {
            assert!(criteria_match(&matching, details), "{matching}");
        }
        for other in [
            json!({ "request_category": "access", "risk": "low" }),
            json!({ "missing": "x" }),
            json!({ "tags": "c" }),
        ] {
            assert!(!criteria_match(&other, details), "{other}");
        }
    }
}
