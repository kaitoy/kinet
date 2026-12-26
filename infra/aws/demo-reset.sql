-- Idempotent daily demo reset for kinet.
-- Uses DELETE (never TRUNCATE) so logical replication propagates removals cleanly
-- to PowerSync buckets. Preserves schema definitions/options and the admin +
-- two public demo accounts.
--
-- Required psql variables:
--   -v admin_email=...
--   -v demo_operator_email=...
--   -v demo_requester_email=...

\set ON_ERROR_STOP on

BEGIN;

-- 1. Delete ticket-scoped rows in FK-safe order
DELETE FROM ticket_audit_logs;
DELETE FROM ticket_links;
DELETE FROM ticket_watchers;
DELETE FROM attachment_upload_sessions;
-- Attachment metadata only; demo-reset.sh purges S3 objects and incomplete multipart uploads
-- in STORAGE_BUCKET (with the bucket's 2-day lifecycle rule as a safety net).
DELETE FROM ticket_attachments;
DELETE FROM ticket_comments;
DELETE FROM notification_outbox;
DELETE FROM user_notification_preferences;
DELETE FROM tickets;
-- Visitor-created queues and user groups (tickets referencing them are already gone)
DELETE FROM ticket_queues;
DELETE FROM user_groups;

-- 2. Reset ticket numbering so demo keys stay clean (INC-1, REQ-1, ...)
DELETE FROM ticket_counters;

-- 3. Revoke all active refresh sessions
DELETE FROM refresh_tokens;
DELETE FROM impersonation_events;

-- 4. Remove visitor-created users while keeping admin and the two demo accounts
DELETE FROM user_identities
WHERE user_id NOT IN (
  SELECT id
  FROM users
  WHERE lower(trim(email)) IN (
    lower(trim(:'admin_email')),
    lower(trim(:'demo_operator_email')),
    lower(trim(:'demo_requester_email'))
  )
);

DELETE FROM user_credentials
WHERE user_id NOT IN (
  SELECT id
  FROM users
  WHERE lower(trim(email)) IN (
    lower(trim(:'admin_email')),
    lower(trim(:'demo_operator_email')),
    lower(trim(:'demo_requester_email'))
  )
);

DELETE FROM users
WHERE lower(trim(email)) NOT IN (
  lower(trim(:'admin_email')),
  lower(trim(:'demo_operator_email')),
  lower(trim(:'demo_requester_email'))
);

COMMIT;
