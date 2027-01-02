//! Automation rules: `when <trigger> if <conditions> then <actions>`.
//!
//! [`crate::tickets::insert_ticket_audit_log`] queues the ticket changes that enabled rules of the
//! tenant react to in `automation_events`, and [`worker`] applies the rules shortly after. Changes by rules
//! are queued too, so rules can build on each other; see [`worker`] for what ends that. Rules for
//! tickets that stay in a status are not set off by a change, but by [`idle`].

/// Admin management of rules, dry runs, and the execution log.
pub mod routes;

mod idle;
mod rules;
mod worker;

use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::error::ApiError;

pub use idle::run_idle_rules;
pub use routes::router;
pub use rules::{
    AutomationAction, AutomationCondition, AutomationTrigger, ConditionOp, LinkedComment,
};
pub use worker::{
    process_pending, spawn_automation_worker, AppliedAction, AutomationStatus, StatusChange,
    AUTOMATION_ADVISORY_LOCK_ID,
};

macro_rules! automation_email {
    () => {
        "automation@service.invalid"
    };
}

/// SQL condition for the user `u` being the service account that rules act as.
macro_rules! is_automation_sql {
    () => {
        concat!(
            "(u.role = 'service' AND u.email = '",
            $crate::automation::automation_email!(),
            "')"
        )
    };
}
pub(crate) use {automation_email, is_automation_sql};

/// Name of the service account that rules act as. Requesters see it as author of public comments.
const AUTOMATION_NAME: &str = "Automation";
const AUTOMATION_EMAIL: &str = automation_email!();

/// Queues the change of an `audit` row (a CTE) if the tenant has rules for it. `$7` are the triggers
/// it stands for, and `origin` is what [`set_origin`] has set.
pub(crate) const QUEUE_EVENT_SQL: &str = "
    INSERT INTO automation_events (tenant_id, audit_log_id, cascade_id, depth)
    SELECT a.tenant_id, a.id, COALESCE((origin.value ->> 'cascade_id')::uuid, a.id),
           COALESCE((origin.value ->> 'depth')::int, 0)
    FROM audit a, origin
    WHERE EXISTS (SELECT 1 FROM automation_rules r
                  WHERE r.tenant_id = a.tenant_id AND r.enabled AND r.trigger_type = ANY($7))";

/// Attribute the changes until the end of the transaction or savepoint to a rule. An empty `origin`
/// ends that.
///
/// `origin` is a JSON object with the `rule_id`, the `cascade_id`, which is the audit log entry of
/// the change by a person or an integration that started it all, and the `depth`, which is the number
/// of rules that ran one after another since then, including this one.
async fn set_origin(conn: &mut PgConnection, origin: &str) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT set_config('kinet.automation', $1, TRUE)")
        .bind(origin)
        .execute(conn)
        .await?;
    Ok(())
}

/// ID of the tenant's service account for rules, which is created when first needed.
async fn automation_user(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
) -> Result<Uuid, ApiError> {
    let find = || {
        sqlx::query_scalar(
            "SELECT id FROM users WHERE tenant_id = $1 AND email = $2 AND role = 'service'",
        )
        .bind(tenant_id)
        .bind(AUTOMATION_EMAIL)
    };
    if let Some(id) = find().fetch_optional(&mut **tx).await? {
        return Ok(id);
    }
    sqlx::query(
        "INSERT INTO users (id, display_name, email, role, is_active, tenant_id)
         VALUES ($1, $2, $3, 'service', TRUE, $4)
         ON CONFLICT DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(AUTOMATION_NAME)
    .bind(AUTOMATION_EMAIL)
    .bind(tenant_id)
    .execute(&mut **tx)
    .await?;
    Ok(find().fetch_one(&mut **tx).await?)
}
