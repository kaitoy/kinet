//! Scheduled retention cleanup for aged in-app rows in the `notifications` table.

use std::time::Duration;

use sqlx::PgPool;

use crate::alerts::purge_ingest_logs;

/// PostgreSQL transaction-level advisory lock key (`0x6b696e65745f6e72` = `"kinet_nr"`).
pub const NOTIFICATION_RETENTION_ADVISORY_LOCK_ID: i64 = 0x6b69_6e65_745f_6e72;

const RETENTION_INTERVAL_SECS: u64 = 86_400;
const DELETE_BATCH_SIZE: i64 = 5_000;
const MAX_BATCHES_PER_SWEEP: usize = 20;

/// Summary of a single in-app notification retention sweep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotificationRetentionStats {
    /// Whether this instance acquired the advisory lock and ran cleanup.
    pub acquired_lock: bool,
    /// Total number of expired `notifications` rows deleted across batches.
    pub deleted_notifications: u64,
}

/// Delete `notifications` rows older than `retention_days` in bounded batches guarded by
/// a PostgreSQL session advisory lock so multiple API replicas do not contend.
pub async fn run_notification_retention_sweep(
    pool: &PgPool,
    retention_days: i64,
) -> Result<NotificationRetentionStats, sqlx::Error> {
    let mut conn = pool.acquire().await?;
    let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(NOTIFICATION_RETENTION_ADVISORY_LOCK_ID)
        .fetch_one(&mut *conn)
        .await?;

    if !acquired {
        return Ok(NotificationRetentionStats {
            acquired_lock: false,
            deleted_notifications: 0,
        });
    }

    let days = i32::try_from(retention_days.max(1)).unwrap_or(i32::MAX);
    let mut deleted_notifications = 0_u64;
    let mut sweep_err: Option<sqlx::Error> = None;

    for _ in 0..MAX_BATCHES_PER_SWEEP {
        match sqlx::query(
            "DELETE FROM notifications
             WHERE id IN (
                 SELECT id
                 FROM notifications
                 WHERE created_at < NOW() - make_interval(days => $1)
                 ORDER BY created_at ASC
                 LIMIT $2
             )",
        )
        .bind(days)
        .bind(DELETE_BATCH_SIZE)
        .execute(&mut *conn)
        .await
        {
            Ok(res) => {
                let batch_deleted = res.rows_affected();
                deleted_notifications = deleted_notifications.saturating_add(batch_deleted);
                if (batch_deleted as i64) < DELETE_BATCH_SIZE {
                    break;
                }
            }
            Err(err) => {
                sweep_err = Some(err);
                break;
            }
        }
    }

    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(NOTIFICATION_RETENTION_ADVISORY_LOCK_ID)
        .execute(&mut *conn)
        .await;

    if let Some(err) = sweep_err {
        return Err(err);
    }

    Ok(NotificationRetentionStats {
        acquired_lock: true,
        deleted_notifications,
    })
}

/// Spawn a background Tokio task that runs [`run_notification_retention_sweep`] and
/// [`purge_ingest_logs`] once every 24 hours.
pub fn spawn_notification_retention_scheduler(
    pool: PgPool,
    retention_days: i64,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(RETENTION_INTERVAL_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            ticker.tick().await;
            match purge_ingest_logs(&pool).await {
                Ok(deleted) => tracing::debug!(deleted, "purged old alert ingestion log entries"),
                Err(err) => {
                    tracing::warn!(error = ?err, "purging alert ingestion log entries failed");
                }
            }
            match run_notification_retention_sweep(&pool, retention_days).await {
                Ok(stats) => {
                    if stats.acquired_lock {
                        tracing::info!(
                            deleted_notifications = stats.deleted_notifications,
                            retention_days,
                            "daily notification retention sweep completed"
                        );
                    } else {
                        tracing::debug!(
                            "daily notification retention sweep skipped: advisory lock held by another instance"
                        );
                    }
                }
                Err(sqlx::Error::PoolClosed) => {
                    tracing::debug!(
                        "notification retention scheduler stopping because database pool closed"
                    );
                    break;
                }
                Err(err) => {
                    tracing::warn!(error = ?err, "daily notification retention sweep failed");
                }
            }
        }
    })
}
