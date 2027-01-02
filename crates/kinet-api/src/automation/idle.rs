//! Runs the rules for tickets that stay in a status without a word from the requester.
//!
//! Time counts from the last change of the status or the last public comment of a requester,
//! whichever is later. `automation_idle_runs` remembers when a rule ran on a ticket, so that it runs
//! once until one of those happens again.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::rules::{all_match, idle_statuses};
use super::worker::{
    log_outcome, process_pending, AutomationStatus, Rule, Runner, TicketRow,
    AUTOMATION_ADVISORY_LOCK_ID,
};
use crate::config::Config;
use crate::error::ApiError;

/// Tickets whose conditions are looked at together.
const PAGE_SIZE: usize = 500;
/// Tickets after which other rules get their turn.
const TURN_SIZE: usize = 50;

/// IDs of the tickets that a `status_idle` rule has to run on if its other conditions match, or of
/// `only` if that is one of them.
async fn find_due(
    conn: &mut PgConnection,
    rule: &Rule,
    only: Option<Uuid>,
) -> Result<Vec<Uuid>, sqlx::Error> {
    // A statement of its own for one ticket, so that its plan always starts from that ticket.
    let only_sql = if only.is_some() { "AND t.id = $5" } else { "" };
    let sql = format!(
        "SELECT t.id
         FROM tickets t
         CROSS JOIN LATERAL (
             SELECT GREATEST(
                 t.created_at,
                 (SELECT MAX(a.created_at) FROM ticket_audit_logs a
                  WHERE a.ticket_id = t.id AND a.diffs ? 'status'),
                 (SELECT c.created_at
                  FROM ticket_comments c JOIN users author ON author.id = c.author_id
                  WHERE c.ticket_id = t.id AND c.visibility = 'public'
                    AND (author.role = 'requester' OR author.id = t.requester_id)
                  ORDER BY c.created_at DESC
                  LIMIT 1)
             ) AS since
         ) idle
         WHERE t.tenant_id = $1 AND NOT t.is_archived AND t.status = ANY($2)
           -- Implied by the next condition, but spares new tickets the search for `since`.
           AND t.created_at <= NOW() - make_interval(hours => $3)
           AND idle.since <= NOW() - make_interval(hours => $3)
           AND NOT EXISTS (
               SELECT 1 FROM automation_idle_runs r
               WHERE r.rule_id = $4 AND r.ticket_id = t.id AND r.ran_at > idle.since)
           {only_sql}
         ORDER BY t.id"
    );
    let mut query = sqlx::query_scalar(&sql)
        .bind(rule.tenant_id)
        .bind(idle_statuses(&rule.conditions))
        .bind(rule.idle_hours)
        .bind(rule.id);
    if let Some(ticket_id) = only {
        query = query.bind(ticket_id);
    }
    query.fetch_all(conn).await
}

/// IDs of the tickets that a `status_idle` rule has to run on.
pub(super) async fn find_idle(
    conn: &mut PgConnection,
    rule: &Rule,
) -> Result<Vec<Uuid>, sqlx::Error> {
    let sql = format!(
        "SELECT {}
         FROM tickets t LEFT JOIN users u ON u.id = t.requester_id
         WHERE t.id = ANY($1)
         ORDER BY t.id",
        TicketRow::COLUMNS
    );
    let mut found = Vec::new();
    for page in find_due(conn, rule, None).await?.chunks(PAGE_SIZE) {
        let tickets: Vec<TicketRow> = sqlx::query_as(&sql)
            .bind(page)
            .fetch_all(&mut *conn)
            .await?;
        found.extend(
            tickets
                .into_iter()
                .filter(|ticket| all_match(&rule.conditions, &ticket.facts(None)))
                .map(|ticket| ticket.id),
        );
    }
    Ok(found)
}

/// Forget on which tickets a rule failed or had nothing to do, so that it runs on them again.
pub(super) async fn forget_idle_runs_without_effect(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    rule_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM automation_idle_runs WHERE rule_id = $1 AND tenant_id = $2 AND NOT acted",
    )
    .bind(rule_id)
    .bind(tenant_id)
    .execute(conn)
    .await?;
    Ok(())
}

/// Run all `status_idle` rules on the tickets that are due. Returns on how many they ran.
///
/// Other instances may do the same at the same time; each ticket is checked again under the lock that
/// only one worker can have. A rule or ticket that cannot be handled for now is tried again next time,
/// and does not keep the others waiting.
pub async fn run_idle_rules(pool: &PgPool, config: &Config) -> Result<usize, ApiError> {
    let rules: Vec<Rule> = sqlx::query_as(&format!(
        "SELECT {} FROM automation_rules
         WHERE enabled AND trigger_type = 'status_idle'
         ORDER BY tenant_id, execution_order, id",
        Rule::COLUMNS
    ))
    .fetch_all(pool)
    .await?;
    let mut ran = 0;
    for rule in rules {
        if let Err(err) = run_idle_rule(pool, config, &rule, &mut ran).await {
            tracing::warn!(
                error = ?err, rule_id = %rule.id, tenant_id = %rule.tenant_id,
                "automation rule for idle tickets stopped early"
            );
        }
    }
    Ok(ran)
}

/// Run one rule on the tickets that are due, and add their number to `ran`.
async fn run_idle_rule(
    pool: &PgPool,
    config: &Config,
    rule: &Rule,
    ran: &mut usize,
) -> Result<(), ApiError> {
    let tickets = find_idle(&mut *pool.acquire().await?, rule).await?;
    for turn in tickets.chunks(TURN_SIZE) {
        for ticket_id in turn {
            match run_on_ticket(pool, config, rule.id, *ticket_id).await {
                Ok(true) => *ran += 1,
                Ok(false) => {}
                Err(err) => tracing::warn!(
                    error = ?err, rule_id = %rule.id, %ticket_id,
                    "automation rule for idle tickets failed"
                ),
            }
        }
        process_pending(pool, config).await?;
    }
    Ok(())
}

async fn run_on_ticket(
    pool: &PgPool,
    config: &Config,
    rule_id: Uuid,
    ticket_id: Uuid,
) -> Result<bool, ApiError> {
    let mut tx: Transaction<'_, Postgres> = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(AUTOMATION_ADVISORY_LOCK_ID)
        .execute(&mut *tx)
        .await?;
    // An admin may have changed the rule since the search, and the requester may have replied.
    let rule: Option<Rule> = sqlx::query_as(&format!(
        "SELECT {} FROM automation_rules
         WHERE id = $1 AND enabled AND trigger_type = 'status_idle'",
        Rule::COLUMNS
    ))
    .bind(rule_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(rule) = rule else {
        return Ok(false);
    };
    let ticket = TicketRow::lock(&mut tx, rule.tenant_id, ticket_id).await?;
    if find_due(&mut tx, &rule, Some(ticket_id)).await?.is_empty() {
        return Ok(false);
    }

    let runner = Runner::new(&mut tx, config, rule.tenant_id).await?;
    let cascade_id = Uuid::now_v7();
    runner
        .lock_linked(&mut tx, std::slice::from_ref(&rule), cascade_id, ticket_id)
        .await?;
    let outcome = runner
        .run(
            &mut tx,
            &rule,
            &ticket,
            &ticket.facts(None),
            (cascade_id, 0),
            false,
        )
        .await?;
    let Some(status) = log_outcome(&mut tx, &rule, ticket_id, cascade_id, outcome).await? else {
        return Ok(false);
    };
    sqlx::query(
        "INSERT INTO automation_idle_runs (rule_id, ticket_id, tenant_id, acted)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (rule_id, ticket_id) DO UPDATE SET acted = EXCLUDED.acted, ran_at = NOW()",
    )
    .bind(rule.id)
    .bind(ticket_id)
    .bind(rule.tenant_id)
    .bind(status == AutomationStatus::Matched)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}
