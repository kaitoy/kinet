-- Idempotent daily demo reset for kinet.
-- Uses DELETE (never TRUNCATE) so logical replication propagates removals cleanly
-- to PowerSync buckets. Preserves the default tenant with its schema definitions/options, the
-- admin + two public demo accounts, and any super admins. Every other tenant is deleted.
--
-- Required psql variables:
--   -v admin_email=...
--   -v demo_operator_email=...
--   -v demo_requester_email=...

\set ON_ERROR_STOP on

BEGIN;

-- Prevent concurrent inserts (for example into user_groups, users, or tickets) from
-- racing between DELETE statements and rolling back the reset on a foreign-key violation.
SET LOCAL lock_timeout = '30s';
LOCK TABLE
  automation_events,
  automation_idle_runs,
  automation_executions,
  automation_rules,
  ticket_audit_logs,
  ticket_links,
  ticket_watchers,
  ticket_approval_decisions,
  ticket_approvals,
  approval_policy_approvers,
  approval_policies,
  attachment_upload_sessions,
  ticket_attachments,
  ticket_comments,
  notifications,
  notification_outbox,
  user_notification_preferences,
  ticket_queues,
  user_group_members,
  ticket_counters,
  schema_audit_logs,
  alert_ingest_logs,
  ticket_external_refs,
  alert_integrations,
  api_key_audit_logs,
  api_keys,
  ticket_field_options,
  refresh_tokens,
  oauth_connections,
  impersonation_events,
  user_identities,
  user_credentials,
  user_avatars,
  pending_signups,
  tickets,
  user_groups,
  ticket_field_definitions,
  users,
  tenants
IN ACCESS EXCLUSIVE MODE;

-- 1. Delete ticket-scoped rows in FK-safe order
DELETE FROM automation_events;
DELETE FROM automation_idle_runs;
DELETE FROM automation_executions;
DELETE FROM ticket_audit_logs;
DELETE FROM ticket_links;
DELETE FROM ticket_watchers;
DELETE FROM ticket_approval_decisions;
DELETE FROM ticket_approvals;
-- Visitor-created rules would change the demo tickets.
DELETE FROM automation_rules;
-- Visitor-created policies would gate the demo tickets; their approvers go with them.
DELETE FROM approval_policies;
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

-- 3. Revoke all active refresh sessions, connected apps and API keys
DELETE FROM refresh_tokens;
DELETE FROM oauth_connections;
DELETE FROM alert_ingest_logs;
DELETE FROM alert_integrations;
DELETE FROM api_key_audit_logs;
DELETE FROM api_keys;
DELETE FROM impersonation_events;

-- 4. Remove sign-ups and every tenant but the default one, so they stop counting toward MAX_TENANTS.
-- Their users go by tenant, since one may share an email with an account kept below.
DELETE FROM pending_signups;
DELETE FROM schema_audit_logs
WHERE tenant_id IN (SELECT id FROM tenants WHERE slug <> 'default');
DELETE FROM ticket_field_definitions
WHERE tenant_id IN (SELECT id FROM tenants WHERE slug <> 'default');
DELETE FROM users
WHERE tenant_id IN (SELECT id FROM tenants WHERE slug <> 'default');
DELETE FROM tenants WHERE slug <> 'default';

-- 5. Remove visitor-created users while keeping admin, the two demo accounts, and super admins
-- (only the CLI creates those, so none is visitor-created)
DELETE FROM user_identities
WHERE user_id NOT IN (
  SELECT id
  FROM users
  WHERE lower(trim(email)) IN (
    lower(trim(:'admin_email')),
    lower(trim(:'demo_operator_email')),
    lower(trim(:'demo_requester_email'))
  )
  OR role = 'super_admin'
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
  OR role = 'super_admin'
);

DELETE FROM users
WHERE lower(trim(email)) NOT IN (
  lower(trim(:'admin_email')),
  lower(trim(:'demo_operator_email')),
  lower(trim(:'demo_requester_email'))
)
AND role <> 'super_admin';

COMMIT;
