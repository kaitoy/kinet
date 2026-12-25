# Outbound Email Notifications & HA-Safe Delivery Outbox Design

**Date:** 2026-12-25
**Status:** Approved
**Issue:** [#40 — Add outbound Email notifications with HA-safe delivery outbox](https://github.com/kaitoy/kinet/issues/40)

## 1. Intent & Why

`kinet` currently notifies operators, administrators, and requesters only through the in-app notification bell and Notification History view, and only for three event types (`ticket_assigned`, `ticket_group_assigned`, and `ticket_status_changed`). Operators away from the workbench and low-frequency portal requesters miss ticket creation, replies, escalations, and status updates until they return to the browser.

This design adds outbound **Email notifications** powered by a shared, transactional, HA-safe **`notification_outbox`** and background delivery worker, while expanding both in-app notifications and email notifications to the same seven-event model so the bell and inbox stay completely consistent. Its configuration, secret encryption, rate limiting, and retry semantics follow the proven patterns in `../a2flow`, generalized via `notification_outbox.channel` so future channels (#41 Webhooks, #42 Slack/Teams) reuse the same outbox foundation and outbound email headers pair cleanly with future inbound Email-to-Ticket ingestion (#43).

## 2. Goals, Non-Goals, and Anti-Goals

### Goals

- **Unified 7-event notification model (in-app + email):** Emit both in-app `notifications` rows and `notification_outbox` (`channel = 'email'`) rows transactionally inside every ticket/comment mutation for:
  - `ticket_created`
  - `ticket_assigned`
  - `ticket_group_assigned`
  - `ticket_status_changed` (retaining the existing wire/DB key for backwards compatibility)
  - `public_comment_added`
  - `internal_comment_added`
  - `priority_escalated`
- **Shared multi-channel transactional outbox (`notification_outbox`):** Persist channel-agnostic delivery state (`channel`, `status`, `attempts`, `max_attempts`, `next_attempt_at`, `lease_expires_at`, `last_error`, `sent_at`, `payload` JSONB) in the same PostgreSQL transaction as the ticket mutation and in-app notification.
- **HA-safe single-sender email worker (`a2flow`-style):** Coordinate across HA `kinet-api` replicas via a PostgreSQL session advisory lock plus `FOR UPDATE SKIP LOCKED` claiming and lease expiry reclamation, pacing sends against the configured SMTP relay over a reusable connection with exponential backoff + jitter and dead-letter retention. Run in-process by default (`EMAIL_WORKER_IN_PROCESS=true`) and also support a dedicated `kinet-api email-worker` CLI subcommand.
- **`a2flow`-aligned SMTP configuration & secret protection:** Store singleton SMTP settings in PostgreSQL (`smtp_settings`) with AEAD-encrypted write-only `password_ciphertext` (`SECRET_ENCRYPTION_KEY`, optional key file, and `SECRET_ENCRYPTION_KEY_FALLBACKS` rotation), re-applying explicitly set `SMTP_*` environment variables on startup, and building role-appropriate deep links from `APP_BASE_URL`.
- **Per-user email notification preferences (`user_notification_preferences`):** Let operators, admins, and requesters opt in or out per role-eligible event type (defaulting to enabled), exposed in `ProfileView` (shared across `/ops` and `/portal`) with a quick link from `NotificationHistoryView`.
- **Admin UI (**Administration -> Notifications & Integrations**):** Provide an admin-only view in the Operator Workbench (`web/src/ops/`) for SMTP settings, self-addressed test email sending, and outbox/dead-letter inspection, manual retry, and deletion.
- **Strict audience isolation, bundle isolation, OpenAPI, tests, and bilingual docs:** Enforce strict requester visibility filtering, preserve zero WASM/PowerSync in `/portal/*` and `web/src/shared/`, regenerate `crates/kinet-api/openapi.json` and `web/src/generated/api/`, add comprehensive backend/frontend tests, and update both English (`website/docs/`) and Japanese (`website/i18n/ja/`) manuals.

### Non-Goals

- Inbound Email-to-Ticket ingestion (#43) — this design only emits compatible threading headers and `[KEY]` subject tags.
- Outbound Webhooks (#41) and Slack/Teams integrations (#42) — this design establishes the shared `notification_outbox` table and `Notifications & Integrations` admin surface, with only `channel = 'email'` active.
- HTML email templates, per-user digest/batching schedules, or email verification flows.
- Sending emails to unregistered email addresses (non-account `requester_email` or unregistered `ticket_watchers` participants).

### Anti-Goals

- **No self-notifications:** Never notify or email the actor (`recipient_id == actor_id`).
- **No internal data leakage to requesters:** Requester emails and in-app notifications must **never** include `internal` comments, operator-only ticket types (`incident`, `problem`, `change_request`, `release`), `ticket_assigned` / `ticket_group_assigned` / `internal_comment_added` / `priority_escalated` events, operator group names, or non-`requester_visible` detail fields.
- **No open-relay abuse:** Test emails are sent **only** to the signed-in admin's own account email. Ticket emails are sent **only** to active registered `users` accounts (never to unverified/arbitrary email addresses typed into Participants).
- **No plaintext SMTP credentials in DB, API responses, or logs:** `smtp_password` is encrypted with AES-256-GCM before persisting, never returned by any endpoint (only `password_set: bool`), and never logged even on validation errors.
- **No duplicate sends across HA replicas or silent message loss:** A crashed sender's leased rows are reclaimed without burning retry attempts; dead letters are retained indefinitely until an admin retries or deletes them.
- **No stale backlog flood when enabling SMTP later:** Outbox rows are enqueued only while SMTP delivery is enabled (`smtp_settings.enabled = TRUE` and relay host/from address are present).
- **No PowerSync/WASM in `/portal/*` or `web/src/shared/`:** All preference and notification UI shared with the Requester Portal stays strictly REST-only.

## 3. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
|---|---|---|---|
| **A. Single active email sender (Advisory Lock + `SKIP LOCKED` + lease reclaim) with in-process default and optional `email-worker` CLI** | Shared `notification_outbox` table (`channel = 'email'`). One elected replica holds a PostgreSQL session advisory lock, claims batches via `FOR UPDATE SKIP LOCKED` with a 900s lease, reuses an SMTP connection (`lettre`), and paces sends at `EMAIL_SEND_RATE_PER_SECOND`. Runs in-process when `EMAIL_WORKER_IN_PROCESS=true` (default) or standalone via `kinet-api email-worker`. Mirrors `../a2flow`. | Exact per-relay rate limiting, minimal SMTP connections, zero duplicate sends, seamless HA failover within one poll interval, simple default Docker Compose topology, and clean path to dedicated worker containers. Scaling replicas adds failover rather than parallel SMTP throughput (typically desirable for rate-limited SMTP relays). | **Selected** |
| **B. Multi-node concurrent email workers (`FOR UPDATE SKIP LOCKED` only)** | Every `kinet-api` replica polls `notification_outbox` concurrently using `FOR UPDATE SKIP LOCKED` and sends through its own SMTP connections. | Higher aggregate horizontal throughput and no long-lived advisory lock connection, but relay-wide rate limiting becomes approximate (`N × rate` bursts across `N` replicas) and each replica opens separate SMTP connections. | Rejected |

User selected **Approach A** and confirmed expanding both in-app notifications and outbound email notifications together across all seven event types.

## 4. Database Schema

Add migration `crates/kinet-api/migrations/0015_email_notifications.sql`. None of the new tables are added to the `powersync` publication.

### 4.1 Extend `notifications` event types

Drop the existing `notifications_notification_type_check` constraint and replace it with the seven unified types:

```sql
ALTER TABLE notifications
    DROP CONSTRAINT IF EXISTS notifications_notification_type_check;

ALTER TABLE notifications
    ADD CONSTRAINT notifications_notification_type_check CHECK (
        notification_type IN (
            'ticket_created',
            'ticket_assigned',
            'ticket_group_assigned',
            'ticket_status_changed',
            'public_comment_added',
            'internal_comment_added',
            'priority_escalated'
        )
    );
```

### 4.2 `smtp_settings` (singleton configuration row)

Fixed singleton primary key (`00000000-0000-0000-0000-000000000001`), seeded in the migration with `enabled = FALSE`, `port = 587`, `security = 'starttls'`.

```sql
CREATE TABLE smtp_settings (
    id UUID PRIMARY KEY CHECK (id = '00000000-0000-0000-0000-000000000001'),
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    host TEXT,
    port INTEGER NOT NULL DEFAULT 587 CHECK (port >= 1 AND port <= 65535),
    security TEXT NOT NULL DEFAULT 'starttls' CHECK (security IN ('none', 'starttls', 'ssl')),
    username TEXT,
    password_ciphertext TEXT,
    from_email TEXT,
    from_name TEXT,
    updated_by UUID REFERENCES users(id) ON DELETE SET NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO smtp_settings (id)
VALUES ('00000000-0000-0000-0000-000000000001')
ON CONFLICT (id) DO NOTHING;
```

### 4.3 `user_notification_preferences`

Sparse per-user opt-in/opt-out table. When a `(user_id, notification_type)` row does not exist, email notifications for that event default to **enabled (`TRUE`)** for all role-eligible event types.

```sql
CREATE TABLE user_notification_preferences (
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    notification_type TEXT NOT NULL CHECK (
        notification_type IN (
            'ticket_created',
            'ticket_assigned',
            'ticket_group_assigned',
            'ticket_status_changed',
            'public_comment_added',
            'internal_comment_added',
            'priority_escalated'
        )
    ),
    email_enabled BOOLEAN NOT NULL DEFAULT TRUE,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, notification_type)
);
```

### 4.4 `notification_outbox` (shared transactional delivery queue)

Shared across outbound notification channels (`email` now; future migrations widen `channel` to `'webhook'`, `'slack'`, `'teams'`). The delivery payload is frozen at enqueue time so the worker performs no template rendering at delivery time (checking only live recipient eligibility before handing a message to SMTP).

```sql
CREATE TABLE notification_outbox (
    id UUID PRIMARY KEY,
    channel TEXT NOT NULL CHECK (channel IN ('email')),
    notification_id UUID REFERENCES notifications(id) ON DELETE SET NULL,
    ticket_id UUID REFERENCES tickets(id) ON DELETE SET NULL,
    recipient_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    notification_type TEXT NOT NULL CHECK (
        notification_type IN (
            'ticket_created',
            'ticket_assigned',
            'ticket_group_assigned',
            'ticket_status_changed',
            'public_comment_added',
            'internal_comment_added',
            'priority_escalated'
        )
    ),
    recipient TEXT NOT NULL,
    subject TEXT,
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (
        status IN ('pending', 'sending', 'sent', 'failed')
    ),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts INTEGER NOT NULL DEFAULT 9 CHECK (max_attempts >= 1),
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    lease_expires_at TIMESTAMPTZ,
    last_error TEXT,
    sent_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_notification_outbox_channel_due
    ON notification_outbox (channel, status, next_attempt_at ASC, created_at ASC);

CREATE INDEX idx_notification_outbox_channel_sending_lease
    ON notification_outbox (channel, lease_expires_at)
    WHERE status = 'sending';

CREATE INDEX idx_notification_outbox_created
    ON notification_outbox (created_at DESC, id DESC);

CREATE INDEX idx_notification_outbox_ticket_id
    ON notification_outbox (ticket_id);

CREATE INDEX idx_notification_outbox_notification_id
    ON notification_outbox (notification_id);
```

Design notes:
- `ON DELETE SET NULL` on `notification_id`, `ticket_id`, and `recipient_user_id` preserves the delivery audit/dead-letter trail even if a user deletes an in-app notification or account, matching `a2flow`.
- `payload` for `channel = 'email'` holds:
  ```json
  {
    "body": "...",
    "message_id": "<notif-0195...@example.com>",
    "in_reply_to": "<ticket-0195...@example.com>",
    "references": ["<ticket-0195...@example.com>"],
    "ticket_key": "INQ-123",
    "deep_link": "https://kinet.example.com/portal/tickets/..."
  }
  ```

## 5. Configuration & Secret Encryption (`a2flow`-aligned)

### 5.1 Master Encryption Key (`crates/kinet-api/src/crypto.rs`)

Use pure-Rust AES-256-GCM (`aes-gcm` crate, no OpenSSL dependency) with a versioned ciphertext format `v1:<base64url-no-pad(12-byte-nonce || ciphertext+tag)>`.

Key material is a 32-byte key encoded as URL-safe base64 (43 or 44 chars). Resolution order at startup:
1. `SECRET_ENCRYPTION_KEY`: If set, must decode to exactly 32 bytes; invalid values fail startup immediately so a typo never falls back to a random key.
2. `SECRET_KEY_FILE` (default `.secret_key` in the current working directory): If the file exists, read and validate it; invalid content fails startup.
3. Otherwise, generate a fresh 32-byte CSPRNG key, write it to `SECRET_KEY_FILE` (setting `0600` permissions best-effort on Unix), and log a `WARN` reminding operators to back it up or configure `SECRET_ENCRYPTION_KEY`.
- In `Config::for_test`, initialize an ephemeral in-memory key so tests never read or create `.secret_key` on disk.

Key rotation:
- `SECRET_ENCRYPTION_KEY_FALLBACKS`: Optional comma-separated list of previous 32-byte base64 keys. Decryption tries the primary key first, then each fallback in order.
- On `kinet-api` (`serve`) startup (after migrations), if fallbacks are configured and `smtp_settings.password_ciphertext` is non-null and decrypts under a fallback key, re-encrypt it under the primary key and log a `WARN` recording the rotation.

### 5.2 Application Base URL

- `APP_BASE_URL`: Optional origin (`http://` or `https://` + host + optional `:port`, with no path, query, or fragment; a single trailing `/` is stripped). Any other shape fails startup (`ConfigError::InvalidValue`).
- Used to construct deep links (`/ops/tickets/{id}` for workbench users, `/portal/tickets/{id}` for requesters) and the host domain for `Message-ID` headers (falling back to the domain of `from_email`, then `kinet.local`). When `APP_BASE_URL` is unset, emails are still sent without a clickable link.

### 5.3 Startup `SMTP_*` Environment Variable Overrides

| Variable | Type / Default | Behavior |
|---|---|---|
| `SMTP_ENABLED` | `bool` (unset) | Master switch. Never inferred from other `SMTP_*` vars. |
| `SMTP_HOST` | `String` (unset) | SMTP relay hostname or IP literal. |
| `SMTP_PORT` | `u16` (`1..=65535`, unset) | SMTP relay port (DB default `587`). |
| `SMTP_SECURITY` | `none` \| `starttls` \| `ssl` (unset) | Transport security mode (DB default `starttls`). |
| `SMTP_USERNAME` | `String` (unset) | Optional SMTP AUTH username. |
| `SMTP_PASSWORD` | `String` (unset) | Optional SMTP AUTH password (encrypted before storing; never logged). |
| `SMTP_FROM_EMAIL` | `String` (unset) | Sender address (required when enabled). |
| `SMTP_FROM_NAME` | `String` (unset) | Optional sender display name. |

Startup override rules (matching `a2flow`):
- Runs on every `kinet-api` (`serve`) startup after migrations, **not** on `seed-*` or `email-worker`.
- Only variables that are explicitly set (present and non-empty after trimming) are applied to `smtp_settings`; unset variables preserve whatever is already stored in PostgreSQL (including UI edits).
- Validation checks both field constraints and merged usability (`enabled = true` requires non-empty `host` and `from_email`, and non-empty `username` requires a password in either the override or existing DB row).
- If any `SMTP_*` variable is malformed or the merged configuration would be unusable, log a `WARN` naming **only the offending field names (never their values)** and leave `smtp_settings` untouched so startup continues normally.

### 5.4 Email Queue Worker Tunables

| Variable | Default | Bounds | Purpose |
|---|---|---|---|
| `EMAIL_WORKER_IN_PROCESS` | `true` | `bool` | Run the email outbox worker inside `kinet-api serve`. Set `false` when running a dedicated `kinet-api email-worker` container. |
| `EMAIL_SEND_RATE_PER_SECOND` | `5.0` | `0.05..=100.0` | Max messages/sec handed to the SMTP relay (worker sleeps `1 / rate` before each send). |
| `EMAIL_QUEUE_BATCH_SIZE` | `20` | `1..=500` | Max outbox rows claimed per drain pass. |
| `EMAIL_QUEUE_POLL_INTERVAL_SECONDS` | `5.0` | `0.5..=300.0` | Sleep interval between drain passes and advisory-lock retries. |
| `EMAIL_MAX_ATTEMPTS` | `9` | `1..=50` | Delivery attempts before transient failures become dead letters (`failed`). |
| `EMAIL_SENT_RETENTION_DAYS` | `30` | `1..=3650` | Days to keep `sent` rows before purging. `failed` dead letters are never auto-purged. |

## 6. Notification Events, Audience Filtering, and Email Rendering

### 6.1 Trigger Points

All mutations emit in-app notifications and enqueue `notification_outbox` rows in the **same PostgreSQL transaction** via `crates/kinet-api/src/notifications/emit.rs`:

| Mutation path | Handler | Events supplied to `emit_ticket_notifications` |
|---|---|---|
| Operator creates ticket | `sync/upload.rs::put_ticket` (newly inserted only, not idempotent replay) | `ticket_created = true`, `newly_assigned_user_id` (if `assignee_id` set), `newly_assigned_group_id` (if `assignee_group_id` set) |
| Requester creates portal ticket | `portal/routes.rs::create_ticket` | `ticket_created = true` |
| Operator updates ticket | `sync/upload.rs::patch_ticket` | `newly_assigned_user_id` (if changed to `Some`), `newly_assigned_group_id` (if changed to `Some`), `priority_escalated` (if priority changed AND new priority's `display_order < old priority's display_order` in `TicketSchemaSnapshot`), `status_changed` (if status changed) |
| Operator reopens ticket | `tickets/reopen.rs::handle_reopen` | `status_changed` |
| Operator adds comment | `sync/upload.rs::put_comment` (newly inserted only) | `comment_added` (`public` -> `public_comment_added`, `internal` -> `internal_comment_added`) |
| Requester adds portal comment | `portal/routes.rs::add_comment` | `comment_added` (`public` -> `public_comment_added`), plus `status_changed` if `waiting_on_requester` -> `in_progress` auto-resume occurred |
| Requester cancels portal ticket | `portal/routes.rs::cancel_ticket` | `status_changed` |

Notes on `priority_escalated`:
- Built-in priority options in `ticket_field_options` are ordered with highest urgency first (`urgent: 0`, `high: 1`, `medium: 2`, `low: 3`). `TicketSchemaSnapshot` exposes `priority_display_order(key)` and `priority_label(key)`. An escalation occurs iff `new_order < old_order`.

### 6.2 Deduplication Precedence & Recipient Resolution

Within a single write operation, each eligible active user (`users.is_active = TRUE` and `user.id != actor_id`) receives at most **one** notification (and at most **one** email), chosen by strict precedence:

1. `ticket_assigned`
2. `ticket_group_assigned`
3. `ticket_created`
4. `public_comment_added` / `internal_comment_added`
5. `priority_escalated`
6. `ticket_status_changed`

Recipient rules by event type:

| Event | Workbench recipients (`role IN ('operator', 'admin')`) | Portal recipients (`role = 'requester'`, **ONLY when `ticket_type IN ('inquiry', 'request')`**) |
|---|---|---|
| `ticket_assigned` | New `assignee_id` | None |
| `ticket_group_assigned` | Active workbench members of new `assignee_group_id` | None |
| `ticket_created` | If `current_assignee_id IS NULL` AND `current_assignee_group_id IS NULL`: all active workbench users (excluding actor). Otherwise none (assignee/group already notified via precedence 1–2). | `current_requester_id` (when active `requester` and not actor, e.g., operator created ticket on requester's behalf) |
| `public_comment_added` | Current `assignee_id`, active workbench members of current `assignee_group_id`, active workbench watchers (`role = 'watcher'`) | Current `requester_id` + active `requester` accounts whose `lower(trim(email))` matches a `ticket_watchers` row (`role = 'participant'`) |
| `internal_comment_added` | Current `assignee_id`, active workbench members of current `assignee_group_id`, active workbench watchers (`role = 'watcher'`) | **Never** (even on `inquiry`/`request` tickets) |
| `priority_escalated` | Current `assignee_id`, active workbench members of current `assignee_group_id`, active workbench watchers (`role = 'watcher'`) | **Never** (internal operational alert) |
| `ticket_status_changed` | Current `assignee_id`, active workbench members of current `assignee_group_id`, active workbench watchers (`role = 'watcher'`) | Current `requester_id` + active `requester` participant accounts |

Role demotion & user deactivation cleanup (`purge_workbench_notifications_for_demoted_user` and user deactivation in `users/routes.rs`):
- When an admin demotes an `operator`/`admin` to `requester`, purge all workbench-only notification types (`ticket_assigned`, `ticket_group_assigned`, `internal_comment_added`, `priority_escalated`) plus any notifications on non-portal-accessible tickets from `notifications`, and delete any still-`pending` `notification_outbox` rows for that user on non-portal-allowed events or non-portal-accessible tickets inside the same transaction.
- When an admin deactivates a user (`is_active = false`), delete any still-`pending` `notification_outbox` rows for that `recipient_user_id` inside the same transaction.
- Already-terminal (`sent`/`failed`) outbox rows are kept for audit history; see Section 7.2 and Section 8.2 for send-time and manual-retry eligibility guards that prevent leaking internal data or emailing deactivated/deleted accounts if a row was `sending` or `failed`.

### 6.3 Role-Allowed Notification Types & Preferences Filtering

- **Workbench roles (`operator`, `admin`):** All 7 notification types.
- **Requester role (`requester`):** Strictly 3 notification types: `ticket_created`, `ticket_status_changed`, `public_comment_added`.

Transactional outbox enqueueing (inside `emit_ticket_notifications`):
1. Insert the deduplicated `notifications` rows (recording each row's `(notification_id, user_id, kind)`).
2. Query `smtp_settings` inside the same transaction: if `enabled = FALSE`, or `host` / `from_email` is null/empty, stop (in-app notifications are saved; no outbox rows are queued).
3. Load the recipients' `id`, `email`, `role` and their `user_notification_preferences` rows for the matched `(user_id, notification_type)` pairs.
4. For each recipient:
   - Double-check audience safety (a `requester` can **only** be enqueued for `ticket_type.is_portal()` and `kind ∈ {ticket_created, ticket_status_changed, public_comment_added}` — defense-in-depth invariant).
   - Skip if `user_notification_preferences.email_enabled == Some(false)` (absent row defaults to `true`).
   - Skip if recipient email is empty.
   - Render subject, plain-text body, deep link, and threading headers, and insert one `notification_outbox` row (`channel = 'email'`, `status = 'pending'`, `max_attempts = config.email_max_attempts`).

### 6.4 Email Subject, Body, Deep Links, and Threading Headers

- **Sanitization:** Strip CR/LF from all header fields (subject, display name, ticket key) before formatting.
- **Subject format** (always starts with `[{ticket_key}]` for threading and #43 compatibility; ticket title truncated to 120 chars):
  - `ticket_created`: `[{key}] New {type_label}: {title}`
  - `ticket_assigned`: `[{key}] Assigned to you: {title}`
  - `ticket_group_assigned`: `[{key}] Assigned to {group_name}: {title}`
  - `ticket_status_changed`: `[{key}] Status changed to {to_status_label}: {title}`
  - `public_comment_added`: `[{key}] New comment: {title}`
  - `internal_comment_added`: `[{key}] New internal note: {title}`
  - `priority_escalated`: `[{key}] Priority escalated to {to_priority_label}: {title}`
- **Threading headers:**
  - `message_id_domain`: host extracted from `APP_BASE_URL` (if set and valid hostname), else domain part of `smtp_settings.from_email`, else `kinet.local`.
  - Thread root ID (deterministic per ticket): `<ticket-{ticket_id}@{message_id_domain}>`.
  - Per-email unique `Message-ID`: `<notif-{outbox_id}@{message_id_domain}>`.
  - `In-Reply-To`: `<ticket-{ticket_id}@{message_id_domain}>` (included on all follow-up events; for `ticket_created`, `References` carries `<ticket-{ticket_id}@{message_id_domain}>` so all subsequent replies thread cleanly under the same root across mail clients and future #43 ingestion can parse either `ticket-{uuid}` or `[KEY]`).
- **Plain-text body (strictly audience-filtered):**
  - Summary line (event + ticket key + ticket title; actor display name when available).
  - Event-specific details:
    - `ticket_status_changed`: `Status: {from_label} -> {to_label}`
    - `priority_escalated`: `Priority: {from_label} -> {to_label}` (workbench only)
    - `ticket_group_assigned`: `Group: {group_name}` (workbench only)
    - `public_comment_added`: public comment body excerpt (truncated to 2,000 chars)
    - `internal_comment_added`: `[Internal Note]` + internal comment excerpt (truncated to 2,000 chars, workbench only)
    - `ticket_created`: ticket description excerpt (truncated to 1,000 chars, if non-empty)
  - Never includes internal comments, operator group names, or non-`requester_visible` detail fields in requester emails.
  - Deep link (only when `APP_BASE_URL` is configured):
    - Workbench (`operator`/`admin`): `View ticket: {APP_BASE_URL}/ops/tickets/{ticket_id}`
    - Portal (`requester`): `View ticket: {APP_BASE_URL}/portal/tickets/{ticket_id}`
  - Footer: `Manage your email notification preferences in your kinet profile settings.`

## 7. HA-Safe Background Email Delivery Worker

Module: `crates/kinet-api/src/notifications/worker.rs` and `crates/kinet-api/src/notifications/smtp.rs` (using `lettre` v0.11 with `tokio1-rustls-tls`, `smtp-transport`, `builder`, `pool`).

### 7.1 Single-Sender Advisory Lock & Failover

- Define constant `EMAIL_WORKER_ADVISORY_LOCK_ID: i64` (`0x6b696e65745f656d` = `"kinet_em"`).
- `run_forever` acquires a dedicated connection from `PgPool` and executes `SELECT pg_try_advisory_lock($1)`.
  - If `false`: release the connection, sleep `EMAIL_QUEUE_POLL_INTERVAL_SECONDS`, and retry. Another replica is actively draining; if it crashes or shuts down, PostgreSQL automatically releases its session lock and a standby replica takes over within one poll interval.
  - If `true`: hold that connection open while running drain passes on a `poll_interval` loop (using a separate pool query connection for drain transactions). On shutdown signal or DB connection error, release/drop the lock connection cleanly.

### 7.2 Drain Pass Lifecycle (`run_once`)

1. **Reclaim expired leases:**
   ```sql
   UPDATE notification_outbox
   SET status = 'pending', lease_expires_at = NULL, updated_at = NOW()
   WHERE channel = 'email'
     AND status = 'sending'
     AND lease_expires_at IS NOT NULL
     AND lease_expires_at < NOW()
   ```
   Does **not** increment `attempts`, so a crashed sender never consumes a message's retry budget.
2. **Resolve active SMTP config:** Read `smtp_settings` and decrypt `password_ciphertext` with `SecretCipher`. If `enabled = false`, missing `host`/`from_email`, or decryption fails (log `ERROR`), return `0` without claiming any rows.
3. **Claim due batch (`FOR UPDATE SKIP LOCKED`, 900s lease):**
   ```sql
   WITH due AS (
       SELECT id
       FROM notification_outbox
       WHERE channel = 'email'
         AND status = 'pending'
         AND next_attempt_at <= NOW()
       ORDER BY next_attempt_at ASC, created_at ASC
       LIMIT $1
       FOR UPDATE SKIP LOCKED
   )
   UPDATE notification_outbox o
   SET status = 'sending',
       lease_expires_at = NOW() + make_interval(secs => $2),
       updated_at = NOW()
   FROM due
   WHERE o.id = due.id
   RETURNING o.id, o.recipient, o.subject, o.payload, o.attempts, o.max_attempts
   ```
4. **Deliver sequentially over a reusable SMTP transport (with send-time eligibility guard):**
   - Before handing a claimed row to SMTP, if `recipient_user_id IS NOT NULL`, re-verify recipient eligibility in PostgreSQL (user still exists, `is_active = TRUE`, and if `role = 'requester'`, `notification_type` is portal-allowed and the referenced `ticket_id` is still portal-accessible via `portal_access_predicate`). If no longer eligible (e.g., demoted, deactivated, or deleted while the row was `sending` or queued), do **not** contact SMTP; settle the row immediately as `status = 'failed'`, `last_error = 'recipient no longer eligible'` (permanent, preserving the audit record without leaking data).
   - Construct one pooled `lettre::AsyncSmtpTransport` (30s socket timeout, rustls certificate verification for `starttls` and `ssl`, plain TCP for `none`, SMTP AUTH when `username` is set) for the batch.
   - Inject an `EmailSender` trait so unit/integration tests use a deterministic mock sender without needing a real SMTP server.
   - Before each send, wait `1.0 / EMAIL_SEND_RATE_PER_SECOND` seconds.
5. **Settle each row individually:**
   - **Success:** `status = 'sent'`, `sent_at = NOW()`, `attempts = attempts + 1`, `lease_expires_at = NULL`, `last_error = NULL`, `updated_at = NOW()`.
   - **Failure classification (matching `a2flow`):**
     - **Permanent (`permanent = true`):** Malformed address/header build error, or SMTP 5xx response **except** authentication errors (`530`, `534`, `535` — treated as transient so an admin fixing credentials lets queued mail recover).
     - **Transient (`permanent = false`):** Connection/DNS/TLS/timeout errors, 4xx responses, and SMTP auth failures.
   - **If `permanent` OR `attempts + 1 >= max_attempts`:** `status = 'failed'`, `attempts = attempts + 1`, `lease_expires_at = NULL`, `last_error = truncated_error`, `updated_at = NOW()` (dead letter).
   - **Else (transient with budget remaining):** `status = 'pending'`, `attempts = attempts + 1`, `lease_expires_at = NULL`, `last_error = truncated_error`, `next_attempt_at = NOW() + backoff(attempts)`, `updated_at = NOW()`.
     - Backoff formula: `min(15.0 * 2^attempts, 3600.0) * rng.gen_range(0.8..=1.2)` seconds (15s, 30s, 1m, 2m, ..., capped at 1h with ±20% jitter).
6. **Purge old delivered rows:**
   ```sql
   DELETE FROM notification_outbox
   WHERE channel = 'email'
     AND status = 'sent'
     AND sent_at IS NOT NULL
     AND sent_at < NOW() - make_interval(days => $1)
   ```
   `failed` rows (dead letters) are never auto-purged.

### 7.3 Process Layout & CLI

- `kinet-api` (`serve`, default): Runs migrations, rotates master-key ciphertexts if fallbacks are set, applies `SMTP_*` startup env overrides, and spawns the in-process email worker task when `EMAIL_WORKER_IN_PROCESS=true` (shutting it down gracefully on SIGINT/SIGTERM alongside `archive_job` and `upload_gc`).
- `kinet-api email-worker`: New CLI subcommand that connects to PostgreSQL, initializes `SecretCipher` and `EmailSender`, and runs the email worker loop until SIGINT/SIGTERM (for deployments that set `EMAIL_WORKER_IN_PROCESS=false` on API replicas and run a dedicated worker container).

## 8. REST API Contracts & OpenAPI

All responses use `kinet`'s standard `{ meta, data, error }` envelope (`ApiOk` / `ErrorResponse`) and are registered in `crates/kinet-api/src/openapi.rs` with regenerated `crates/kinet-api/openapi.json` and `web/src/generated/api/`.

### 8.1 Admin SMTP Configuration (`AdminUser` required — `403` for operator/requester)

- **`GET /api/v1/admin/notifications/smtp`** (`admin_get_smtp_settings`):
  - Returns `SmtpSettingsResponse`:
    ```json
    {
      "enabled": false,
      "host": "smtp.example.com",
      "port": 587,
      "security": "starttls",
      "username": "kinet@example.com",
      "password_set": true,
      "from_email": "noreply@example.com",
      "from_name": "kinet ITSM",
      "app_base_url_configured": true,
      "updated_at": "2026-12-25T13:00:00Z"
    }
    ```
- **`PATCH /api/v1/admin/notifications/smtp`** (`admin_update_smtp_settings`):
  - Partial update request (`UpdateSmtpSettingsRequest`). Uses double-optional / explicit-null semantics for `password` (and optional fields):
    - `password` omitted or `""` -> keep existing `password_ciphertext`.
    - `password: null` -> clear `password_ciphertext`.
    - `password: "secret"` -> encrypt and store.
  - Validates merged state:
    - `port` in `1..=65535`, valid `security` (`none` | `starttls` | `ssl`), valid `from_email` syntax when non-empty, no CR/LF in `host`/`from_name`/`username`.
    - If merged `enabled == true`: requires non-empty `host`, non-empty `from_email`, and (if `username` is non-empty) a non-empty password.
  - Returns updated `SmtpSettingsResponse`.
- **`POST /api/v1/admin/notifications/smtp/test`** (`admin_send_smtp_test_email`):
  - Uses the **saved** `smtp_settings` (never unpersisted form fields).
  - Resolves the signed-in admin's own email from `users` (ignores any request body so arbitrary recipients can never be targeted).
  - Returns `400 Validation` if SMTP is disabled/incomplete or password cannot be decrypted.
  - Sends a fixed test message (`Subject: kinet SMTP test`) via `EmailSender::send_one`.
  - Returns `200 OK` `{ "sent_to": "admin@example.com" }`, or `502 Bad Gateway` (`ApiError::Upstream`) with a concise relay failure message (full transport error logged server-side).

### 8.2 Admin Outbox Inspection, Retry & Cleanup (`AdminUser` required)

- **`GET /api/v1/admin/notifications/outbox`** (`admin_list_notification_outbox`):
  - Supports `kinet`'s standard `query.rs` parameters: `limit` (`1..=100`, default `20`), `offset`, `s` (`created_at`, `updated_at`, `next_attempt_at`, `sent_at`, `status`, `attempts`, `channel`, `notification_type`, `recipient`), and `q` filters (`channel`, `status`, `notification_type`, `recipient`, `ticket_id`, `created_at`). Default sort: `-created_at`.
  - Returns `NotificationOutboxListResponse`: `{ items: NotificationOutboxRecord[], total, pending_count, sending_count, sent_count, failed_count, limit, offset }`.
- **`GET /api/v1/admin/notifications/outbox/{id}`** (`admin_get_notification_outbox_item`):
  - Returns a single `NotificationOutboxRecord` (including `payload` and `last_error`) or `404`.
- **`POST /api/v1/admin/notifications/outbox/{id}/retry`** (`admin_retry_notification_outbox_item`):
  - Re-verifies recipient eligibility when `recipient_user_id IS NOT NULL` (user exists, `is_active = TRUE`, and if `role = 'requester'`, `notification_type` is portal-allowed and `ticket_id` is still portal-accessible). Returns `409 Conflict` if the recipient is no longer eligible so dead letters can never bypass audience isolation or email deactivated users.
  - Resets a `failed` row back to `pending` (`attempts = 0`, `next_attempt_at = NOW()`, `lease_expires_at = NULL`, `last_error = NULL`, `updated_at = NOW()`).
  - Returns `404` if not found; `409 Conflict` if the row is not currently in `failed` status.
  - Returns the updated `NotificationOutboxRecord`.
- **`DELETE /api/v1/admin/notifications/outbox/{id}`** (`admin_delete_notification_outbox_item`):
  - Deletes a terminal row (`sent` or `failed`); returns `204 No Content`.
  - Returns `404` if not found; `409 Conflict` if the row is `pending` or `sending`.

### 8.3 User Notification Preferences (`AuthUser` — all roles)

- **`GET /api/v1/notifications/preferences`** (`notifications_get_preferences`):
  - Returns `NotificationPreferencesResponse`:
    ```json
    {
      "email_delivery_enabled": true,
      "items": [
        { "notification_type": "ticket_created", "email_enabled": true },
        { "notification_type": "ticket_status_changed", "email_enabled": true },
        { "notification_type": "public_comment_added", "email_enabled": false }
      ]
    }
    ```
  - `items` contains **only** the notification types allowed for the caller's role (3 for `requester`, 7 for `operator`/`admin`), in canonical order, with absent DB rows defaulted to `email_enabled: true`.
  - `email_delivery_enabled` reports whether the deployment's SMTP delivery is currently enabled so the UI can display an informational note when mail is turned off globally.
- **`PATCH /api/v1/notifications/preferences`** (`notifications_update_preferences`):
  - Request body: `{ "items": [{ "notification_type": "...", "email_enabled": false }] }`.
  - Rejects empty list, duplicate `notification_type`, or any type not allowed for the caller's role with `400 Validation`.
  - Upserts rows into `user_notification_preferences` inside a transaction and returns the full updated `NotificationPreferencesResponse`.

## 9. Frontend UI Architecture (`web/`)

Follow `DESIGN.md` tokens, Tailwind CSS v4, and existing shadcn/ui primitives (`web/src/components/ui/`).

### 9.1 Admin View: **Administration -> Notifications & Integrations** (`web/src/ops/`)

- Add `Notifications & Integrations` (prefix `INT`) under **Administration** in `TicketSidebar.tsx` (admin-only, wired into `OpsApp.tsx` alongside `Users`, `User Groups`, `Queues`, and `Ticket Fields`, with route `/ops/admin/notifications` or workspace view state consistent with other admin views).
- Implement `web/src/ops/components/NotificationsAdminView.tsx` with two shadcn/ui `Tabs`:
  1. **SMTP Settings**:
     - Master `Switch` (**Enable email notifications**).
     - Form fields: **SMTP Host**, **SMTP Port** (number, default `587`), **Security** (`Select`: `STARTTLS`, `SSL/TLS`, `None`), **SMTP Username**, **SMTP Password** (password input with `"Saved"` placeholder when `password_set === true`, plus an explicit **Clear saved password** toggle/action so admins can switch to an unauthenticated relay), **From Address**, **From Name**.
     - Subtle info `Alert` when `app_base_url_configured === false` explaining that notification emails will omit deep links until `APP_BASE_URL` is configured on the server.
     - Actions: **Save Settings** and **Send Test Email** (clearly annotated that it uses saved settings and sends to the signed-in admin's own email).
  2. **Delivery Queue**:
     - Summary status badges/filter buttons (**All**, **Failed / Dead Letters**, **Pending**, **Sending**, **Sent**) showing live counts from `GET /api/v1/admin/notifications/outbox`.
     - Shared `DataTable` displaying Status badge, Event Type, Recipient, Subject, Attempts (`attempts / max_attempts`), Created / Sent time, and Row Actions:
       - **Inspect** -> opens a `Dialog` showing full metadata, `last_error`, headers, and rendered plain-text body.
       - **Retry** (shown on `failed` rows) -> calls `POST .../retry` and refreshes the table.
       - **Delete** (shown on `sent`/`failed` rows) -> `AlertDialog` confirmation, calls `DELETE .../{id}`.

### 9.2 User Preferences UI (`web/src/shared/notifications/`)

- Create `web/src/shared/notifications/NotificationPreferencesCard.tsx` (**strictly REST-only, zero WASM/PowerSync imports**).
- Renders inside `ProfileView.tsx` (automatically available at `/ops/profile` and `/portal/profile`):
  - Card heading: **Email Notifications** with description.
  - Info notice when `email_delivery_enabled === false` ("Email delivery is currently disabled by your administrator. Your preferences are saved and will apply once enabled.").
  - One `Switch` row per role-allowed event type with clear human-readable title and concise description, saving immediately via `PATCH /api/v1/notifications/preferences` with optimistic/inline error feedback.
- In `NotificationHistoryView.tsx`, add an optional `onOpenPreferences` callback/button (**Email Preferences**) in the header that navigates to `/ops/profile` or `/portal/profile` so users inspecting notifications can reach preferences in one click.

### 9.3 In-App Notification Updates & Deep-Link Routing (`web/src/`)

- Update `web/src/shared/types.ts`, `web/src/shared/notifications/format.ts`, `NotificationHistoryView.tsx`, and `PortalApp.tsx`:
  - Expand `NOTIFICATION_TYPES` to all 7 types with labels and semantic badge classes.
  - Expand `PORTAL_NOTIFICATION_TYPES` to `['ticket_created', 'ticket_status_changed', 'public_comment_added']`.
- **Deep-link handling for email URLs (`/ops/tickets/{id}` and `/portal/tickets/{id}`):** *(Builder-check resolution / our call)*
  - In `web/src/App.tsx` (`PublicLoginRoute`), honor `location.state.from` after sign-in when its `pathname` starts with the authenticated user's workspace prefix (`/ops` for workbench roles, `/portal` for `requester`), falling back to `homeRouteForRole(user.role)` otherwise (preventing cross-role redirect loops or open redirects).
  - In `web/src/ops/OpsApp.tsx`, read the initial route via `useLocation()` / `useNavigate()`: when mounted at `/ops/tickets/:ticketId`, open the target ticket tab as soon as it is present in local PowerSync SQLite; if not found once initial PowerSync sync completes (`status.hasSynced`), open it via `ArchiveSearchView` (reusing the existing `handleOpenNotificationTicket` lookup/fallback pattern) and replace the URL with `/ops` once consumed. (`/portal/tickets/:ticketId` is already routed in `PortalApp.tsx`.)

## 10. Infrastructure, Testing, and Documentation

### 10.1 Docker Compose & AWS Deployment

- Update `docker-compose.yml` and `infra/aws/docker-compose.yml` to pass optional `APP_BASE_URL`, `SECRET_ENCRYPTION_KEY`, `SECRET_ENCRYPTION_KEY_FALLBACKS`, `SMTP_*`, and `EMAIL_*` environment variables to `kinet-api` (defaulting `APP_BASE_URL` in `infra/aws/docker-compose.yml` from `${APP_URL}` and leaving SMTP disabled by default so existing local dev and demo deployments work identically out of the box).
- Update `infra/aws/demo-reset.sql` to also delete `notification_outbox` and `user_notification_preferences` rows during the daily demo reset so no orphaned demo rows remain after `tickets` are deleted.
- *(Our call)* Keep AWS SSM Parameter Store provisioning (`infra/aws/deploy.sh` / `bootstrap.sh`) out of scope for now since the public AWS demo leaves SMTP disabled; operators enabling SMTP on EC2 can supply `SECRET_ENCRYPTION_KEY` via env.

### 10.2 Testing Plan

- **Backend unit tests (`cargo test --lib`):**
  - `crypto.rs`: encrypt/decrypt round-trip, invalid key rejection, fallback key decryption, key rotation, wrong-key failure.
  - `config.rs`: `APP_BASE_URL` validation, `SMTP_*` env override parsing, `EMAIL_*` bounds validation, `Debug` redaction of secrets.
  - `notifications/mod.rs` & `notifications/smtp.rs`: 7-event formatting, subject/header CR/LF sanitization, threading header generation (`Message-ID`, `In-Reply-To`, `References`), permanent vs transient SMTP error classification (5xx permanent except 530/534/535 auth errors), exponential backoff bounds & jitter.
  - `openapi.rs`: updated expected paths assertion and deterministic JSON export.
- **Backend integration tests (`crates/kinet-api/tests/`, `#[sqlx::test]`):**
  - Transactional emission of all 7 event types across `put_ticket`, `patch_ticket`, `put_comment`, `reopen`, `portal/create_ticket`, `portal/add_comment` (with and without `waiting_on_requester` auto-resume), and `portal/cancel_ticket`.
  - Strict audience filtering: verify requesters **never** receive in-app or outbox emails for `internal_comment_added`, `ticket_assigned`, `ticket_group_assigned`, `priority_escalated`, or operator-only ticket types (`incident`, `problem`, `change_request`, `release`), and verify role demotion purges both in-app notifications and pending outbox rows.
  - Per-user preferences API (`GET`/`PATCH`) including role-restricted type rejection and opt-out suppression of outbox enqueueing.
  - Admin SMTP settings API (`GET`/`PATCH`/`POST /smtp/test`): role gating (`403` for operator/requester), password write-only/preserve/clear semantics, merged validation, startup env override behavior (including malformed-env graceful skip), and test email delivery to admin's own email via mock `EmailSender`.
  - Worker & HA safety: advisory lock mutual exclusion between two concurrent worker instances, `FOR UPDATE SKIP LOCKED` claim, lease expiry reclamation without incrementing `attempts`, transient retry with backoff until dead-letter `failed`, permanent error immediate `failed`, admin outbox list/filter/retry/delete (`409` on non-failed retry or active-row delete), and retention purge leaving `failed` dead letters intact.
- **Frontend tests (`web/`):**
  - `NotificationsAdminView`: SMTP form load/save, `"Saved"` password preservation vs explicit clear, test email flow, delivery queue filtering, inspect dialog, retry and delete confirmations.
  - `NotificationPreferencesCard` / `ProfileView`: role-specific toggles (3 for requester, 7 for operator/admin), disabled-SMTP notice, toggle persistence.
  - `NotificationHistoryView` & `NotificationBell`: rendering and filtering all 7 event types.
  - `bundle-isolation.test.ts` (after `npm run build`): confirms `/portal/*` and entry chunks remain completely free of `OpsApp`, `@powersync/*`, and `@journeyapps/wa-sqlite`.

### 10.3 Bilingual Manual Updates (`en` & `ja`)

Update both English (`website/docs/`) and Japanese (`website/i18n/ja/docusaurus-plugin-content-docs/current/`) in the same change (preserving matching `{#anchor}` heading IDs):
- `guides/notifications.md`: all 7 event types, email delivery, threading/deep links, delivery queue retries/dead letters, and user email preferences.
- `guides/administration.md`: **Notifications & Integrations** (SMTP configuration, test email, delivery queue & dead-letter management).
- `operations/configuration.md`: `APP_BASE_URL`, `SECRET_ENCRYPTION_KEY*`, `SMTP_*` startup overrides, and `EMAIL_*` worker tunables.
- `operations/deployment.md`: optional dedicated `kinet-api email-worker` process layout alongside in-process default.
- Verify `cd website && npm run build` passes for both locales.

## 11. What's Left to the Builder

- Exact Rust module decomposition inside `crates/kinet-api/src/notifications/` (e.g., `smtp.rs`, `worker.rs`, `preferences.rs`, `admin_routes.rs`, `outbox.rs`) and exact helper signatures.
- Exact UI spacing, icons, and copy polish within `DESIGN.md` conventions.
- Choosing the exact `lettre` minor version compatible with `Cargo.lock` and existing `rustls` versions in `crates/kinet-api/Cargo.toml`.
