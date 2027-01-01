use std::time::Duration;

use sqlx::PgPool;

/// PostgreSQL transaction-level advisory lock key (`0x6b696e65745f6172` = `"kinet_ar"`).
pub const ARCHIVE_ADVISORY_LOCK_ID: i64 = 7_739_836_486_043_099_506;

const ARCHIVE_INTERVAL_SECS: u64 = 86_400;

/// Summary of a single archive sweep execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveStats {
    pub acquired_lock: bool,
    pub archived_tickets: u64,
    pub archived_comments: u64,
    pub archived_links: u64,
    pub archived_attachments: u64,
    pub archived_watchers: u64,
    pub archived_approvals: u64,
}

/// Archive tickets closed longer than `retention_days`, along with their comments, attachments,
/// watchers, approvals, alerts, and fully-archived links, inside one transaction guarded by a PostgreSQL advisory lock.
///
/// Clears PostgreSQL's `statement_timeout` locally for the duration of the sweep transaction
/// (`SET LOCAL statement_timeout = 0`) so large multi-tenant sweeps are not canceled by
/// `DB_STATEMENT_TIMEOUT_MS`, while leaving the pooled connection's session timeout intact once
/// the transaction commits or rolls back.
pub async fn run_archive_sweep(
    pool: &PgPool,
    retention_days: i64,
) -> Result<ArchiveStats, sqlx::Error> {
    let mut tx = pool.begin().await?;

    // Override the pool's session statement_timeout for this transaction only so large archive
    // passes finish instead of timing out and rolling back on every scheduled run.
    sqlx::query("SET LOCAL statement_timeout = 0")
        .execute(&mut *tx)
        .await?;

    let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
        .bind(ARCHIVE_ADVISORY_LOCK_ID)
        .fetch_one(&mut *tx)
        .await?;

    if !acquired {
        tx.rollback().await?;
        return Ok(ArchiveStats {
            acquired_lock: false,
            archived_tickets: 0,
            archived_comments: 0,
            archived_links: 0,
            archived_attachments: 0,
            archived_watchers: 0,
            archived_approvals: 0,
        });
    }

    let days = i32::try_from(retention_days.max(0)).unwrap_or(i32::MAX);

    let archived_tickets = sqlx::query(
        "UPDATE tickets
         SET is_archived = TRUE
         WHERE is_archived = FALSE
           AND closed_at IS NOT NULL
           AND closed_at < NOW() - make_interval(days => $1)",
    )
    .bind(days)
    .execute(&mut *tx)
    .await?
    .rows_affected();

    let archived_comments = sqlx::query(
        "UPDATE ticket_comments
         SET is_archived = TRUE
         WHERE is_archived = FALSE
           AND ticket_id IN (SELECT id FROM tickets WHERE is_archived = TRUE)",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();

    // Only archive a link once BOTH endpoint tickets are archived so active tickets retain links.
    let archived_links = sqlx::query(
        "UPDATE ticket_links l
         SET is_archived = TRUE
         WHERE l.is_archived = FALSE
           AND EXISTS (
               SELECT 1 FROM tickets s
               WHERE s.id = l.source_ticket_id AND s.is_archived = TRUE
           )
           AND EXISTS (
               SELECT 1 FROM tickets t
               WHERE t.id = l.target_ticket_id AND t.is_archived = TRUE
           )",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();

    let archived_attachments = sqlx::query(
        "UPDATE ticket_attachments
         SET is_archived = TRUE
         WHERE is_archived = FALSE
           AND ticket_id IN (SELECT id FROM tickets WHERE is_archived = TRUE)",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();

    let archived_watchers = sqlx::query(
        "UPDATE ticket_watchers
         SET is_archived = TRUE
         WHERE is_archived = FALSE
           AND ticket_id IN (SELECT id FROM tickets WHERE is_archived = TRUE)",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();

    let archived_approvals = sqlx::query(
        "UPDATE ticket_approvals
         SET is_archived = TRUE
         WHERE is_archived = FALSE
           AND ticket_id IN (SELECT id FROM tickets WHERE is_archived = TRUE)",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();

    sqlx::query(
        "UPDATE ticket_external_refs
         SET is_archived = TRUE
         WHERE is_archived = FALSE
           AND ticket_id IN (SELECT id FROM tickets WHERE is_archived = TRUE)",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "UPDATE ticket_approval_decisions
         SET is_archived = TRUE
         WHERE is_archived = FALSE
           AND approval_id IN (SELECT id FROM ticket_approvals WHERE is_archived = TRUE)",
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(ArchiveStats {
        acquired_lock: true,
        archived_tickets,
        archived_comments,
        archived_links,
        archived_attachments,
        archived_watchers,
        archived_approvals,
    })
}

/// Spawn a background Tokio task that runs `run_archive_sweep` once every 24 hours.
pub fn spawn_archive_scheduler(pool: PgPool, retention_days: i64) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(ARCHIVE_INTERVAL_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            ticker.tick().await;
            match run_archive_sweep(&pool, retention_days).await {
                Ok(stats) => {
                    if stats.acquired_lock {
                        tracing::info!(
                            archived_tickets = stats.archived_tickets,
                            archived_comments = stats.archived_comments,
                            archived_links = stats.archived_links,
                            archived_attachments = stats.archived_attachments,
                            archived_watchers = stats.archived_watchers,
                            archived_approvals = stats.archived_approvals,
                            retention_days,
                            "daily archive sweep completed"
                        );
                    } else {
                        tracing::debug!(
                            "daily archive sweep skipped: advisory lock held by another instance"
                        );
                    }
                }
                Err(sqlx::Error::PoolClosed) => {
                    tracing::debug!("archive scheduler stopping because database pool closed");
                    break;
                }
                Err(err) => {
                    tracing::warn!(error = ?err, "daily archive sweep failed");
                }
            }
        }
    })
}
