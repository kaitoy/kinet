//! Daily deletion of rows that are past their retention period.

use std::time::Duration;

use sqlx::{PgConnection, PgPool};

/// PostgreSQL session-level advisory lock key (`0x6b696e65745f6e72` = `"kinet_nr"`).
pub const RETENTION_ADVISORY_LOCK_ID: i64 = 0x6b69_6e65_745f_6e72;

/// Days that entries of the alert ingestion log are kept.
const ALERT_LOG_RETENTION_DAYS: i64 = 30;
/// Days that entries of the automation execution log are kept.
const AUTOMATION_LOG_RETENTION_DAYS: i64 = 90;

const RETENTION_INTERVAL_SECS: u64 = 86_400;
const DELETE_BATCH_SIZE: u64 = 5_000;

/// Summary of a single retention sweep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetentionStats {
    /// Whether this instance acquired the advisory lock and ran cleanup.
    pub acquired_lock: bool,
    /// Number of expired `notifications` rows deleted.
    pub deleted_notifications: u64,
    /// Number of expired `alert_ingest_logs` rows deleted.
    pub deleted_alert_logs: u64,
    /// Number of expired `automation_executions` rows deleted.
    pub deleted_automation_executions: u64,
}

/// Delete the rows of `table` whose `time_column` is more than `days` ago, in batches that stay below the
/// statement timeout. Returns how many there were.
async fn delete_expired(
    conn: &mut PgConnection,
    table: &'static str,
    time_column: &'static str,
    days: i64,
) -> Result<u64, sqlx::Error> {
    let days = i32::try_from(days.max(1)).unwrap_or(i32::MAX);
    let sql = format!(
        "DELETE FROM {table}
         WHERE id IN (
             SELECT id
             FROM {table}
             WHERE {time_column} < NOW() - make_interval(days => $1)
             ORDER BY {time_column} ASC
             LIMIT $2
         )"
    );
    let mut total = 0;
    loop {
        let deleted = sqlx::query(&sql)
            .bind(days)
            .bind(DELETE_BATCH_SIZE as i64)
            .execute(&mut *conn)
            .await?
            .rows_affected();
        total += deleted;
        if deleted < DELETE_BATCH_SIZE {
            return Ok(total);
        }
    }
}

/// Delete in-app notifications older than `notification_retention_days` and old entries of the alert
/// ingestion and automation logs, guarded by a PostgreSQL session advisory lock so multiple API replicas do not
/// contend. A failure in one table does not keep the others from being cleaned.
pub async fn run_retention_sweep(
    pool: &PgPool,
    notification_retention_days: i64,
) -> Result<RetentionStats, sqlx::Error> {
    let mut conn = pool.acquire().await?;
    let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(RETENTION_ADVISORY_LOCK_ID)
        .fetch_one(&mut *conn)
        .await?;

    if !acquired {
        return Ok(RetentionStats {
            acquired_lock: false,
            deleted_notifications: 0,
            deleted_alert_logs: 0,
            deleted_automation_executions: 0,
        });
    }

    let notifications = delete_expired(
        &mut conn,
        "notifications",
        "created_at",
        notification_retention_days,
    )
    .await;
    let alert_logs = delete_expired(
        &mut conn,
        "alert_ingest_logs",
        "created_at",
        ALERT_LOG_RETENTION_DAYS,
    )
    .await;
    let automation_executions = delete_expired(
        &mut conn,
        "automation_executions",
        "executed_at",
        AUTOMATION_LOG_RETENTION_DAYS,
    )
    .await;

    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(RETENTION_ADVISORY_LOCK_ID)
        .execute(&mut *conn)
        .await;

    Ok(RetentionStats {
        acquired_lock: true,
        deleted_notifications: notifications?,
        deleted_alert_logs: alert_logs?,
        deleted_automation_executions: automation_executions?,
    })
}

/// Spawn a background Tokio task that runs [`run_retention_sweep`] once every 24 hours.
pub fn spawn_retention_scheduler(
    pool: PgPool,
    notification_retention_days: i64,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(RETENTION_INTERVAL_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            ticker.tick().await;
            match run_retention_sweep(&pool, notification_retention_days).await {
                Ok(stats) => {
                    if stats.acquired_lock {
                        tracing::info!(
                            deleted_notifications = stats.deleted_notifications,
                            deleted_alert_logs = stats.deleted_alert_logs,
                            deleted_automation_executions = stats.deleted_automation_executions,
                            notification_retention_days,
                            "daily retention sweep completed"
                        );
                    } else {
                        tracing::debug!(
                            "daily retention sweep skipped: advisory lock held by another instance"
                        );
                    }
                }
                Err(sqlx::Error::PoolClosed) => {
                    tracing::debug!("retention scheduler stopping because database pool closed");
                    break;
                }
                Err(err) => {
                    tracing::warn!(error = ?err, "daily retention sweep failed");
                }
            }
        }
    })
}
