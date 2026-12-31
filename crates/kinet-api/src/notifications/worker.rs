//! HA-safe background outbound email delivery worker backed by `notification_outbox`.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use rand::Rng;
use serde_json::Value;
use sqlx::PgPool;
use tokio::sync::watch;
use uuid::Uuid;

use crate::auth::Role;
use crate::config::EmailWorkerConfig;
use crate::crypto::SecretCipher;
use crate::notifications::smtp::{
    resolve_smtp_config, EmailSendError, EmailSender, OutboundEmailMessage, SmtpResolveState,
};
use crate::notifications::{NotificationType, RequesterRequirement};
use crate::portal::routes::portal_access_predicate;

/// PostgreSQL session-level advisory lock key (`0x6b696e65745f656d` = `"kinet_em"`).
pub const EMAIL_WORKER_ADVISORY_LOCK_ID: i64 = 0x6b69_6e65_745f_656d;

/// Lease duration in seconds applied to claimed `notification_outbox` rows.
pub const EMAIL_OUTBOX_LEASE_SECS: f64 = 900.0;

const MAX_ERROR_CHARS: usize = 1000;
const MAX_BACKOFF_SECS: f64 = 3600.0;
const BASE_BACKOFF_SECS: f64 = 15.0;
const MAX_BACKOFF_EXPONENT: i32 = 20;
const INELIGIBLE_RECIPIENT_ERROR: &str = "recipient no longer eligible";

/// Compute the exponential retry backoff delay in seconds with ±20% jitter.
///
/// Formula: `min(15.0 * 2^attempts, 3600.0) * (0.8 + 0.4 * clamped_sample)`.
pub fn backoff_delay_secs(attempts: i32, jitter_sample_0_to_1: f64) -> f64 {
    let exponent = attempts.clamp(0, MAX_BACKOFF_EXPONENT);
    let base = (BASE_BACKOFF_SECS * 2.0_f64.powi(exponent)).min(MAX_BACKOFF_SECS);
    let clamped_sample = if jitter_sample_0_to_1.is_finite() {
        jitter_sample_0_to_1.clamp(0.0, 1.0)
    } else {
        0.5
    };
    base * (0.8 + 0.4 * clamped_sample)
}

#[derive(Debug, sqlx::FromRow)]
struct EligibilityRow {
    role: String,
    is_active: bool,
    email_verified: bool,
    email_matches: bool,
    portal_accessible: bool,
    is_approver: bool,
}

/// Check whether an outbox recipient is currently eligible to receive the given notification type
/// at the stored `expected_recipient` email address.
///
/// Rules:
/// - `recipient_user_id == None` (deleted account) is never eligible.
/// - Missing or deactivated (`is_active = FALSE`) users, and users of a disabled tenant, are never eligible.
/// - Unverified accounts (`email_verified_at IS NULL`) are never eligible for outbound email.
/// - Accounts whose current `users.email` no longer matches `expected_recipient` (case-insensitive, trimmed)
///   are never eligible, preventing stale queued or dead-letter mail from reaching a replaced mailbox.
/// - Invalid roles/notification types or event types disallowed for the user's role are rejected.
/// - For `requester` recipients, `ticket_id` must be `Some` and satisfy `portal_access_predicate`;
///   approval requests instead need a pending approval step of an open ticket that names them.
///
/// Reused by both the delivery worker's send-time guard and admin dead-letter manual retry.
pub async fn is_outbox_recipient_eligible<'e, E: sqlx::PgExecutor<'e>>(
    executor: E,
    recipient_user_id: Option<Uuid>,
    ticket_id: Option<Uuid>,
    notification_type: &str,
    expected_recipient: &str,
) -> Result<bool, sqlx::Error> {
    let Some(user_id) = recipient_user_id else {
        return Ok(false);
    };
    let Ok(parsed_type) = NotificationType::parse(notification_type) else {
        return Ok(false);
    };
    let normalized_expected = expected_recipient.trim();
    if normalized_expected.is_empty() {
        return Ok(false);
    }

    let portal_predicate = portal_access_predicate("t", 1);
    let query = format!(
        "SELECT
             u.role,
             u.is_active AND tn.is_active AS is_active,
             u.email_verified_at IS NOT NULL AS email_verified,
             lower(trim(u.email)) = lower(trim($3)) AS email_matches,
             CASE
                 WHEN $2::uuid IS NULL THEN FALSE
                 ELSE EXISTS (
                     SELECT 1
                     FROM tickets t
                     WHERE t.id = $2
                       AND {portal_predicate}
                 )
             END AS portal_accessible,
             EXISTS (
                 SELECT 1
                 FROM ticket_approvals a
                 JOIN ticket_approval_decisions d ON d.approval_id = a.id
                 JOIN tickets t ON t.id = a.ticket_id
                 WHERE a.ticket_id = $2 AND a.status = 'pending' AND d.approver_id = u.id
                   AND t.closed_at IS NULL
             ) AS is_approver
         FROM users u
         JOIN tenants tn ON tn.id = u.tenant_id
         WHERE u.id = $1"
    );

    let Some(row) = sqlx::query_as::<_, EligibilityRow>(&query)
        .bind(user_id)
        .bind(ticket_id)
        .bind(normalized_expected)
        .fetch_optional(executor)
        .await?
    else {
        return Ok(false);
    };

    if !row.is_active || !row.email_verified || !row.email_matches {
        return Ok(false);
    }

    let Ok(role) = Role::parse(&row.role) else {
        return Ok(false);
    };
    if !parsed_type.is_allowed_for_role(role) {
        return Ok(false);
    }

    if role == Role::Requester {
        return Ok(match parsed_type.requester_requirement() {
            Some(RequesterRequirement::TicketAccess) => {
                ticket_id.is_some() && row.portal_accessible
            }
            Some(RequesterRequirement::Approver) => ticket_id.is_some() && row.is_approver,
            None => false,
        });
    }

    Ok(true)
}

#[derive(Debug, sqlx::FromRow)]
struct ClaimedOutboxRow {
    id: Uuid,
    ticket_id: Option<Uuid>,
    recipient_user_id: Option<Uuid>,
    notification_type: String,
    recipient: String,
    subject: Option<String>,
    payload: Value,
    attempts: i32,
    max_attempts: i32,
    next_attempt_at: DateTime<Utc>,
    created_at: DateTime<Utc>,
    tenant_rank: i64,
}

/// Single-sender HA-safe worker that drains `notification_outbox` (`channel = 'email'`).
#[derive(Clone)]
pub struct EmailQueueWorker {
    pool: PgPool,
    config: EmailWorkerConfig,
    cipher: Arc<SecretCipher>,
    sender: Arc<dyn EmailSender>,
    pace_enabled: bool,
}

impl EmailQueueWorker {
    /// Construct a new email delivery worker with pacing enabled.
    pub fn new(
        pool: PgPool,
        config: EmailWorkerConfig,
        cipher: Arc<SecretCipher>,
        sender: Arc<dyn EmailSender>,
    ) -> Self {
        Self {
            pool,
            config,
            cipher,
            sender,
            pace_enabled: true,
        }
    }

    /// Return a copy of this worker with inter-message send pacing disabled (for tests).
    pub fn with_pacing_disabled(mut self) -> Self {
        self.pace_enabled = false;
        self
    }

    /// Execute a single drain pass: reclaim expired leases, resolve SMTP config, claim and
    /// deliver a due batch, and purge expired `sent` rows.
    ///
    /// Returns the number of emails successfully delivered in this pass.
    pub async fn run_once(&self) -> Result<usize, anyhow::Error> {
        let (_tx, mut shutdown) = watch::channel(false);
        self.run_once_with_shutdown(&mut shutdown).await
    }

    /// Execute a single drain pass while observing `shutdown`.
    ///
    /// On shutdown, pacing is interrupted immediately and any remaining unattempted claimed rows
    /// are released back to `pending` without incrementing `attempts`. While actively draining a
    /// long batch, leases on remaining unattempted rows are renewed whenever more than one third
    /// of [`EMAIL_OUTBOX_LEASE_SECS`] has elapsed since claim or the previous renewal.
    ///
    /// Returns the number of emails successfully delivered in this pass.
    pub async fn run_once_with_shutdown(
        &self,
        shutdown: &mut watch::Receiver<bool>,
    ) -> Result<usize, anyhow::Error> {
        let reclaimed = self.reclaim_expired_leases().await?;
        if reclaimed > 0 {
            tracing::warn!(reclaimed, "reclaimed expired email outbox leases");
        }

        let smtp_config = match resolve_smtp_config(&self.pool, &self.cipher).await? {
            SmtpResolveState::Disabled => return Ok(0),
            SmtpResolveState::Undecryptable => return Ok(0),
            SmtpResolveState::Ready(cfg) => cfg,
        };

        let mut claimed = self.claim_due_batch().await?;
        if claimed.is_empty() {
            self.purge_sent().await?;
            return Ok(0);
        }

        let mut last_lease_renewal = tokio::time::Instant::now();
        claimed.sort_by_key(|row| (row.tenant_rank, row.next_attempt_at, row.created_at, row.id));

        let mut eligible = Vec::with_capacity(claimed.len());
        let mut claimed_iter = claimed.into_iter();
        while let Some(row) = claimed_iter.next() {
            if *shutdown.borrow() {
                let mut remaining_ids = Vec::with_capacity(eligible.len() + 1 + claimed_iter.len());
                remaining_ids.extend(eligible.iter().map(|r: &ClaimedOutboxRow| r.id));
                remaining_ids.push(row.id);
                remaining_ids.extend(claimed_iter.map(|r| r.id));
                self.release_claimed_rows(&remaining_ids).await?;
                return Ok(0);
            }

            let is_eligible = is_outbox_recipient_eligible(
                &self.pool,
                row.recipient_user_id,
                row.ticket_id,
                &row.notification_type,
                &row.recipient,
            )
            .await?;
            if is_eligible {
                eligible.push(row);
            } else {
                self.settle_ineligible(row.id).await?;
            }
        }

        if eligible.is_empty() {
            self.purge_sent().await?;
            return Ok(0);
        }

        if *shutdown.borrow() {
            let remaining_ids: Vec<Uuid> = eligible.iter().map(|r| r.id).collect();
            self.release_claimed_rows(&remaining_ids).await?;
            return Ok(0);
        }

        let session = match self.sender.open_session(&smtp_config).await {
            Ok(session) => session,
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    count = eligible.len(),
                    "failed to open SMTP session; settling claimed email outbox batch"
                );
                let mut first_db_err: Option<sqlx::Error> = None;
                for row in eligible {
                    if let Err(db_err) = self
                        .settle_failure(row.id, row.attempts, row.max_attempts, &err)
                        .await
                    {
                        if first_db_err.is_none() {
                            first_db_err = Some(db_err);
                        }
                    }
                }
                if let Some(db_err) = first_db_err {
                    return Err(db_err.into());
                }
                self.purge_sent().await?;
                return Ok(0);
            }
        };

        if *shutdown.borrow() {
            let remaining_ids: Vec<Uuid> = eligible.iter().map(|r| r.id).collect();
            self.release_claimed_rows(&remaining_ids).await?;
            return Ok(0);
        }

        let pace_delay = pace_delay_duration(self.config.rate_per_second);
        let lease_renewal_interval = Duration::from_secs_f64(EMAIL_OUTBOX_LEASE_SECS / 3.0);
        let mut sent_count = 0_usize;

        for idx in 0..eligible.len() {
            if *shutdown.borrow() {
                let remaining_ids: Vec<Uuid> = eligible[idx..].iter().map(|r| r.id).collect();
                self.release_claimed_rows(&remaining_ids).await?;
                return Ok(sent_count);
            }

            if self.pace_enabled {
                if wait_or_shutdown(shutdown, pace_delay).await {
                    let remaining_ids: Vec<Uuid> = eligible[idx..].iter().map(|r| r.id).collect();
                    self.release_claimed_rows(&remaining_ids).await?;
                    return Ok(sent_count);
                }
                let still_eligible = is_outbox_recipient_eligible(
                    &self.pool,
                    eligible[idx].recipient_user_id,
                    eligible[idx].ticket_id,
                    &eligible[idx].notification_type,
                    &eligible[idx].recipient,
                )
                .await?;
                if !still_eligible {
                    self.settle_ineligible(eligible[idx].id).await?;
                    continue;
                }
            }

            if last_lease_renewal.elapsed() > lease_renewal_interval {
                let remaining_ids: Vec<Uuid> = eligible[idx..].iter().map(|r| r.id).collect();
                self.renew_claimed_leases(&remaining_ids).await?;
                last_lease_renewal = tokio::time::Instant::now();
            }

            if *shutdown.borrow() {
                let remaining_ids: Vec<Uuid> = eligible[idx..].iter().map(|r| r.id).collect();
                self.release_claimed_rows(&remaining_ids).await?;
                return Ok(sent_count);
            }

            let row = &eligible[idx];
            let message = build_outbound_message(row);
            match session.send(&message).await {
                Ok(()) => {
                    self.settle_sent(row.id).await?;
                    sent_count += 1;
                }
                Err(err) => {
                    self.settle_failure(row.id, row.attempts, row.max_attempts, &err)
                        .await?;
                }
            }
        }

        self.purge_sent().await?;
        Ok(sent_count)
    }

    /// Acquire the PostgreSQL session advisory lock and drain continuously until `shutdown` fires.
    pub async fn run_forever(&self, mut shutdown: watch::Receiver<bool>) {
        let poll_interval = poll_interval_duration(self.config.poll_interval_secs);

        loop {
            if *shutdown.borrow() {
                break;
            }

            let mut lock_conn = match self.pool.acquire().await {
                Ok(conn) => conn,
                Err(sqlx::Error::PoolClosed) => {
                    tracing::debug!("email worker stopping because database pool closed");
                    break;
                }
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "email worker failed to acquire connection for advisory lock"
                    );
                    if wait_or_shutdown(&mut shutdown, poll_interval).await {
                        break;
                    }
                    continue;
                }
            };

            let acquired = match sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_lock($1)")
                .bind(EMAIL_WORKER_ADVISORY_LOCK_ID)
                .fetch_one(&mut *lock_conn)
                .await
            {
                Ok(val) => val,
                Err(sqlx::Error::PoolClosed) => {
                    tracing::debug!("email worker stopping because database pool closed");
                    break;
                }
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "email worker failed to execute pg_try_advisory_lock"
                    );
                    drop(lock_conn);
                    if wait_or_shutdown(&mut shutdown, poll_interval).await {
                        break;
                    }
                    continue;
                }
            };

            if !acquired {
                drop(lock_conn);
                tracing::debug!("email worker standby: advisory lock held by another replica");
                if wait_or_shutdown(&mut shutdown, poll_interval).await {
                    break;
                }
                continue;
            }

            tracing::info!("email worker acquired advisory lock and started draining");

            let mut lost_lock_connection = false;
            let mut pool_closed = false;

            loop {
                if *shutdown.borrow() {
                    break;
                }

                if let Err(err) = sqlx::query("SELECT 1").execute(&mut *lock_conn).await {
                    tracing::warn!(
                        error = %err,
                        "email worker lost advisory lock connection; releasing and retrying"
                    );
                    lost_lock_connection = true;
                    break;
                }

                match self.run_once_with_shutdown(&mut shutdown).await {
                    Ok(sent) if sent > 0 => {
                        tracing::info!(sent, "email worker drain pass delivered messages");
                    }
                    Ok(_) => {}
                    Err(err) => {
                        if err
                            .downcast_ref::<sqlx::Error>()
                            .is_some_and(|e| matches!(e, sqlx::Error::PoolClosed))
                        {
                            tracing::debug!("email worker stopping because database pool closed");
                            pool_closed = true;
                            lost_lock_connection = true;
                            break;
                        }
                        tracing::warn!(error = %err, "email worker drain pass failed");
                    }
                }

                if wait_or_shutdown(&mut shutdown, poll_interval).await {
                    break;
                }
            }

            if lost_lock_connection {
                let _ = lock_conn.close().await;
                if pool_closed || *shutdown.borrow() {
                    break;
                }
                continue;
            }

            match sqlx::query("SELECT pg_advisory_unlock($1)")
                .bind(EMAIL_WORKER_ADVISORY_LOCK_ID)
                .execute(&mut *lock_conn)
                .await
            {
                Ok(_) => {
                    tracing::debug!("email worker released advisory lock");
                }
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "email worker failed to unlock advisory lock; closing connection"
                    );
                    let _ = lock_conn.close().await;
                }
            }

            if *shutdown.borrow() {
                break;
            }
        }
    }

    async fn reclaim_expired_leases(&self) -> Result<u64, sqlx::Error> {
        let rows = sqlx::query(
            "UPDATE notification_outbox
             SET status = 'pending',
                 lease_expires_at = NULL,
                 updated_at = NOW()
             WHERE channel = 'email'
               AND status = 'sending'
               AND lease_expires_at IS NOT NULL
               AND lease_expires_at < NOW()",
        )
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(rows)
    }

    async fn claim_due_batch(&self) -> Result<Vec<ClaimedOutboxRow>, sqlx::Error> {
        let batch_size = self.config.batch_size.clamp(1, 500);
        sqlx::query_as::<_, ClaimedOutboxRow>(
            "WITH ranked AS (
                 SELECT
                     id,
                     ROW_NUMBER() OVER (
                         PARTITION BY tenant_id
                         ORDER BY next_attempt_at ASC, created_at ASC, id ASC
                     ) AS tenant_rank,
                     next_attempt_at,
                     created_at
                 FROM notification_outbox
                 WHERE channel = 'email'
                   AND status = 'pending'
                   AND next_attempt_at <= NOW()
             ),
             due AS (
                 SELECT o.id, r.tenant_rank
                 FROM ranked r
                 JOIN notification_outbox o ON o.id = r.id
                 WHERE o.channel = 'email'
                   AND o.status = 'pending'
                   AND o.next_attempt_at <= NOW()
                 ORDER BY r.tenant_rank ASC, r.next_attempt_at ASC, r.created_at ASC, r.id ASC
                 LIMIT $1
                 FOR UPDATE OF o SKIP LOCKED
             )
             UPDATE notification_outbox o
             SET status = 'sending',
                 lease_expires_at = NOW() + make_interval(secs => $2),
                 updated_at = NOW()
             FROM due
             WHERE o.id = due.id
             RETURNING
                 o.id,
                 o.ticket_id,
                 o.recipient_user_id,
                 o.notification_type,
                 o.recipient,
                 o.subject,
                 o.payload,
                 o.attempts,
                 o.max_attempts,
                 o.next_attempt_at,
                 o.created_at,
                 due.tenant_rank",
        )
        .bind(batch_size)
        .bind(EMAIL_OUTBOX_LEASE_SECS)
        .fetch_all(&self.pool)
        .await
    }

    async fn release_claimed_rows(&self, ids: &[Uuid]) -> Result<u64, sqlx::Error> {
        if ids.is_empty() {
            return Ok(0);
        }
        let released = sqlx::query(
            "UPDATE notification_outbox
             SET status = 'pending',
                 lease_expires_at = NULL,
                 updated_at = NOW()
             WHERE id = ANY($1)
               AND status = 'sending'",
        )
        .bind(ids)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if released > 0 {
            tracing::info!(
                released,
                "released unattempted email outbox rows back to pending on shutdown"
            );
        }
        Ok(released)
    }

    async fn renew_claimed_leases(&self, ids: &[Uuid]) -> Result<u64, sqlx::Error> {
        if ids.is_empty() {
            return Ok(0);
        }
        let renewed = sqlx::query(
            "UPDATE notification_outbox
             SET lease_expires_at = NOW() + make_interval(secs => $2),
                 updated_at = NOW()
             WHERE id = ANY($1)
               AND status = 'sending'",
        )
        .bind(ids)
        .bind(EMAIL_OUTBOX_LEASE_SECS)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if renewed < ids.len() as u64 {
            tracing::warn!(
                expected = ids.len(),
                renewed,
                "email outbox lease renewal affected fewer rows than expected"
            );
        }
        Ok(renewed)
    }

    async fn settle_sent(&self, id: Uuid) -> Result<(), sqlx::Error> {
        let rows = sqlx::query(
            "UPDATE notification_outbox
             SET status = 'sent',
                 sent_at = NOW(),
                 attempts = attempts + 1,
                 lease_expires_at = NULL,
                 last_error = NULL,
                 updated_at = NOW()
             WHERE id = $1
               AND status = 'sending'",
        )
        .bind(id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if rows == 0 {
            tracing::warn!(
                outbox_id = %id,
                "settle_sent skipped because outbox row is no longer in sending status"
            );
        }
        Ok(())
    }

    async fn settle_ineligible(&self, id: Uuid) -> Result<(), sqlx::Error> {
        let rows = sqlx::query(
            "UPDATE notification_outbox
             SET status = 'failed',
                 attempts = attempts + 1,
                 lease_expires_at = NULL,
                 last_error = $2,
                 updated_at = NOW()
             WHERE id = $1
               AND status = 'sending'",
        )
        .bind(id)
        .bind(INELIGIBLE_RECIPIENT_ERROR)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if rows == 0 {
            tracing::warn!(
                outbox_id = %id,
                "settle_ineligible skipped because outbox row is no longer in sending status"
            );
        }
        Ok(())
    }

    async fn settle_failure(
        &self,
        id: Uuid,
        current_attempts: i32,
        max_attempts: i32,
        err: &EmailSendError,
    ) -> Result<(), sqlx::Error> {
        let next_attempts = current_attempts.saturating_add(1);
        let error_text = truncate_error(&err.reason);

        let rows = if err.permanent || next_attempts >= max_attempts {
            sqlx::query(
                "UPDATE notification_outbox
                 SET status = 'failed',
                     attempts = $2,
                     lease_expires_at = NULL,
                     last_error = $3,
                     updated_at = NOW()
                 WHERE id = $1
                   AND status = 'sending'",
            )
            .bind(id)
            .bind(next_attempts)
            .bind(error_text)
            .execute(&self.pool)
            .await?
            .rows_affected()
        } else {
            let delay_secs = {
                let sample = rand::thread_rng().gen_range(0.0..=1.0);
                backoff_delay_secs(current_attempts, sample)
            };
            sqlx::query(
                "UPDATE notification_outbox
                 SET status = 'pending',
                     attempts = $2,
                     lease_expires_at = NULL,
                     last_error = $3,
                     next_attempt_at = NOW() + make_interval(secs => $4),
                     updated_at = NOW()
                 WHERE id = $1
                   AND status = 'sending'",
            )
            .bind(id)
            .bind(next_attempts)
            .bind(error_text)
            .bind(delay_secs)
            .execute(&self.pool)
            .await?
            .rows_affected()
        };

        if rows == 0 {
            tracing::warn!(
                outbox_id = %id,
                "settle_failure skipped because outbox row is no longer in sending status"
            );
        }

        Ok(())
    }

    async fn purge_sent(&self) -> Result<u64, sqlx::Error> {
        let retention_days = self.config.sent_retention_days.max(1);
        let deleted = sqlx::query(
            "DELETE FROM notification_outbox
             WHERE channel = 'email'
               AND status = 'sent'
               AND sent_at IS NOT NULL
               AND sent_at < NOW() - make_interval(days => $1)",
        )
        .bind(retention_days)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if deleted > 0 {
            tracing::debug!(
                deleted,
                retention_days,
                "purged expired sent email outbox rows"
            );
        }
        Ok(deleted)
    }
}

/// Spawn [`EmailQueueWorker::run_forever`] as a background Tokio task controlled by a shutdown channel.
pub fn spawn_email_worker(
    pool: PgPool,
    config: EmailWorkerConfig,
    cipher: Arc<SecretCipher>,
    sender: Arc<dyn EmailSender>,
) -> (watch::Sender<bool>, tokio::task::JoinHandle<()>) {
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let worker = EmailQueueWorker::new(pool, config, cipher, sender);
    let handle = tokio::spawn(async move {
        worker.run_forever(shutdown_rx).await;
    });
    (shutdown_tx, handle)
}

fn build_outbound_message(row: &ClaimedOutboxRow) -> OutboundEmailMessage {
    let body = row
        .payload
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let message_id = optional_payload_string(&row.payload, "message_id");
    let in_reply_to = optional_payload_string(&row.payload, "in_reply_to");
    let references = row
        .payload
        .get("references")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();

    OutboundEmailMessage {
        to: row.recipient.clone(),
        subject: row.subject.clone().unwrap_or_default(),
        body,
        message_id,
        in_reply_to,
        references,
    }
}

fn optional_payload_string(payload: &Value, key: &str) -> Option<String> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn truncate_error(raw: &str) -> String {
    let mut chars = raw.chars();
    let prefix: String = chars.by_ref().take(MAX_ERROR_CHARS - 1).collect();
    if let Some(next_char) = chars.next() {
        if chars.next().is_some() {
            format!("{prefix}…")
        } else {
            format!("{prefix}{next_char}")
        }
    } else {
        prefix
    }
}

fn pace_delay_duration(rate_per_second: f64) -> Duration {
    let rate = if rate_per_second.is_finite() {
        rate_per_second.clamp(0.05, 100.0)
    } else {
        5.0
    };
    Duration::from_secs_f64(1.0 / rate)
}

fn poll_interval_duration(poll_interval_secs: f64) -> Duration {
    let secs = if poll_interval_secs.is_finite() {
        poll_interval_secs.clamp(0.5, 300.0)
    } else {
        5.0
    };
    Duration::from_secs_f64(secs)
}

async fn wait_or_shutdown(shutdown: &mut watch::Receiver<bool>, duration: Duration) -> bool {
    if *shutdown.borrow() {
        return true;
    }
    tokio::select! {
        _ = tokio::time::sleep(duration) => false,
        changed = shutdown.changed() => {
            match changed {
                Ok(()) => *shutdown.borrow(),
                Err(_) => true,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_delay_doubles_and_caps_at_one_hour_with_jitter() {
        const TOL: f64 = 1e-9;
        assert!((backoff_delay_secs(0, 0.0) - 12.0).abs() < TOL);
        assert!((backoff_delay_secs(0, 0.5) - 15.0).abs() < TOL);
        assert!((backoff_delay_secs(0, 1.0) - 18.0).abs() < TOL);

        assert!((backoff_delay_secs(1, 0.0) - 24.0).abs() < TOL);
        assert!((backoff_delay_secs(1, 1.0) - 36.0).abs() < TOL);

        assert!((backoff_delay_secs(10, 0.0) - 2880.0).abs() < TOL);
        assert!((backoff_delay_secs(10, 1.0) - 4320.0).abs() < TOL);

        // Negative and extreme inputs must clamp cleanly without overflow or NaN.
        assert!((backoff_delay_secs(-5, -2.0) - 12.0).abs() < TOL);
        assert!((backoff_delay_secs(i32::MAX, 5.0) - 4320.0).abs() < TOL);
        assert!((backoff_delay_secs(0, f64::NAN) - 15.0).abs() < TOL);
        assert!((backoff_delay_secs(0, f64::INFINITY) - 15.0).abs() < TOL);
    }

    #[test]
    fn truncate_error_preserves_multibyte_boundaries_and_caps_length() {
        assert_eq!(truncate_error("short"), "short");
        let exact = "あ".repeat(1000);
        assert_eq!(truncate_error(&exact), exact);
        let over = "あ".repeat(1001);
        let truncated = truncate_error(&over);
        assert_eq!(truncated.chars().count(), 1000);
        assert!(truncated.ends_with('…'));
    }
}
