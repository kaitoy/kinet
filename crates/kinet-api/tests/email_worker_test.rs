mod common;

use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, Utc};
use kinet_api::auth::Role;
use kinet_api::config::EmailWorkerConfig;
use kinet_api::crypto::SecretCipher;
use kinet_api::notifications::smtp::{
    update_smtp_settings, BoxFuture, EmailSendError, EmailSender, EmailSession,
    OutboundEmailMessage, PatchField, ResolvedSmtpConfig, SmtpSecurity, UpdateSmtpSettingsRequest,
};
use kinet_api::notifications::worker::{
    is_outbox_recipient_eligible, EmailQueueWorker, EMAIL_WORKER_ADVISORY_LOCK_ID,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio::sync::{watch, Notify};
use uuid::Uuid;

use common::{create_local_user, MockEmailSender};

async fn enable_smtp(pool: &PgPool, cipher: &SecretCipher) {
    update_smtp_settings(
        pool,
        cipher,
        UpdateSmtpSettingsRequest {
            enabled: Some(true),
            host: PatchField::Value("smtp.example.com".to_string()),
            port: Some(587),
            security: Some(SmtpSecurity::Starttls),
            username: PatchField::Value("mailer".to_string()),
            password: PatchField::Value("s3cret-smtp-pass".to_string()),
            from_email: PatchField::Value("noreply@example.com".to_string()),
            from_name: PatchField::Value("kinet ITSM".to_string()),
        },
        None,
        true,
    )
    .await
    .expect("enable smtp settings");
}

async fn insert_ticket(pool: &PgPool, ticket_type: &str, requester_id: Option<Uuid>) -> Uuid {
    let ticket_id = Uuid::now_v7();
    let key = format!("TST-{}", &Uuid::new_v4().simple().to_string()[..12]);
    let requester_email = requester_id.is_none().then_some("requester@example.com");
    sqlx::query(
        "INSERT INTO tickets (
             id, ticket_key, ticket_type, title, description, status, priority,
             requester_id, requester_email, tenant_id
         ) VALUES ($1, $2, $3, $4, $5, 'new', 'medium', $6, $7, '01950000-0000-7000-8000-000000000001')",
    )
    .bind(ticket_id)
    .bind(key)
    .bind(ticket_type)
    .bind("Email worker test ticket")
    .bind("Testing outbox delivery")
    .bind(requester_id)
    .bind(requester_email)
    .execute(pool)
    .await
    .expect("insert ticket");
    ticket_id
}

#[allow(clippy::too_many_arguments)]
async fn insert_outbox_row(
    pool: &PgPool,
    ticket_id: Option<Uuid>,
    recipient_user_id: Option<Uuid>,
    notification_type: &str,
    recipient: &str,
    subject: &str,
    payload: Value,
    status: &str,
    attempts: i32,
    max_attempts: i32,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO notification_outbox (
             id, channel, ticket_id, recipient_user_id, notification_type,
             recipient, subject, payload, status, attempts, max_attempts, tenant_id
         ) VALUES ($1, 'email', $2, $3, $4, $5, $6, $7, $8, $9, $10, '01950000-0000-7000-8000-000000000001')",
    )
    .bind(id)
    .bind(ticket_id)
    .bind(recipient_user_id)
    .bind(notification_type)
    .bind(recipient)
    .bind(subject)
    .bind(payload)
    .bind(status)
    .bind(attempts)
    .bind(max_attempts)
    .execute(pool)
    .await
    .expect("insert outbox row");
    id
}

#[derive(Debug, sqlx::FromRow)]
struct OutboxRowState {
    status: String,
    attempts: i32,
    next_attempt_at: DateTime<Utc>,
    lease_expires_at: Option<DateTime<Utc>>,
    last_error: Option<String>,
    sent_at: Option<DateTime<Utc>>,
}

async fn fetch_outbox_state(pool: &PgPool, id: Uuid) -> OutboxRowState {
    sqlx::query_as(
        "SELECT status, attempts, next_attempt_at, lease_expires_at, last_error, sent_at
         FROM notification_outbox
         WHERE id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .expect("fetch outbox state")
}

fn worker_config(max_attempts: i32, sent_retention_days: i32) -> EmailWorkerConfig {
    EmailWorkerConfig {
        in_process: false,
        rate_per_second: 100.0,
        batch_size: 20,
        poll_interval_secs: 0.5,
        max_attempts,
        sent_retention_days,
        ..Default::default()
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn delivers_pending_outbox_row_and_marks_sent(pool: PgPool) {
    let cipher = Arc::new(SecretCipher::for_test_ephemeral());
    enable_smtp(&pool, &cipher).await;

    let recipient_id = create_local_user(
        &pool,
        "ops@example.com",
        "Ops User",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_ticket(&pool, "incident", None).await;
    let outbox_id = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_assigned",
        "ops@example.com",
        "[INC-1] Assigned to you: Outage",
        json!({
            "body": "Please investigate immediately.",
            "message_id": "<notif-1@kinet.example.com>",
            "in_reply_to": "<ticket-1@kinet.example.com>",
            "references": ["<ticket-1@kinet.example.com>"],
            "ticket_key": "INC-1",
            "deep_link": "https://kinet.example.com/ops/tickets/1"
        }),
        "pending",
        0,
        9,
    )
    .await;

    let mock = Arc::new(MockEmailSender::new());
    let worker = EmailQueueWorker::new(
        pool.clone(),
        worker_config(9, 30),
        cipher,
        Arc::clone(&mock) as _,
    )
    .with_pacing_disabled();

    let delivered = worker.run_once().await.expect("run_once should succeed");
    assert_eq!(delivered, 1);

    let sent = mock.sent_messages();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].config.host, "smtp.example.com");
    assert_eq!(sent[0].config.password.as_deref(), Some("s3cret-smtp-pass"));
    assert_eq!(sent[0].message.to, "ops@example.com");
    assert_eq!(sent[0].message.subject, "[INC-1] Assigned to you: Outage");
    assert_eq!(sent[0].message.body, "Please investigate immediately.");
    assert_eq!(
        sent[0].message.message_id.as_deref(),
        Some("<notif-1@kinet.example.com>")
    );
    assert_eq!(
        sent[0].message.in_reply_to.as_deref(),
        Some("<ticket-1@kinet.example.com>")
    );
    assert_eq!(
        sent[0].message.references,
        vec!["<ticket-1@kinet.example.com>".to_string()]
    );

    let state = fetch_outbox_state(&pool, outbox_id).await;
    assert_eq!(state.status, "sent");
    assert_eq!(state.attempts, 1);
    assert!(state.sent_at.is_some());
    assert!(state.lease_expires_at.is_none());
    assert!(state.last_error.is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn retries_transient_error_until_max_attempts_then_dead_letters(pool: PgPool) {
    let cipher = Arc::new(SecretCipher::for_test_ephemeral());
    enable_smtp(&pool, &cipher).await;

    let recipient_id = create_local_user(
        &pool,
        "ops-retry@example.com",
        "Retry User",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_ticket(&pool, "incident", None).await;
    let outbox_id = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_assigned",
        "ops-retry@example.com",
        "[INC-2] Assigned",
        json!({ "body": "Body" }),
        "pending",
        0,
        2,
    )
    .await;

    let mock = Arc::new(MockEmailSender::new());
    mock.enqueue_send_error(EmailSendError {
        reason: "421 temporary failure".to_string(),
        permanent: false,
    });
    mock.enqueue_send_error(EmailSendError {
        reason: "450 mailbox busy".to_string(),
        permanent: false,
    });

    let worker = EmailQueueWorker::new(
        pool.clone(),
        worker_config(2, 30),
        cipher,
        Arc::clone(&mock) as _,
    )
    .with_pacing_disabled();

    let before_first = Utc::now();
    assert_eq!(worker.run_once().await.unwrap(), 0);
    let after_first = fetch_outbox_state(&pool, outbox_id).await;
    assert_eq!(after_first.status, "pending");
    assert_eq!(after_first.attempts, 1);
    assert!(after_first.next_attempt_at > before_first);
    assert!(after_first.lease_expires_at.is_none());
    assert_eq!(
        after_first.last_error.as_deref(),
        Some("421 temporary failure")
    );

    sqlx::query("UPDATE notification_outbox SET next_attempt_at = NOW() - INTERVAL '1 second' WHERE id = $1")
        .bind(outbox_id)
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(worker.run_once().await.unwrap(), 0);
    let after_second = fetch_outbox_state(&pool, outbox_id).await;
    assert_eq!(after_second.status, "failed");
    assert_eq!(after_second.attempts, 2);
    assert!(after_second.lease_expires_at.is_none());
    assert_eq!(after_second.last_error.as_deref(), Some("450 mailbox busy"));
}

#[sqlx::test(migrations = "./migrations")]
async fn permanent_error_dead_letters_on_first_attempt(pool: PgPool) {
    let cipher = Arc::new(SecretCipher::for_test_ephemeral());
    enable_smtp(&pool, &cipher).await;

    let recipient_id = create_local_user(
        &pool,
        "ops-perm@example.com",
        "Perm User",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_ticket(&pool, "incident", None).await;
    let outbox_id = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_assigned",
        "ops-perm@example.com",
        "[INC-3] Assigned",
        json!({ "body": "Body" }),
        "pending",
        0,
        9,
    )
    .await;

    let mock = Arc::new(MockEmailSender::new());
    mock.enqueue_send_error(EmailSendError {
        reason: "550 user unknown".to_string(),
        permanent: true,
    });

    let worker = EmailQueueWorker::new(
        pool.clone(),
        worker_config(9, 30),
        cipher,
        Arc::clone(&mock) as _,
    )
    .with_pacing_disabled();

    assert_eq!(worker.run_once().await.unwrap(), 0);
    let state = fetch_outbox_state(&pool, outbox_id).await;
    assert_eq!(state.status, "failed");
    assert_eq!(state.attempts, 1);
    assert!(state.lease_expires_at.is_none());
    assert_eq!(state.last_error.as_deref(), Some("550 user unknown"));
}

#[sqlx::test(migrations = "./migrations")]
async fn open_session_failure_settles_claimed_rows_without_leaving_sending(pool: PgPool) {
    let cipher = Arc::new(SecretCipher::for_test_ephemeral());
    enable_smtp(&pool, &cipher).await;

    let recipient_id = create_local_user(
        &pool,
        "ops-sess@example.com",
        "Session User",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_ticket(&pool, "incident", None).await;
    let row_a = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_assigned",
        "ops-sess@example.com",
        "[INC-4] A",
        json!({ "body": "A" }),
        "pending",
        0,
        3,
    )
    .await;
    let row_b = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_status_changed",
        "ops-sess@example.com",
        "[INC-4] B",
        json!({ "body": "B" }),
        "pending",
        0,
        1,
    )
    .await;

    let mock = Arc::new(MockEmailSender::new());
    mock.enqueue_open_session_error(EmailSendError {
        reason: "relay unreachable".to_string(),
        permanent: false,
    });

    let worker = EmailQueueWorker::new(
        pool.clone(),
        worker_config(3, 30),
        cipher,
        Arc::clone(&mock) as _,
    )
    .with_pacing_disabled();

    assert_eq!(worker.run_once().await.unwrap(), 0);
    let state_a = fetch_outbox_state(&pool, row_a).await;
    assert_eq!(state_a.status, "pending");
    assert_eq!(state_a.attempts, 1);
    assert!(state_a.lease_expires_at.is_none());
    assert_eq!(state_a.last_error.as_deref(), Some("relay unreachable"));

    let state_b = fetch_outbox_state(&pool, row_b).await;
    assert_eq!(state_b.status, "failed");
    assert_eq!(state_b.attempts, 1);
    assert!(state_b.lease_expires_at.is_none());
    assert_eq!(state_b.last_error.as_deref(), Some("relay unreachable"));
}

#[sqlx::test(migrations = "./migrations")]
async fn reclaims_expired_lease_without_incrementing_attempts(pool: PgPool) {
    let cipher = Arc::new(SecretCipher::for_test_ephemeral());
    enable_smtp(&pool, &cipher).await;

    let recipient_id = create_local_user(
        &pool,
        "ops-lease@example.com",
        "Lease User",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_ticket(&pool, "incident", None).await;
    let outbox_id = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_assigned",
        "ops-lease@example.com",
        "[INC-5] Expired lease",
        json!({ "body": "Recovered" }),
        "sending",
        0,
        9,
    )
    .await;
    sqlx::query("UPDATE notification_outbox SET lease_expires_at = NOW() - INTERVAL '10 seconds' WHERE id = $1")
        .bind(outbox_id)
        .execute(&pool)
        .await
        .unwrap();

    let mock = Arc::new(MockEmailSender::new());
    let worker = EmailQueueWorker::new(
        pool.clone(),
        worker_config(9, 30),
        cipher,
        Arc::clone(&mock) as _,
    )
    .with_pacing_disabled();

    assert_eq!(worker.run_once().await.unwrap(), 1);
    let state = fetch_outbox_state(&pool, outbox_id).await;
    assert_eq!(state.status, "sent");
    assert_eq!(state.attempts, 1);
    assert!(state.lease_expires_at.is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn advisory_lock_prevents_concurrent_active_senders(pool: PgPool) {
    let mut conn1 = pool.acquire().await.expect("acquire conn1");
    let mut conn2 = pool.acquire().await.expect("acquire conn2");

    let lock1: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(EMAIL_WORKER_ADVISORY_LOCK_ID)
        .fetch_one(&mut *conn1)
        .await
        .unwrap();
    assert!(lock1);

    let lock2_blocked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(EMAIL_WORKER_ADVISORY_LOCK_ID)
        .fetch_one(&mut *conn2)
        .await
        .unwrap();
    assert!(!lock2_blocked);

    let unlocked: bool = sqlx::query_scalar("SELECT pg_advisory_unlock($1)")
        .bind(EMAIL_WORKER_ADVISORY_LOCK_ID)
        .fetch_one(&mut *conn1)
        .await
        .unwrap();
    assert!(unlocked);

    let lock2_acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(EMAIL_WORKER_ADVISORY_LOCK_ID)
        .fetch_one(&mut *conn2)
        .await
        .unwrap();
    assert!(lock2_acquired);

    let _: bool = sqlx::query_scalar("SELECT pg_advisory_unlock($1)")
        .bind(EMAIL_WORKER_ADVISORY_LOCK_ID)
        .fetch_one(&mut *conn2)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn send_time_eligibility_guard_blocks_deactivated_demoted_and_deleted_recipient(
    pool: PgPool,
) {
    let cipher = Arc::new(SecretCipher::for_test_ephemeral());
    enable_smtp(&pool, &cipher).await;

    let demoted_user = create_local_user(
        &pool,
        "demoted@example.com",
        "Demoted User",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let deactivated_user = create_local_user(
        &pool,
        "deactivated@example.com",
        "Deactivated User",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_ticket(&pool, "inquiry", Some(demoted_user)).await;

    let row_demoted = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(demoted_user),
        "internal_comment_added",
        "demoted@example.com",
        "[INQ-1] Secret internal note",
        json!({ "body": "Internal only" }),
        "pending",
        0,
        9,
    )
    .await;
    let row_deactivated = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(deactivated_user),
        "public_comment_added",
        "deactivated@example.com",
        "[INQ-1] Comment",
        json!({ "body": "Public" }),
        "pending",
        0,
        9,
    )
    .await;
    let row_deleted = insert_outbox_row(
        &pool,
        Some(ticket_id),
        None,
        "public_comment_added",
        "deleted@example.com",
        "[INQ-1] Comment",
        json!({ "body": "Public" }),
        "pending",
        0,
        9,
    )
    .await;

    // Demote and deactivate directly in SQL to simulate races after enqueue.
    sqlx::query("UPDATE users SET role = 'requester' WHERE id = $1")
        .bind(demoted_user)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET is_active = FALSE WHERE id = $1")
        .bind(deactivated_user)
        .execute(&pool)
        .await
        .unwrap();

    assert!(!is_outbox_recipient_eligible(
        &pool,
        Some(demoted_user),
        Some(ticket_id),
        "internal_comment_added",
        "demoted@example.com"
    )
    .await
    .unwrap());
    assert!(is_outbox_recipient_eligible(
        &pool,
        Some(demoted_user),
        Some(ticket_id),
        "public_comment_added",
        "demoted@example.com"
    )
    .await
    .unwrap());
    assert!(!is_outbox_recipient_eligible(
        &pool,
        Some(deactivated_user),
        Some(ticket_id),
        "public_comment_added",
        "deactivated@example.com"
    )
    .await
    .unwrap());
    assert!(!is_outbox_recipient_eligible(
        &pool,
        None,
        Some(ticket_id),
        "public_comment_added",
        "deleted@example.com"
    )
    .await
    .unwrap());

    let mock = Arc::new(MockEmailSender::new());
    let worker = EmailQueueWorker::new(
        pool.clone(),
        worker_config(9, 30),
        cipher,
        Arc::clone(&mock) as _,
    )
    .with_pacing_disabled();

    let delivered = worker.run_once().await.expect("run_once should succeed");
    assert_eq!(delivered, 0);
    assert_eq!(mock.sent_messages().len(), 0);
    assert_eq!(mock.open_session_calls(), 0);

    for row_id in [row_demoted, row_deactivated, row_deleted] {
        let state = fetch_outbox_state(&pool, row_id).await;
        assert_eq!(state.status, "failed");
        assert_eq!(state.attempts, 1);
        assert!(state.lease_expires_at.is_none());
        assert_eq!(
            state.last_error.as_deref(),
            Some("recipient no longer eligible")
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn purges_old_sent_rows_while_retaining_failed_dead_letters(pool: PgPool) {
    let cipher = Arc::new(SecretCipher::for_test_ephemeral());
    enable_smtp(&pool, &cipher).await;

    let recipient_id = create_local_user(
        &pool,
        "ops-purge@example.com",
        "Purge User",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_ticket(&pool, "incident", None).await;
    let old_sent = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_assigned",
        "ops-purge@example.com",
        "[INC-6] Old sent",
        json!({ "body": "Sent" }),
        "sent",
        1,
        9,
    )
    .await;
    let old_failed = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_assigned",
        "ops-purge@example.com",
        "[INC-6] Old failed",
        json!({ "body": "Failed" }),
        "failed",
        9,
        9,
    )
    .await;
    let recent_sent = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_assigned",
        "ops-purge@example.com",
        "[INC-6] Recent sent",
        json!({ "body": "Sent" }),
        "sent",
        1,
        9,
    )
    .await;

    let forty_days_ago = Utc::now() - Duration::days(40);
    let five_days_ago = Utc::now() - Duration::days(5);
    sqlx::query("UPDATE notification_outbox SET sent_at = $2, updated_at = $2 WHERE id = $1")
        .bind(old_sent)
        .bind(forty_days_ago)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE notification_outbox SET updated_at = $2 WHERE id = $1")
        .bind(old_failed)
        .bind(forty_days_ago)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE notification_outbox SET sent_at = $2, updated_at = $2 WHERE id = $1")
        .bind(recent_sent)
        .bind(five_days_ago)
        .execute(&pool)
        .await
        .unwrap();

    let mock = Arc::new(MockEmailSender::new());
    let worker = EmailQueueWorker::new(
        pool.clone(),
        worker_config(9, 30),
        cipher,
        Arc::clone(&mock) as _,
    )
    .with_pacing_disabled();

    assert_eq!(worker.run_once().await.unwrap(), 0);

    let remaining: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM notification_outbox")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(!remaining.contains(&old_sent));
    assert!(remaining.contains(&old_failed));
    assert!(remaining.contains(&recent_sent));
}

#[sqlx::test(migrations = "./migrations")]
async fn undecryptable_smtp_password_skips_pass_without_panicking(pool: PgPool) {
    let other_cipher = SecretCipher::for_test_ephemeral();
    let worker_cipher = Arc::new(SecretCipher::for_test_ephemeral());
    enable_smtp(&pool, &other_cipher).await;

    let recipient_id = create_local_user(
        &pool,
        "ops-undecrypt@example.com",
        "Undecrypt User",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_ticket(&pool, "incident", None).await;
    let outbox_id = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_assigned",
        "ops-undecrypt@example.com",
        "[INC-7] Pending",
        json!({ "body": "Body" }),
        "pending",
        0,
        9,
    )
    .await;

    let mock = Arc::new(MockEmailSender::new());
    let worker = EmailQueueWorker::new(
        pool.clone(),
        worker_config(9, 30),
        worker_cipher,
        Arc::clone(&mock) as _,
    )
    .with_pacing_disabled();

    let delivered = worker.run_once().await.expect("must return Ok(0)");
    assert_eq!(delivered, 0);
    assert_eq!(mock.sent_messages().len(), 0);
    assert_eq!(mock.open_session_calls(), 0);

    let state = fetch_outbox_state(&pool, outbox_id).await;
    assert_eq!(state.status, "pending");
    assert_eq!(state.attempts, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn run_forever_drains_and_releases_advisory_lock_on_shutdown(pool: PgPool) {
    let cipher = Arc::new(SecretCipher::for_test_ephemeral());
    enable_smtp(&pool, &cipher).await;

    let recipient_id = create_local_user(
        &pool,
        "ops-loop@example.com",
        "Loop User",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_ticket(&pool, "incident", None).await;
    let outbox_id = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_assigned",
        "ops-loop@example.com",
        "[INC-8] Loop delivery",
        json!({ "body": "Body" }),
        "pending",
        0,
        9,
    )
    .await;

    let mock = Arc::new(MockEmailSender::new());
    let (shutdown_tx, handle) = kinet_api::notifications::worker::spawn_email_worker(
        pool.clone(),
        worker_config(9, 30),
        cipher,
        Arc::clone(&mock) as _,
    );

    // Wait briefly until the background worker drains the message.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while fetch_outbox_state(&pool, outbox_id).await.status != "sent" {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for background worker to deliver outbox row"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    // While running, the worker must hold the session advisory lock.
    let mut probe = pool.acquire().await.unwrap();
    let blocked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(EMAIL_WORKER_ADVISORY_LOCK_ID)
        .fetch_one(&mut *probe)
        .await
        .unwrap();
    assert!(
        !blocked,
        "active worker must hold EMAIL_WORKER_ADVISORY_LOCK_ID"
    );

    // Graceful shutdown must release the advisory lock promptly.
    shutdown_tx.send(true).expect("send shutdown");
    tokio::time::timeout(std::time::Duration::from_secs(5), handle)
        .await
        .expect("worker task shutdown timed out")
        .expect("worker task panicked");

    let acquired_after_shutdown: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(EMAIL_WORKER_ADVISORY_LOCK_ID)
        .fetch_one(&mut *probe)
        .await
        .unwrap();
    assert!(
        acquired_after_shutdown,
        "advisory lock must be released after worker shutdown"
    );
    let _: bool = sqlx::query_scalar("SELECT pg_advisory_unlock($1)")
        .bind(EMAIL_WORKER_ADVISORY_LOCK_ID)
        .fetch_one(&mut *probe)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn eligibility_guard_checks_portal_ticket_type_and_participant_watcher(pool: PgPool) {
    let requester_id = create_local_user(
        &pool,
        "req-elig@example.com",
        "Req Elig",
        "password1234",
        Role::Requester,
        true,
    )
    .await;
    let participant_id = create_local_user(
        &pool,
        "participant@example.com",
        "Participant",
        "password1234",
        Role::Requester,
        true,
    )
    .await;

    let incident_id = insert_ticket(&pool, "incident", Some(requester_id)).await;
    let inquiry_id = insert_ticket(&pool, "inquiry", Some(requester_id)).await;
    sqlx::query(
        "INSERT INTO ticket_watchers (id, ticket_id, user_id, email, role, tenant_id)
         VALUES ($1, $2, NULL, 'participant@example.com', 'participant', '01950000-0000-7000-8000-000000000001')",
    )
    .bind(Uuid::now_v7())
    .bind(inquiry_id)
    .execute(&pool)
    .await
    .unwrap();

    // Non-portal ticket type blocks requester even for portal-allowed event type.
    assert!(!is_outbox_recipient_eligible(
        &pool,
        Some(requester_id),
        Some(incident_id),
        "public_comment_added",
        "req-elig@example.com"
    )
    .await
    .unwrap());
    // Missing ticket_id blocks requester.
    assert!(!is_outbox_recipient_eligible(
        &pool,
        Some(requester_id),
        None,
        "public_comment_added",
        "req-elig@example.com"
    )
    .await
    .unwrap());
    // Portal inquiry with participant watcher allows requester.
    assert!(is_outbox_recipient_eligible(
        &pool,
        Some(participant_id),
        Some(inquiry_id),
        "public_comment_added",
        "participant@example.com"
    )
    .await
    .unwrap());
    // Unrelated ticket blocks non-participant requester.
    let other_inquiry_id = insert_ticket(&pool, "inquiry", None).await;
    assert!(!is_outbox_recipient_eligible(
        &pool,
        Some(participant_id),
        Some(other_inquiry_id),
        "public_comment_added",
        "participant@example.com"
    )
    .await
    .unwrap());
}

struct NotifyFirstSendSender {
    sent_subjects: Arc<Mutex<Vec<String>>>,
    first_sent: Arc<Notify>,
    shutdown_on_open: Option<watch::Sender<bool>>,
}

struct NotifyFirstSendSession {
    sent_subjects: Arc<Mutex<Vec<String>>>,
    first_sent: Arc<Notify>,
}

impl EmailSession for NotifyFirstSendSession {
    fn send<'a>(
        &'a self,
        message: &'a OutboundEmailMessage,
    ) -> BoxFuture<'a, Result<(), EmailSendError>> {
        Box::pin(async move {
            let is_first = {
                let mut sent = self.sent_subjects.lock().expect("sent_subjects lock");
                sent.push(message.subject.clone());
                sent.len() == 1
            };
            if is_first {
                self.first_sent.notify_one();
            }
            Ok(())
        })
    }
}

impl EmailSender for NotifyFirstSendSender {
    fn open_session<'a>(
        &'a self,
        _config: &'a ResolvedSmtpConfig,
    ) -> BoxFuture<'a, Result<Box<dyn EmailSession>, EmailSendError>> {
        Box::pin(async move {
            if let Some(tx) = &self.shutdown_on_open {
                let _ = tx.send(true);
            }
            Ok(Box::new(NotifyFirstSendSession {
                sent_subjects: Arc::clone(&self.sent_subjects),
                first_sent: Arc::clone(&self.first_sent),
            }) as Box<dyn EmailSession>)
        })
    }

    fn send_one<'a>(
        &'a self,
        config: &'a ResolvedSmtpConfig,
        message: &'a OutboundEmailMessage,
    ) -> BoxFuture<'a, Result<(), EmailSendError>> {
        Box::pin(async move {
            let session = self.open_session(config).await?;
            session.send(message).await
        })
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn shutdown_mid_batch_during_pacing_releases_unattempted_rows(pool: PgPool) {
    let cipher = Arc::new(SecretCipher::for_test_ephemeral());
    enable_smtp(&pool, &cipher).await;

    let recipient_id = create_local_user(
        &pool,
        "ops-shutdown@example.com",
        "Shutdown User",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_ticket(&pool, "incident", None).await;
    let row_1 = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_assigned",
        "ops-shutdown@example.com",
        "[INC-9] Row 1",
        json!({ "body": "1" }),
        "pending",
        0,
        9,
    )
    .await;
    let row_2 = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_assigned",
        "ops-shutdown@example.com",
        "[INC-9] Row 2",
        json!({ "body": "2" }),
        "pending",
        0,
        9,
    )
    .await;
    let row_3 = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_assigned",
        "ops-shutdown@example.com",
        "[INC-9] Row 3",
        json!({ "body": "3" }),
        "pending",
        0,
        9,
    )
    .await;

    let base_time = Utc::now() - Duration::seconds(30);
    for (idx, row_id) in [row_1, row_2, row_3].into_iter().enumerate() {
        sqlx::query("UPDATE notification_outbox SET next_attempt_at = $2 WHERE id = $1")
            .bind(row_id)
            .bind(base_time + Duration::seconds(idx as i64))
            .execute(&pool)
            .await
            .unwrap();
    }

    let sent_subjects = Arc::new(Mutex::new(Vec::new()));
    let first_sent = Arc::new(Notify::new());
    let sender = Arc::new(NotifyFirstSendSender {
        sent_subjects: Arc::clone(&sent_subjects),
        first_sent: Arc::clone(&first_sent),
        shutdown_on_open: None,
    });

    let mut cfg = worker_config(9, 30);
    // 1s pacing delay so shutdown interrupts the wait before row 2 deterministically.
    cfg.rate_per_second = 1.0;

    let worker = EmailQueueWorker::new(pool.clone(), cfg, cipher, sender);
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

    let trigger_task = tokio::spawn(async move {
        first_sent.notified().await;
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        shutdown_tx.send(true).expect("send mid-batch shutdown");
    });

    let started = std::time::Instant::now();
    let delivered = worker
        .run_once_with_shutdown(&mut shutdown_rx)
        .await
        .expect("run_once_with_shutdown should succeed");
    let elapsed = started.elapsed();
    trigger_task.await.expect("trigger task panicked");

    assert_eq!(delivered, 1);
    assert!(
        elapsed < std::time::Duration::from_millis(1600),
        "shutdown should interrupt pacing promptly, elapsed={elapsed:?}"
    );
    assert_eq!(
        *sent_subjects.lock().expect("sent_subjects lock"),
        vec!["[INC-9] Row 1".to_string()]
    );

    let state_1 = fetch_outbox_state(&pool, row_1).await;
    assert_eq!(state_1.status, "sent");
    assert_eq!(state_1.attempts, 1);
    assert!(state_1.lease_expires_at.is_none());

    for row_id in [row_2, row_3] {
        let state = fetch_outbox_state(&pool, row_id).await;
        assert_eq!(state.status, "pending");
        assert_eq!(state.attempts, 0);
        assert!(state.lease_expires_at.is_none());
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn shutdown_after_open_session_releases_all_claimed_rows(pool: PgPool) {
    let cipher = Arc::new(SecretCipher::for_test_ephemeral());
    enable_smtp(&pool, &cipher).await;

    let recipient_id = create_local_user(
        &pool,
        "ops-open-shutdown@example.com",
        "Open Shutdown User",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_ticket(&pool, "incident", None).await;
    let row_1 = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(recipient_id),
        "ticket_assigned",
        "ops-open-shutdown@example.com",
        "[INC-10] Row 1",
        json!({ "body": "1" }),
        "pending",
        0,
        9,
    )
    .await;

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let sent_subjects = Arc::new(Mutex::new(Vec::new()));
    let sender = Arc::new(NotifyFirstSendSender {
        sent_subjects: Arc::clone(&sent_subjects),
        first_sent: Arc::new(Notify::new()),
        shutdown_on_open: Some(shutdown_tx),
    });

    let worker = EmailQueueWorker::new(pool.clone(), worker_config(9, 30), cipher, sender)
        .with_pacing_disabled();

    let delivered = worker
        .run_once_with_shutdown(&mut shutdown_rx)
        .await
        .expect("run_once_with_shutdown should succeed");
    assert_eq!(delivered, 0);
    assert!(sent_subjects.lock().expect("sent_subjects lock").is_empty());

    let state_1 = fetch_outbox_state(&pool, row_1).await;
    assert_eq!(state_1.status, "pending");
    assert_eq!(state_1.attempts, 0);
    assert!(state_1.lease_expires_at.is_none());
}

struct ConcurrentMutationSender {
    pool: PgPool,
    deactivated_user_id: Uuid,
    row_sent_guard: Uuid,
    row_transient_guard: Uuid,
    row_permanent_guard: Uuid,
    row_ineligible_guard: Uuid,
}

struct ConcurrentMutationSession {
    pool: PgPool,
    row_sent_guard: Uuid,
    row_transient_guard: Uuid,
    row_permanent_guard: Uuid,
}

impl EmailSession for ConcurrentMutationSession {
    fn send<'a>(
        &'a self,
        message: &'a OutboundEmailMessage,
    ) -> BoxFuture<'a, Result<(), EmailSendError>> {
        Box::pin(async move {
            match message.subject.as_str() {
                "[GUARD] sent" => {
                    sqlx::query(
                        "UPDATE notification_outbox
                         SET status = 'failed',
                             attempts = 5,
                             lease_expires_at = NULL,
                             last_error = 'external override'
                         WHERE id = $1",
                    )
                    .bind(self.row_sent_guard)
                    .execute(&self.pool)
                    .await
                    .expect("override sent guard row");
                    Ok(())
                }
                "[GUARD] transient" => {
                    sqlx::query(
                        "UPDATE notification_outbox
                         SET status = 'sent',
                             attempts = 1,
                             sent_at = NOW(),
                             lease_expires_at = NULL,
                             last_error = NULL
                         WHERE id = $1",
                    )
                    .bind(self.row_transient_guard)
                    .execute(&self.pool)
                    .await
                    .expect("override transient guard row");
                    Err(EmailSendError {
                        reason: "421 transient error".to_string(),
                        permanent: false,
                    })
                }
                "[GUARD] permanent" => {
                    sqlx::query(
                        "UPDATE notification_outbox
                         SET status = 'sent',
                             attempts = 1,
                             sent_at = NOW(),
                             lease_expires_at = NULL,
                             last_error = NULL
                         WHERE id = $1",
                    )
                    .bind(self.row_permanent_guard)
                    .execute(&self.pool)
                    .await
                    .expect("override permanent guard row");
                    Err(EmailSendError {
                        reason: "550 permanent error".to_string(),
                        permanent: true,
                    })
                }
                other => panic!("unexpected subject in guard test: {other}"),
            }
        })
    }
}

impl EmailSender for ConcurrentMutationSender {
    fn open_session<'a>(
        &'a self,
        _config: &'a ResolvedSmtpConfig,
    ) -> BoxFuture<'a, Result<Box<dyn EmailSession>, EmailSendError>> {
        Box::pin(async move {
            sqlx::query("UPDATE users SET is_active = FALSE WHERE id = $1")
                .bind(self.deactivated_user_id)
                .execute(&self.pool)
                .await
                .expect("deactivate user after initial eligibility check");
            sqlx::query(
                "UPDATE notification_outbox
                 SET status = 'sent',
                     attempts = 1,
                     sent_at = NOW(),
                     lease_expires_at = NULL,
                     last_error = NULL
                 WHERE id = $1",
            )
            .bind(self.row_ineligible_guard)
            .execute(&self.pool)
            .await
            .expect("override ineligible guard row");
            Ok(Box::new(ConcurrentMutationSession {
                pool: self.pool.clone(),
                row_sent_guard: self.row_sent_guard,
                row_transient_guard: self.row_transient_guard,
                row_permanent_guard: self.row_permanent_guard,
            }) as Box<dyn EmailSession>)
        })
    }

    fn send_one<'a>(
        &'a self,
        config: &'a ResolvedSmtpConfig,
        message: &'a OutboundEmailMessage,
    ) -> BoxFuture<'a, Result<(), EmailSendError>> {
        Box::pin(async move {
            let session = self.open_session(config).await?;
            session.send(message).await
        })
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn settle_guards_do_not_overwrite_rows_no_longer_sending(pool: PgPool) {
    let cipher = Arc::new(SecretCipher::for_test_ephemeral());
    enable_smtp(&pool, &cipher).await;

    let active_user = create_local_user(
        &pool,
        "ops-guard-active@example.com",
        "Guard Active",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let deactivated_later_user = create_local_user(
        &pool,
        "ops-guard-deact@example.com",
        "Guard Deactivated",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_ticket(&pool, "incident", None).await;

    let row_sent_guard = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(active_user),
        "ticket_assigned",
        "ops-guard-active@example.com",
        "[GUARD] sent",
        json!({ "body": "sent" }),
        "pending",
        0,
        9,
    )
    .await;
    let row_transient_guard = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(active_user),
        "ticket_assigned",
        "ops-guard-active@example.com",
        "[GUARD] transient",
        json!({ "body": "transient" }),
        "pending",
        0,
        9,
    )
    .await;
    let row_permanent_guard = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(active_user),
        "ticket_assigned",
        "ops-guard-active@example.com",
        "[GUARD] permanent",
        json!({ "body": "permanent" }),
        "pending",
        0,
        9,
    )
    .await;
    let row_ineligible_guard = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(deactivated_later_user),
        "ticket_assigned",
        "ops-guard-deact@example.com",
        "[GUARD] ineligible",
        json!({ "body": "ineligible" }),
        "pending",
        0,
        9,
    )
    .await;

    let sender = Arc::new(ConcurrentMutationSender {
        pool: pool.clone(),
        deactivated_user_id: deactivated_later_user,
        row_sent_guard,
        row_transient_guard,
        row_permanent_guard,
        row_ineligible_guard,
    });

    // Keep pacing enabled at max rate (10ms) so the post-pacing eligibility check triggers settle_ineligible.
    let worker = EmailQueueWorker::new(pool.clone(), worker_config(9, 30), cipher, sender);
    let (_tx, mut shutdown_rx) = watch::channel(false);
    worker
        .run_once_with_shutdown(&mut shutdown_rx)
        .await
        .expect("run_once_with_shutdown should succeed");

    let sent_state = fetch_outbox_state(&pool, row_sent_guard).await;
    assert_eq!(sent_state.status, "failed");
    assert_eq!(sent_state.attempts, 5);
    assert_eq!(sent_state.last_error.as_deref(), Some("external override"));
    assert!(sent_state.sent_at.is_none());

    for row_id in [
        row_transient_guard,
        row_permanent_guard,
        row_ineligible_guard,
    ] {
        let state = fetch_outbox_state(&pool, row_id).await;
        assert_eq!(state.status, "sent");
        assert_eq!(state.attempts, 1);
        assert!(state.last_error.is_none());
        assert!(state.sent_at.is_some());
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn claim_due_batch_fairly_interleaves_tenants_round_robin(pool: PgPool) {
    let cipher = Arc::new(SecretCipher::for_test_ephemeral());
    enable_smtp(&pool, &cipher).await;

    let tenant_a = kinet_api::auth::DEFAULT_TENANT_ID;
    let tenant_b = Uuid::now_v7();
    sqlx::query("INSERT INTO tenants (id, slug, display_name) VALUES ($1, 'tenant-b', 'Tenant B')")
        .bind(tenant_b)
        .execute(&pool)
        .await
        .expect("insert tenant b");

    let user_a = common::create_tenant_user(
        &pool,
        tenant_a,
        "flood@tenant-a.example",
        "Tenant A Op",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let user_b = common::create_tenant_user(
        &pool,
        tenant_b,
        "urgent@tenant-b.example",
        "Tenant B Op",
        "password1234",
        Role::Operator,
        true,
    )
    .await;

    // Insert 20 older due rows for Tenant A, followed by 2 newer due rows for Tenant B.
    let base = Utc::now() - Duration::minutes(10);
    for idx in 0..20_i64 {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO notification_outbox (
                 id, channel, recipient_user_id, notification_type, recipient, subject,
                 payload, status, attempts, max_attempts, next_attempt_at, created_at, tenant_id
             ) VALUES ($1, 'email', $2, 'ticket_assigned', 'flood@tenant-a.example', $3,
                       $4, 'pending', 0, 9, $5, $5, $6)",
        )
        .bind(id)
        .bind(user_a)
        .bind(format!("[A-{idx}] Flood"))
        .bind(json!({ "body": "flood" }))
        .bind(base + Duration::seconds(idx))
        .bind(tenant_a)
        .execute(&pool)
        .await
        .expect("insert tenant a outbox row");
    }

    for idx in 0..2_i64 {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO notification_outbox (
                 id, channel, recipient_user_id, notification_type, recipient, subject,
                 payload, status, attempts, max_attempts, next_attempt_at, created_at, tenant_id
             ) VALUES ($1, 'email', $2, 'ticket_assigned', 'urgent@tenant-b.example', $3,
                       $4, 'pending', 0, 9, $5, $5, $6)",
        )
        .bind(id)
        .bind(user_b)
        .bind(format!("[B-{idx}] Urgent"))
        .bind(json!({ "body": "urgent" }))
        .bind(base + Duration::seconds(100 + idx))
        .bind(tenant_b)
        .execute(&pool)
        .await
        .expect("insert tenant b outbox row");
    }

    let mock = Arc::new(MockEmailSender::new());
    let mut cfg = worker_config(9, 30);
    cfg.batch_size = 4;
    let worker = EmailQueueWorker::new(pool.clone(), cfg, cipher, Arc::clone(&mock) as _)
        .with_pacing_disabled();

    let delivered = worker.run_once().await.expect("run_once should succeed");
    assert_eq!(delivered, 4);

    let sent = mock.sent_messages();
    assert_eq!(sent.len(), 4);
    let tenant_a_sent = sent
        .iter()
        .filter(|m| m.message.to == "flood@tenant-a.example")
        .count();
    let tenant_b_sent = sent
        .iter()
        .filter(|m| m.message.to == "urgent@tenant-b.example")
        .count();
    assert_eq!(tenant_a_sent, 2, "expected 2 rows from tenant A: {sent:?}");
    assert_eq!(tenant_b_sent, 2, "expected 2 rows from tenant B: {sent:?}");
}

#[sqlx::test(migrations = "./migrations")]
async fn send_time_eligibility_blocks_unverified_and_replaced_email_addresses(pool: PgPool) {
    let cipher = Arc::new(SecretCipher::for_test_ephemeral());
    enable_smtp(&pool, &cipher).await;

    let unverified_user = common::create_tenant_user_with_verification(
        &pool,
        kinet_api::auth::DEFAULT_TENANT_ID,
        "unverified@example.com",
        "Unverified Op",
        "password1234",
        Role::Operator,
        true,
        false,
    )
    .await;
    let moved_user = create_local_user(
        &pool,
        "new-mailbox@example.com",
        "Moved Op",
        "password1234",
        Role::Operator,
        true,
    )
    .await;
    let ticket_id = insert_ticket(&pool, "incident", None).await;

    let row_unverified = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(unverified_user),
        "ticket_assigned",
        "unverified@example.com",
        "[INC-U] Unverified",
        json!({ "body": "Should not send" }),
        "pending",
        0,
        9,
    )
    .await;
    let row_stale_email = insert_outbox_row(
        &pool,
        Some(ticket_id),
        Some(moved_user),
        "internal_comment_added",
        "old-mailbox@example.com",
        "[INC-M] Internal note",
        json!({ "body": "Must not leak to old mailbox" }),
        "pending",
        0,
        9,
    )
    .await;

    assert!(!is_outbox_recipient_eligible(
        &pool,
        Some(unverified_user),
        Some(ticket_id),
        "ticket_assigned",
        "unverified@example.com"
    )
    .await
    .unwrap());
    assert!(!is_outbox_recipient_eligible(
        &pool,
        Some(moved_user),
        Some(ticket_id),
        "internal_comment_added",
        "old-mailbox@example.com"
    )
    .await
    .unwrap());
    assert!(is_outbox_recipient_eligible(
        &pool,
        Some(moved_user),
        Some(ticket_id),
        "internal_comment_added",
        "new-mailbox@example.com"
    )
    .await
    .unwrap());

    let mock = Arc::new(MockEmailSender::new());
    let worker = EmailQueueWorker::new(
        pool.clone(),
        worker_config(9, 30),
        cipher,
        Arc::clone(&mock) as _,
    )
    .with_pacing_disabled();

    assert_eq!(worker.run_once().await.unwrap(), 0);
    assert!(mock.sent_messages().is_empty());

    for row_id in [row_unverified, row_stale_email] {
        let state = fetch_outbox_state(&pool, row_id).await;
        assert_eq!(state.status, "failed");
        assert_eq!(
            state.last_error.as_deref(),
            Some("recipient no longer eligible")
        );
    }
}
