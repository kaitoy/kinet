//! Lease-based background garbage collection for expired multipart attachment upload sessions.
//!
//! Each sweep uses a short `FOR UPDATE SKIP LOCKED` claim transaction so no PostgreSQL lock or
//! connection is ever held across object-storage `abort_multipart` network I/O.

use std::sync::Arc;
use std::time::Duration;

use object_store::path::Path as StorePath;
use sqlx::PgPool;
use uuid::Uuid;

use super::AttachmentStore;

const GC_INTERVAL_SECS: u64 = 15 * 60;
const GC_BATCH_LIMIT: i64 = 100;

/// Summary of a single expired multipart upload garbage-collection sweep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UploadGcStats {
    /// Number of expired, unleased sessions claimed for cleanup.
    pub claimed: u64,
    /// Number of claimed sessions successfully aborted (or already absent) and deleted.
    pub cleaned: u64,
    /// Number of claimed sessions whose abort failed and were left for retry after lease expiry.
    pub failed: u64,
}

/// Abort and delete expired, unleased multipart upload sessions in a single bounded batch.
///
/// The sweep executes in three phases:
/// 1. Claim up to 100 expired rows under `FOR UPDATE SKIP LOCKED` with a 5-minute lease and commit.
/// 2. Call `abort_multipart` on object storage with no database transaction held.
/// 3. Delete rows whose multipart uploads were aborted or already missing.
pub async fn run_upload_gc_sweep(
    pool: &PgPool,
    store: &Arc<dyn AttachmentStore>,
) -> Result<UploadGcStats, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let claimed_rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        "WITH candidates AS (
             SELECT id
             FROM attachment_upload_sessions
             WHERE expires_at < NOW()
               AND (gc_claimed_until IS NULL OR gc_claimed_until < NOW())
             ORDER BY expires_at ASC
             LIMIT $1
             FOR UPDATE SKIP LOCKED
         )
         UPDATE attachment_upload_sessions s
         SET gc_claimed_until = NOW() + INTERVAL '5 minutes'
         FROM candidates c
         WHERE s.id = c.id
         RETURNING s.id, s.storage_key, s.multipart_upload_id",
    )
    .bind(GC_BATCH_LIMIT)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let claimed = claimed_rows.len() as u64;
    if claimed_rows.is_empty() {
        return Ok(UploadGcStats {
            claimed: 0,
            cleaned: 0,
            failed: 0,
        });
    }

    let mut cleaned_ids = Vec::with_capacity(claimed_rows.len());
    let mut failed: u64 = 0;

    for (id, storage_key, multipart_upload_id) in claimed_rows {
        let path = StorePath::from(storage_key.as_str());
        match store.abort_multipart(&path, &multipart_upload_id).await {
            Ok(()) => {
                cleaned_ids.push(id);
            }
            Err(err) if is_missing_upload_error(&err) => {
                cleaned_ids.push(id);
            }
            Err(err) => {
                tracing::warn!(
                    error = ?err,
                    upload_id = %id,
                    storage_key,
                    "failed to abort expired multipart upload; leaving session for retry"
                );
                failed += 1;
            }
        }
    }

    let cleaned = if !cleaned_ids.is_empty() {
        sqlx::query("DELETE FROM attachment_upload_sessions WHERE id = ANY($1)")
            .bind(&cleaned_ids)
            .execute(pool)
            .await?
            .rows_affected()
    } else {
        0
    };

    Ok(UploadGcStats {
        claimed,
        cleaned,
        failed,
    })
}

/// Return `true` when `abort_multipart` or `complete_multipart` reports that the upload no longer exists.
///
/// S3-compatible backends return `Error::NotFound` for HTTP 404 (`NoSuchUpload`), whereas
/// `object_store::memory::InMemory` wraps its private `UploadNotFound` error in `Error::Generic`.
pub(super) fn is_missing_upload_error(err: &object_store::Error) -> bool {
    match err {
        object_store::Error::NotFound { .. } => true,
        object_store::Error::Generic { store, source } if *store == "InMemory" => {
            source.to_string().starts_with("MultipartUpload not found:")
        }
        _ => false,
    }
}

/// Spawn a background Tokio task that runs `run_upload_gc_sweep` every 15 minutes.
pub fn spawn_upload_gc_scheduler(
    pool: PgPool,
    store: Arc<dyn AttachmentStore>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(GC_INTERVAL_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            ticker.tick().await;
            match run_upload_gc_sweep(&pool, &store).await {
                Ok(stats) => {
                    if stats.claimed > 0 {
                        tracing::info!(
                            claimed = stats.claimed,
                            cleaned = stats.cleaned,
                            failed = stats.failed,
                            "expired multipart upload GC sweep completed"
                        );
                    } else {
                        tracing::debug!(
                            "expired multipart upload GC sweep found no sessions to clean"
                        );
                    }
                }
                Err(sqlx::Error::PoolClosed) => {
                    tracing::debug!("upload GC scheduler stopping because database pool closed");
                    break;
                }
                Err(err) => {
                    tracing::warn!(error = ?err, "expired multipart upload GC sweep failed");
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_upload_error_matches_not_found_and_in_memory_only() {
        let not_found = object_store::Error::NotFound {
            path: "tickets/t/a".to_string(),
            source: Box::new(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "NoSuchUpload",
            )),
        };
        assert!(is_missing_upload_error(&not_found));

        let mem_missing = object_store::Error::Generic {
            store: "InMemory",
            source: Box::new(std::io::Error::other("MultipartUpload not found: abc")),
        };
        assert!(is_missing_upload_error(&mem_missing));

        let s3_generic = object_store::Error::Generic {
            store: "S3",
            source: Box::new(std::io::Error::other("MultipartUpload not found: abc")),
        };
        assert!(!is_missing_upload_error(&s3_generic));

        let mem_other = object_store::Error::Generic {
            store: "InMemory",
            source: Box::new(std::io::Error::other("transient failure")),
        };
        assert!(!is_missing_upload_error(&mem_other));
    }
}
