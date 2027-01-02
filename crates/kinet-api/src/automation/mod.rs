//! Automation rules: `when <trigger> if <conditions> then <actions>`.
//!
//! [`crate::tickets::insert_ticket_audit_log`] queues every ticket change of a tenant with enabled
//! rules in `automation_events`, and [`worker`] applies the rules shortly after. Changes by rules
//! are queued too, so rules can build on each other; see [`worker`] for what ends that.

/// Admin management of rules, dry runs, and the execution log.
pub mod routes;

mod rules;
mod worker;

use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::error::ApiError;

pub use routes::router;
pub use rules::{AutomationAction, AutomationCondition, AutomationTrigger, ConditionOp};
pub use worker::{
    process_pending, spawn_automation_worker, AppliedAction, AutomationStatus,
    AUTOMATION_ADVISORY_LOCK_ID,
};

/// Name of the service account that rules act as. Requesters see it as author of public comments.
const AUTOMATION_NAME: &str = "Automation";
const AUTOMATION_EMAIL: &str = "automation@service.invalid";

/// Queues the change of an `audit` row (a CTE) for the tenant's rules, if there are any. `origin` is
/// the [`ChangeOrigin`] of a change by a rule.
pub(crate) const QUEUE_EVENT_SQL: &str = "
    INSERT INTO automation_events (tenant_id, audit_log_id, cascade_id, depth)
    SELECT a.tenant_id, a.id, COALESCE((origin.value ->> 'cascade_id')::uuid, a.id),
           COALESCE((origin.value ->> 'depth')::int, 0)
    FROM audit a, origin
    WHERE a.action IN ('created', 'updated', 'status_changed', 'reopened', 'comment_added',
                       'link_added')
      AND EXISTS (SELECT 1 FROM automation_rules r WHERE r.tenant_id = a.tenant_id AND r.enabled)";

/// Which rule makes the changes that follow in the transaction, and what led to it.
struct ChangeOrigin {
    rule_id: Uuid,
    /// Audit log entry of the change by a person or an integration that started it all.
    cascade_id: Uuid,
    /// Number of rules that ran one after another since then, including this one.
    depth: i32,
}

impl ChangeOrigin {
    /// Attribute the changes until the end of the transaction or savepoint to the rule.
    async fn set(&self, conn: &mut PgConnection) -> Result<(), sqlx::Error> {
        let origin = serde_json::json!({
            "rule_id": self.rule_id, "cascade_id": self.cascade_id, "depth": self.depth,
        });
        sqlx::query("SELECT set_config('kinet.automation', $1, TRUE)")
            .bind(origin.to_string())
            .execute(conn)
            .await?;
        Ok(())
    }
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
