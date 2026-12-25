# Outbound Email Notifications Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add outbound Email notifications backed by an HA-safe transactional `notification_outbox` and background worker, unify in-app and email notifications across all 7 ticket event types, expose admin SMTP/outbox management and per-user email preferences, support email deep links, and update OpenAPI bindings and bilingual manuals.

**Architecture:** Extend `kinet-api` with a singleton `smtp_settings` table (AES-256-GCM encrypted password + startup `SMTP_*` env overrides), `user_notification_preferences`, and a channel-generalized `notification_outbox` (`channel = 'email'`) written inside the same PostgreSQL transaction as `notifications`. A single elected sender per deployment (via PostgreSQL session advisory lock + `FOR UPDATE SKIP LOCKED` batch claim + 900s lease reclaim + `lettre` rustls transport) drains the outbox in-process by default (`EMAIL_WORKER_IN_PROCESS=true`) or via `kinet-api email-worker`. On the frontend, admin management lives under **Administration -> Notifications & Integrations** in `web/src/ops/`, while per-user preferences and 7-event history remain strictly REST-only (zero WASM/PowerSync) in `web/src/shared/`.

**Tech Stack:** Rust (`Axum 0.8`, `SQLx 0.8`, `utoipa 5`, `aes-gcm 0.10`, `lettre 0.11` with `tokio1-rustls-tls`), PostgreSQL 17, React 19 + TypeScript + Tailwind CSS v4 + shadcn/ui + Vitest, `@hey-api/openapi-ts`, Docusaurus (en/ja).

**Spec:** `docs/superpowers/specs/2026-12-25-outbound-email-notifications-design.md`

## Global Constraints

- All documentation, code comments, commit messages, and PR/issue text must be in **English** (except `website/i18n/ja/`).
- Every public/exported Rust symbol must have `///` doc comments; every exported TypeScript symbol must have JSDoc (`/** ... */`).
- `web/src/components/ui/`, `web/src/lib/`, `web/src/portal/`, `web/src/auth/`, and `web/src/shared/` must **never** import `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite` (enforced by `web/src/ops/__tests__/bundle-isolation.test.ts`).
- `smtp_settings`, `user_notification_preferences`, and `notification_outbox` must **not** be added to the `powersync` publication.
- Requesters (`role = 'requester'`) must **never** receive in-app notifications or emails for `internal_comment_added`, `ticket_assigned`, `ticket_group_assigned`, `priority_escalated`, operator-only ticket types (`incident`, `problem`, `change_request`, `release`), internal comments, operator group names, or non-`requester_visible` fields.
- Never log `smtp_password`, `SECRET_ENCRYPTION_KEY`, or `SECRET_ENCRYPTION_KEY_FALLBACKS`; redact secrets in all `Debug` impls and warning logs.
- Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` in `crates/kinet-api/`, `npm run build && npm test -- --run` in `web/`, and `npm run build` in `website/` before finishing.

## Review Focus

1. **Header injection & multibyte UTF-8 truncation:** Ticket titles, group names, or display names containing `\r\n` or 500-char multibyte Unicode (e.g., Japanese) must never produce invalid SMTP headers or panic on byte slicing; CR/LF must be stripped and truncation must operate on Unicode scalar values (pinned in Task 3).
2. **SMTP password preservation, explicit clear, and undecryptable ciphertext recovery:** Sending `password: ""` or omitting `password` must preserve stored ciphertext; sending `password: null` must clear it (and fail merged validation if `enabled=true` with a non-empty `username`); if the master key changes without a matching fallback, the worker must skip sending without panicking and `POST /smtp/test` must return `400` instead of `500` (pinned in Tasks 2 & 5).
3. **Combined mutation deduplication (`waiting_on_requester` comment auto-resume):** When a requester comments on a `waiting_on_requester` ticket, both `public_comment_added` and `ticket_status_changed` fire in one transaction; an operator must receive exactly one in-app notification (`public_comment_added`) and at most one email, never duplicates (pinned in Task 3).
4. **Cross-role & external deep-link redirect safety:** Visiting `/ops/tickets/{id}` as a requester (or crafting `location.state.from` pointing to `//evil.example` or `/ops/...` for a requester) must never loop or open-redirect after sign-in; `PublicLoginRoute` must fall back to `homeRouteForRole(user.role)` (pinned in Task 6).
5. **Dead-letter retry after user deactivation or role demotion:** Retrying a `failed` dead-letter row whose recipient was subsequently deactivated, deleted, or demoted from `operator` to `requester` (for an internal/operator-only event) must return `409 Conflict` instead of re-queuing restricted data (pinned in Task 5).

---

### Task 1: Database Migration, Secret Cipher, and Configuration Extensions

**Files:**
- Modify: `crates/kinet-api/Cargo.toml`
- Create: `crates/kinet-api/migrations/0015_email_notifications.sql`
- Create: `crates/kinet-api/src/crypto.rs`
- Modify: `crates/kinet-api/src/config.rs`
- Modify: `crates/kinet-api/src/lib.rs` (export `pub mod crypto;`)
- Test: `crates/kinet-api/tests/migration_test.rs`

**Interfaces:**
- Produces (`crypto.rs`):
  - `pub struct SecretCipher`
  - `SecretCipher::from_config(key: Option<&str>, key_file: &Path, fallbacks: &[String]) -> Result<Self, CryptoError>`
  - `SecretCipher::for_test_ephemeral() -> Self`
  - `SecretCipher::encrypt(&self, plaintext: &str) -> Result<String, CryptoError>` (returns `"v1:<base64url-no-pad(nonce12 || ct+tag)>"`)
  - `SecretCipher::decrypt(&self, token: &str) -> Result<String, CryptoError>`
  - `SecretCipher::rotate(&self, token: &str) -> Result<Option<String>, CryptoError>` (`Ok(None)` if already encrypted with primary key)
  - `SecretCipher::has_fallbacks(&self) -> bool`
- Produces (`config.rs`):
  - `pub struct SmtpEnvOverrides` (`enabled`, `host`, `port`, `security`, `username`, `password`, `from_email`, `from_name` — all `Option<String>` raw trimmed values so startup apply validates them gracefully without crashing boot, `Debug` redacts `password`)
  - `pub struct EmailWorkerConfig` (`in_process: bool`, `rate_per_second: f64`, `batch_size: i64`, `poll_interval_secs: f64`, `max_attempts: i32`, `sent_retention_days: i32`)
  - Fields on `Config`: `app_base_url: Option<String>`, `secret_encryption_key: Option<String>`, `secret_key_file: PathBuf`, `secret_encryption_key_fallbacks: Vec<String>`, `smtp_overrides: SmtpEnvOverrides`, `email_worker: EmailWorkerConfig`

- [ ] **Step 1: Add `aes-gcm` and `lettre` dependencies to `crates/kinet-api/Cargo.toml`**

Add `aes-gcm = "0.10"` and `lettre = { version = "0.11", default-features = false, features = ["tokio1-rustls-tls", "smtp-transport", "builder", "pool"] }` to `[dependencies]`.

- [ ] **Step 2: Create `crates/kinet-api/migrations/0015_email_notifications.sql`**

Write the exact DDL from Spec Section 4:
- Drop and recreate `notifications_notification_type_check` with all 7 event types (`ticket_created`, `ticket_assigned`, `ticket_group_assigned`, `ticket_status_changed`, `public_comment_added`, `internal_comment_added`, `priority_escalated`).
- Create singleton `smtp_settings` (`id = '00000000-0000-0000-0000-000000000001'`, `enabled = FALSE`, `port = 587`, `security = 'starttls'`) and seed the row with `ON CONFLICT (id) DO NOTHING`.
- Create `user_notification_preferences` with composite PK `(user_id, notification_type)`.
- Create `notification_outbox` (`channel IN ('email')`, `status IN ('pending', 'sending', 'sent', 'failed')`, `max_attempts DEFAULT 9`) and all 5 indexes (`idx_notification_outbox_channel_due`, `idx_notification_outbox_channel_sending_lease`, `idx_notification_outbox_created`, `idx_notification_outbox_ticket_id`, `idx_notification_outbox_notification_id`).

- [ ] **Step 3: Write failing unit tests in `crates/kinet-api/src/crypto.rs` and `crates/kinet-api/src/config.rs`**

In `crypto.rs` `#[cfg(test)]`:
- `encrypt_decrypt_roundtrip_and_unique_nonces`: encrypting `"s3cret"` twice yields distinct `v1:` tokens that both decrypt to `"s3cret"`.
- `fallback_key_decrypts_and_rotates_to_primary`: ciphertext from old key decrypts under new+fallback cipher, `rotate()` returns `Some(new_token)` decryptable by new-only cipher, and `rotate(&new_token)` returns `Ok(None)`.
- `key_file_auto_generates_and_reloads_and_rejects_corrupt_key`: temp dir with missing key file creates & persists a valid key; reloading reads the same key; invalid `SECRET_ENCRYPTION_KEY` fails fast.

In `config.rs` `#[cfg(test)]`:
- `app_base_url_validates_origin_only`: accepts `https://kinet.example.com`, `http://localhost:3000/`, strips trailing `/`; rejects `https://kinet.example.com/subpath`, `https://kinet.example.com?a=1`, `ftp://host`.
- `email_worker_defaults_and_bounds`: verifies defaults (`in_process=true`, `rate_per_second=5.0`, `batch_size=20`, `poll_interval_secs=5.0`, `max_attempts=9`, `sent_retention_days=30`) and rejects out-of-range values (`rate=0`, `batch_size=501`, `poll_interval=0.1`, `max_attempts=0`, `sent_retention_days=0`).
- `smtp_overrides_and_secret_keys_redact_in_debug`: verifies `format!("{cfg:?}")` never contains `SMTP_PASSWORD`, `SECRET_ENCRYPTION_KEY`, or `SECRET_ENCRYPTION_KEY_FALLBACKS`.

- [ ] **Step 4: Run tests to verify they fail**

Run: `cd crates/kinet-api && cargo test --lib crypto config`
Expected: FAIL (module/types/fields not yet implemented).

- [ ] **Step 5: Implement `crypto.rs`, `config.rs` extensions, and `lib.rs` export**

Implement `SecretCipher` using `aes_gcm::Aes256Gcm` + `rand::rngs::OsRng` 12-byte nonce + `base64::engine::general_purpose::URL_SAFE_NO_PAD` (also accepting padded URL-safe base64 when decoding user-provided env keys). Restrict generated key file permissions to `0o600` on `#[cfg(unix)]`. Implement `Config` fields, validation, and `Config::for_test` defaults.

- [ ] **Step 6: Extend `crates/kinet-api/tests/migration_test.rs` and run tests**

Add assertions in `migration_test.rs` confirming `smtp_settings` singleton row is seeded with `enabled = false`, `port = 587`, `security = 'starttls'`, and `user_notification_preferences` / `notification_outbox` tables exist and are not in the `powersync` publication.
Run: `cd crates/kinet-api && cargo test --lib crypto config && cargo test --test migration_test`
Expected: PASS.

- [ ] **Step 7: Commit**

```bash
git add crates/kinet-api/Cargo.toml crates/kinet-api/Cargo.lock crates/kinet-api/migrations/0015_email_notifications.sql crates/kinet-api/src/crypto.rs crates/kinet-api/src/config.rs crates/kinet-api/src/lib.rs crates/kinet-api/tests/migration_test.rs
git commit -m "feat(api): add email notifications migration, AES-GCM cipher, and config"
```

---

### Task 2: SMTP Settings Repository, Startup Env Overrides, Key Rotation, and Email Transport Adapter

**Files:**
- Create: `crates/kinet-api/src/notifications/smtp.rs`
- Modify: `crates/kinet-api/src/notifications/mod.rs` (add `pub mod smtp;`)

**Interfaces:**
- Consumes: `crate::crypto::SecretCipher`, `crate::config::SmtpEnvOverrides`, `crate::error::ApiError`
- Produces (`notifications/smtp.rs`):
  - `pub const SMTP_SETTINGS_SINGLETON_ID: Uuid` (`00000000-0000-0000-0000-000000000001`)
  - `pub enum SmtpSecurity { None, Starttls, Ssl }` (`none`, `starttls`, `ssl`)
  - `pub enum PatchField<T> { Missing, Null, Value(T) }` (custom serde helper so `PATCH` distinguishes omitted vs `null` vs value)
  - `pub struct SmtpSettingsResponse` (`enabled`, `host`, `port`, `security`, `username`, `password_set`, `from_email`, `from_name`, `app_base_url_configured`, `updated_at`)
  - `pub struct UpdateSmtpSettingsRequest`
  - `pub struct ResolvedSmtpConfig` (`host`, `port`, `security`, `username`, `password`, `from_email`, `from_name`; `Debug` redacts `password`)
  - `pub struct OutboundEmailMessage` (`to`, `subject`, `body`, `message_id`, `in_reply_to`, `references`)
  - `pub struct EmailSendError { pub reason: String, pub permanent: bool }`
  - `pub trait EmailSender: Send + Sync` with async `send_batch(&self, config: &ResolvedSmtpConfig, messages: &[OutboundEmailMessage]) -> Vec<Result<(), EmailSendError>>` (or `open_session` / `send_one` so tests and worker share one clean async trait using `Pin<Box<dyn Future>>` without adding `async-trait`)
  - `pub struct LettreEmailSender` implementing `EmailSender`
  - `pub async fn get_smtp_settings(pool: &PgPool, app_base_url_configured: bool) -> Result<SmtpSettingsResponse, ApiError>`
  - `pub async fn update_smtp_settings(pool: &PgPool, cipher: &SecretCipher, req: UpdateSmtpSettingsRequest, updated_by: Option<Uuid>, app_base_url_configured: bool) -> Result<SmtpSettingsResponse, ApiError>`
  - `pub async fn resolve_smtp_config(pool: &PgPool, cipher: &SecretCipher) -> Result<SmtpResolveState, ApiError>` (`SmtpResolveState::{Disabled, Undecryptable, Ready(ResolvedSmtpConfig)}`)
  - `pub async fn apply_smtp_env_overrides(pool: &PgPool, cipher: &SecretCipher, overrides: &SmtpEnvOverrides)`
  - `pub async fn rotate_smtp_password_key(pool: &PgPool, cipher: &SecretCipher) -> Result<bool, anyhow::Error>`

- [ ] **Step 1: Write failing unit tests in `crates/kinet-api/src/notifications/smtp.rs`**

Tests:
- `patch_field_distinguishes_missing_null_and_value`: verifies JSON `{}`, `{"password": null}`, `{"password": ""}`, `{"password": "abc"}` deserialize into `Missing`, `Null`, `Value("")`, `Value("abc")`.
- `classifies_permanent_vs_transient_smtp_codes`: verifies 550/551/552/554 -> `permanent = true`; 530/534/535 (auth) -> `permanent = false`; 421/450/451/452 -> `permanent = false`; connection/timeout -> `permanent = false`.
- `build_lettre_message_sets_threading_headers_and_sanitizes_newlines`: verifies `From`, `To`, `Subject`, `Message-ID`, `In-Reply-To`, `References` headers are set and CR/LF is stripped.
- `merged_smtp_validation_rules`: rejects `enabled=true` without `host`, without `from_email`, or with `username` and no password; accepts staging `host`/`username`/`password` while `enabled=false`.

- [ ] **Step 2: Run unit tests to verify they fail**

Run: `cd crates/kinet-api && cargo test --lib notifications::smtp`
Expected: FAIL.

- [ ] **Step 3: Implement `crates/kinet-api/src/notifications/smtp.rs`**

Implement:
- `SmtpResolveState` (`Disabled`, `Undecryptable`, `Ready(ResolvedSmtpConfig)`) so callers handle undecryptable ciphertext gracefully (worker logs `ERROR` and skips; `POST /smtp/test` returns `ApiError::Validation` instead of `500` — Review Focus #2).
- `update_smtp_settings` with `password` semantics: `Missing` or `Value("")` keeps existing ciphertext; `Null` sets `NULL`; non-empty `Value(s)` encrypts via `cipher.encrypt(&s)`. Validate `port` (`1..=65535`), `from_email` (`lettre::Address` parse), no CR/LF in `host`/`username`/`from_name`.
- `LettreEmailSender`: builds `AsyncSmtpTransport::<Tokio1Executor>` with 30s timeout, `Tls::Required` (`starttls`), `Tls::Wrapper` (`ssl`), `Tls::None` (`none`), `PoolConfig::new()` for connection reuse across a batch, and optional `Credentials::new(username, password)`.
- `apply_smtp_env_overrides`: parses each set `SMTP_*` var into `UpdateSmtpSettingsRequest`; on any parse/validation error, logs `tracing::warn!` naming **only** the offending field names (never values) and leaves DB untouched.
- `rotate_smtp_password_key`: if `cipher.has_fallbacks()` and `password_ciphertext` is `Some`, calls `cipher.rotate()`, updates row if `Some(new_ct)`, and logs `WARN`.

- [ ] **Step 4: Run unit tests to verify they pass**

Run: `cd crates/kinet-api && cargo test --lib notifications::smtp`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/notifications/smtp.rs crates/kinet-api/src/notifications/mod.rs
git commit -m "feat(api): add SMTP settings repository, env overrides, and lettre transport"
```

---

### Task 3: Unified 7-Event Notification Emission, Transactional Outbox Enqueueing, and Audience Isolation

**Files:**
- Modify: `crates/kinet-api/src/schema/mod.rs` (add `priority_display_order` & `priority_label`)
- Modify: `crates/kinet-api/src/notifications/mod.rs` (7-event `NotificationType`, role filtering, in-app & email formatting, threading headers)
- Modify: `crates/kinet-api/src/notifications/emit.rs` (7-event recipient resolution, 6-level precedence, transactional `notification_outbox` enqueueing, demotion & deactivation purge)
- Modify: `crates/kinet-api/src/sync/upload.rs` (`put_ticket`, `patch_ticket`, `put_comment`)
- Modify: `crates/kinet-api/src/portal/routes.rs` (`create_ticket`, `add_comment`, `cancel_ticket`)
- Modify: `crates/kinet-api/src/tickets/reopen.rs` (`handle_reopen`)
- Modify: `crates/kinet-api/src/users/routes.rs` (`update_user` deactivation purge)
- Test: `crates/kinet-api/tests/notifications_emit_test.rs`

**Interfaces:**
- Consumes: `TicketSchemaSnapshot`, `crate::notifications::smtp::SMTP_SETTINGS_SINGLETON_ID`, `crate::auth::Role`
- Produces (`notifications/mod.rs`):
  - `NotificationType::{TicketCreated, TicketAssigned, TicketGroupAssigned, TicketStatusChanged, PublicCommentAdded, InternalCommentAdded, PriorityEscalated}`
  - `NotificationType::allowed_for_role(role: Role) -> &'static [NotificationType]`
  - `NotificationType::is_allowed_for_role(self, role: Role) -> bool`
  - `pub(crate) fn format_email_content(...) -> RenderedEmailContent` (`subject`, `body`, `message_id`, `in_reply_to`, `references`, `deep_link`)
- Produces (`notifications/emit.rs`):
  - `pub(crate) struct TicketNotificationContext<'a>` (adds `description: &'a str`, `actor_display_name: Option<&'a str>`, `app_base_url: Option<&'a str>`, `email_max_attempts: i32`)
  - `pub(crate) struct TicketNotificationChange<'a>` (adds `ticket_created: bool`, `comment_added: Option<(CommentVisibility, &'a str)>`, `priority_escalated: Option<(&'a str, &'a str)>`)
  - `pub(crate) async fn emit_ticket_notifications(...) -> Result<(), ApiError>`
  - `pub(crate) async fn purge_workbench_notifications_for_demoted_user(...) -> Result<(), ApiError>` (purges workbench notifications AND pending non-portal outbox rows)
  - `pub(crate) async fn purge_pending_outbox_for_deactivated_user(tx: &mut Transaction<'_, Postgres>, user_id: Uuid) -> Result<(), ApiError>`

- [ ] **Step 1: Write failing unit tests in `notifications/mod.rs` and failing integration tests in `tests/notifications_emit_test.rs`**

Unit tests in `notifications/mod.rs`:
- `role_allowed_notification_types_enforces_portal_boundary`: `Role::Requester` returns exactly `[TicketCreated, TicketStatusChanged, PublicCommentAdded]`; `Role::Operator`/`Role::Admin` return all 7.
- `formats_email_subjects_threading_headers_and_sanitizes_crlf_and_multibyte`: pins Review Focus #1 — `\r\nBcc: evil@example.com` in title/group name is stripped; 300-char Japanese title truncates cleanly on char boundaries; `subject` begins with `[{ticket_key}]`; `message_id` is `<notif-{outbox_id}@{domain}>`, `in_reply_to`/`references` reference `<ticket-{ticket_id}@{domain}>`; deep link uses `/ops/tickets/{id}` for operators and `/portal/tickets/{id}` for requesters (and is omitted when `app_base_url` is `None`).
- `requester_email_body_never_contains_internal_fields_or_group_names`.

Integration tests in `tests/notifications_emit_test.rs`:
- `emits_ticket_created_and_enqueues_email_for_unassigned_vs_assigned_tickets`: portal ticket creation notifies active operators (excluding actor) and enqueues outbox rows when SMTP is enabled; operator creating assigned ticket notifies assignee via `ticket_assigned` (no all-operator broadcast) and notifies requester via `ticket_created` for `inquiry`/`request` only (never for `incident`).
- `emits_public_and_internal_comments_with_strict_requester_isolation`: `internal_comment_added` notifies assignee/group/watchers ONLY (zero in-app or outbox rows for requester/participants even on `inquiry`/`request`); `public_comment_added` notifies both workbench and portal recipients.
- `portal_comment_auto_resume_deduplicates_to_single_comment_notification`: pins Review Focus #3 — requester commenting on `waiting_on_requester` ticket emits exactly 1 in-app notification (`public_comment_added`) and 1 outbox row per operator, never 2.
- `emits_priority_escalated_only_when_display_order_decreases_and_never_to_requesters`: `low -> urgent` emits `priority_escalated` to workbench recipients only; `urgent -> low` emits nothing.
- `skips_outbox_when_smtp_disabled_or_user_opted_out`: disabled SMTP inserts `notifications` with 0 `notification_outbox` rows; user preference `email_enabled = false` inserts `notifications` with 0 `notification_outbox` rows for that user while still enqueueing for other recipients.
- `demotion_and_deactivation_purge_pending_outbox_rows`: demoting operator to requester deletes pending internal/operator-ticket outbox rows while retaining `sent`/`failed` rows; deactivating user deletes their pending outbox rows.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd crates/kinet-api && cargo test --lib notifications && cargo test --test notifications_emit_test`
Expected: FAIL.

- [ ] **Step 3: Implement `schema/mod.rs` priority helpers, `notifications/mod.rs` formatting, `notifications/emit.rs` emission & outbox enqueueing, and wire all 7 trigger sites**

Wire every mutation path:
- `sync/upload.rs::put_ticket` (pass `ticket_created: true`, `newly_assigned_user_id`, `newly_assigned_group_id`)
- `sync/upload.rs::patch_ticket` (detect `priority_escalated` via `schema.priority_display_order(&merged.priority) < schema.priority_display_order(&row.priority)`)
- `sync/upload.rs::put_comment` (query ticket metadata & emit `comment_added: Some((visibility, &body))`)
- `portal/routes.rs::create_ticket` (emit `ticket_created: true`)
- `portal/routes.rs::add_comment` (always call `emit_ticket_notifications` with `comment_added: Some((CommentVisibility::Public, &body))` plus `status_changed` when auto-resumed)
- `portal/routes.rs::cancel_ticket` and `tickets/reopen.rs::handle_reopen` (pass new context fields from `state.config`)
- `users/routes.rs::update_user` (call `purge_pending_outbox_for_deactivated_user` when `deactivated`)

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd crates/kinet-api && cargo test --lib notifications && cargo test --test notifications_emit_test --test portal_test --test sync_upload_test --test users_test`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/schema/mod.rs crates/kinet-api/src/notifications/ crates/kinet-api/src/sync/upload.rs crates/kinet-api/src/portal/routes.rs crates/kinet-api/src/tickets/reopen.rs crates/kinet-api/src/users/routes.rs crates/kinet-api/tests/notifications_emit_test.rs
git commit -m "feat(api): emit unified 7-event in-app and email outbox notifications"
```

---

### Task 4: HA-Safe Background Email Delivery Worker & CLI Subcommand

**Files:**
- Create: `crates/kinet-api/src/notifications/worker.rs`
- Modify: `crates/kinet-api/src/notifications/mod.rs` (add `pub mod worker;`)
- Modify: `crates/kinet-api/src/lib.rs` (add `cipher` and `email_sender` to `AppState`)
- Modify: `crates/kinet-api/src/main.rs` (startup key rotation, `SMTP_*` env overrides, in-process worker spawn/shutdown, `email-worker` CLI subcommand)
- Modify: `crates/kinet-api/tests/common/mod.rs` (wire `SecretCipher::for_test_ephemeral()` and injectable `MockEmailSender` in `test_app_with_config`)
- Create: `crates/kinet-api/tests/email_worker_test.rs`

**Interfaces:**
- Consumes: `SecretCipher`, `EmailWorkerConfig`, `EmailSender`, `resolve_smtp_config`, `apply_smtp_env_overrides`, `rotate_smtp_password_key`
- Produces (`notifications/worker.rs`):
  - `pub const EMAIL_WORKER_ADVISORY_LOCK_ID: i64` (`0x6b696e65745f656d`)
  - `pub fn backoff_delay_secs(attempts: i32, jitter_sample_0_to_1: f64) -> f64` (`min(15.0 * 2^attempts, 3600.0) * (0.8 + 0.4 * sample)`)
  - `pub async fn is_outbox_recipient_eligible(executor, recipient_user_id: Option<Uuid>, ticket_id: Option<Uuid>, notification_type: &str) -> Result<bool, sqlx::Error>` (reused by both worker send-time guard and Task 5's `POST .../retry`!)
  - `pub struct EmailQueueWorker` with `run_once(&self) -> Result<usize, anyhow::Error>` and `run_forever(&self, shutdown: tokio::sync::watch::Receiver<bool>)`
  - `pub fn spawn_email_worker(pool: PgPool, config: EmailWorkerConfig, cipher: Arc<SecretCipher>, sender: Arc<dyn EmailSender>) -> tokio::task::JoinHandle<()>`

- [ ] **Step 1: Write failing unit tests in `worker.rs` / `main.rs` and failing integration tests in `tests/email_worker_test.rs`**

Unit tests:
- `backoff_delay_doubles_and_caps_at_one_hour_with_jitter`: checks `attempts=0` (`12.0..=18.0`), `attempts=1` (`24.0..=36.0`), `attempts=10` (`2880.0..=4320.0`).
- `parses_email_worker_cli_subcommand` in `main.rs`.

Integration tests in `tests/email_worker_test.rs`:
- `delivers_pending_outbox_row_and_marks_sent`: enqueues row, runs `worker.run_once()`, asserts `MockEmailSender` received exact recipient/subject/headers/body and DB row transitioned to `sent` with `attempts = 1`, `sent_at IS NOT NULL`, `lease_expires_at IS NULL`.
- `retries_transient_error_until_max_attempts_then_dead_letters`: configures `MockEmailSender` with transient failure (`permanent: false`, `max_attempts = 2`); first pass sets `status = 'pending'`, `attempts = 1`, `next_attempt_at > NOW()`, `last_error` set; after advancing `next_attempt_at`, second pass sets `status = 'failed'`, `attempts = 2`.
- `permanent_error_dead_letters_on_first_attempt`: `permanent: true` transitions straight to `status = 'failed'`, `attempts = 1`.
- `reclaims_expired_lease_without_incrementing_attempts`: seeds row in `status = 'sending'` with `lease_expires_at` in the past and `attempts = 0`; `run_once()` reclaims and delivers it with final `attempts = 1`.
- `advisory_lock_prevents_concurrent_active_senders`: holds `pg_try_advisory_lock(EMAIL_WORKER_ADVISORY_LOCK_ID)` on one connection and verifies a second connection's `pg_try_advisory_lock` returns `false` until the first releases.
- `send_time_eligibility_guard_blocks_deactivated_or_demoted_recipient`: creates a pending `internal_comment_added` outbox row for an operator, demotes them to `requester` directly in SQL (bypassing pending purge to simulate an in-flight `sending` race), runs `run_once()`, asserts `MockEmailSender` sent **0** messages and row settled to `status = 'failed'`, `last_error = 'recipient no longer eligible'`.
- `purges_old_sent_rows_while_retaining_failed_dead_letters`: seeds `sent` row older than retention and `failed` row older than retention; `run_once()` deletes only the `sent` row.
- `undecryptable_smtp_password_skips_pass_without_panicking`: pins Review Focus #2 for worker.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd crates/kinet-api && cargo test --lib notifications::worker && cargo test --test email_worker_test`
Expected: FAIL.

- [ ] **Step 3: Implement `worker.rs`, update `lib.rs`, `main.rs`, and `tests/common/mod.rs`**

Implement `EmailQueueWorker` per Spec Section 7, wire `AppState { ..., cipher, email_sender }`, update `main.rs` (`Serve` runs `rotate_smtp_password_key` + `apply_smtp_env_overrides` and spawns email worker when `config.email_worker.in_process`; `EmailWorker` subcommand runs standalone worker loop until `shutdown_signal()`).

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd crates/kinet-api && cargo test --lib && cargo test --test email_worker_test`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/notifications/worker.rs crates/kinet-api/src/notifications/mod.rs crates/kinet-api/src/lib.rs crates/kinet-api/src/main.rs crates/kinet-api/tests/common/mod.rs crates/kinet-api/tests/email_worker_test.rs
git commit -m "feat(api): add HA-safe email outbox worker and email-worker CLI subcommand"
```

---

### Task 5: Preferences, Admin SMTP, and Admin Outbox REST Endpoints + OpenAPI & TS Bindings

**Files:**
- Create: `crates/kinet-api/src/notifications/preferences.rs`
- Create: `crates/kinet-api/src/notifications/admin_routes.rs`
- Modify: `crates/kinet-api/src/notifications/mod.rs` (merge preference & admin routers into `notifications::router()`)
- Modify: `crates/kinet-api/src/openapi.rs` (register all 9 new endpoints & schemas, update `expected_paths` unit test)
- Regenerate: `crates/kinet-api/openapi.json`
- Regenerate: `web/src/generated/api/`
- Create: `crates/kinet-api/tests/email_notifications_api_test.rs`
- Modify: `crates/kinet-api/tests/notifications_api_test.rs` (if needed for 7 types)

**Interfaces:**
- Consumes: `crate::notifications::smtp::*`, `crate::notifications::worker::is_outbox_recipient_eligible`, `crate::query::parse_list_query`, `AdminUser`, `AuthUser`
- Produces HTTP endpoints:
  - `GET /api/v1/notifications/preferences` (`notifications_get_preferences`)
  - `PATCH /api/v1/notifications/preferences` (`notifications_update_preferences`)
  - `GET /api/v1/admin/notifications/smtp` (`admin_get_smtp_settings`)
  - `PATCH /api/v1/admin/notifications/smtp` (`admin_update_smtp_settings`)
  - `POST /api/v1/admin/notifications/smtp/test` (`admin_send_smtp_test_email`)
  - `GET /api/v1/admin/notifications/outbox` (`admin_list_notification_outbox`)
  - `GET /api/v1/admin/notifications/outbox/{id}` (`admin_get_notification_outbox_item`)
  - `POST /api/v1/admin/notifications/outbox/{id}/retry` (`admin_retry_notification_outbox_item`)
  - `DELETE /api/v1/admin/notifications/outbox/{id}` (`admin_delete_notification_outbox_item`)

- [ ] **Step 1: Write failing integration tests in `crates/kinet-api/tests/email_notifications_api_test.rs`**

Cover:
- Role gating: `operator` and `requester` receive `403 Forbidden` on all `/api/v1/admin/notifications/*` routes.
- `GET`/`PATCH /api/v1/admin/notifications/smtp`: default disabled state, password write-only (`password_set: true`, never echoed), blank/omitted password preserves existing, explicit `null` clears password, merged validation rejects `enabled: true` without `host`/`from_email` or `username` without password (Review Focus #2).
- `POST /api/v1/admin/notifications/smtp/test`: returns `400` when disabled or undecryptable (Review Focus #2); when enabled, sends fixed test email **only** to calling admin's own email and returns `200 { sent_to }`; returns `502` when mock `EmailSender` fails.
- `GET`/`PATCH /api/v1/notifications/preferences`: requester gets exactly 3 defaults (`email_enabled: true`) and gets `400` when trying to update `internal_comment_added`; operator gets all 7 and can toggle them off/on; `email_delivery_enabled` mirrors `smtp_settings.enabled`.
- `GET /api/v1/admin/notifications/outbox` & `GET .../{id}`: pagination, filtering by `status`/`channel`/`notification_type`/`recipient`/`ticket_id`, sorting, and accurate `pending_count`/`sending_count`/`sent_count`/`failed_count`.
- `POST /api/v1/admin/notifications/outbox/{id}/retry`: resets eligible `failed` row to `pending` (`attempts=0`, `last_error=null`); returns `409` for `pending`/`sent` rows AND returns `409` when recipient was deactivated or demoted out of eligibility (Review Focus #5).
- `DELETE /api/v1/admin/notifications/outbox/{id}`: returns `204` for `sent`/`failed`, `409` for `pending`/`sending`, `404` for unknown ID.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd crates/kinet-api && cargo test --test email_notifications_api_test`
Expected: FAIL.

- [ ] **Step 3: Implement `preferences.rs`, `admin_routes.rs`, wire into `notifications/mod.rs` and `openapi.rs`**

Ensure every public struct/field/handler has `///` doc comments and `#[utoipa::path(...)]` / `#[derive(ToSchema)]` annotations matching `kinet`'s OpenAPI conventions.

- [ ] **Step 4: Regenerate OpenAPI spec and TypeScript client bindings**

Run:
```bash
cd crates/kinet-api && cargo run --bin export-openapi
cd ../../web && npm run generate:api
```
Expected: `crates/kinet-api/openapi.json` and `web/src/generated/api/` updated cleanly.

- [ ] **Step 5: Run backend tests**

Run: `cd crates/kinet-api && cargo test --lib openapi && cargo test --test email_notifications_api_test --test openapi_scalar_test --test notifications_api_test`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add crates/kinet-api/src/notifications/ crates/kinet-api/src/openapi.rs crates/kinet-api/openapi.json crates/kinet-api/tests/email_notifications_api_test.rs web/src/generated/api/
git commit -m "feat(api): add admin SMTP/outbox and user notification preferences endpoints"
```

---

### Task 6: Shared Notification Types, Preferences UI, 7-Event History, and Deep-Link Routing (`web/`)

**Files:**
- Modify: `web/src/shared/types.ts`
- Modify: `web/src/shared/notifications/api.ts`
- Modify: `web/src/shared/notifications/format.ts`
- Create: `web/src/shared/notifications/NotificationPreferencesCard.tsx`
- Modify: `web/src/shared/ProfileView.tsx` (render `NotificationPreferencesCard`)
- Modify: `web/src/shared/notifications/NotificationHistoryView.tsx` (7-type badges + optional `onOpenPreferences` button)
- Modify: `web/src/App.tsx` (honor safe same-workspace `location.state.from` in `PublicLoginRoute`)
- Modify: `web/src/portal/PortalApp.tsx` (3 portal notification types + `onOpenPreferences`)
- Modify: `web/src/ops/OpsApp.tsx` (consume `/ops/tickets/:ticketId` deep link on mount with `hasSynced` archive fallback + `onOpenPreferences`)
- Create: `web/src/shared/notifications/__tests__/NotificationPreferencesCard.test.tsx`
- Create: `web/src/__tests__/App.deep-link.test.tsx`
- Modify: `web/src/shared/notifications/__tests__/NotificationHistoryView.test.tsx` (if assertions enumerate 3 types)

**Interfaces:**
- Consumes: `/api/v1/notifications/preferences` (`GET`, `PATCH`)
- Produces:
  - `web/src/shared/types.ts`: `NOTIFICATION_TYPES` (all 7), `SmtpSecurity`, `SmtpSettingsResponse`, `UpdateSmtpSettingsRequest`, `NotificationPreferenceItem`, `NotificationPreferencesResponse`, `OutboxStatus`, `NotificationOutboxRecord`, `NotificationOutboxListResponse`
  - `web/src/shared/notifications/api.ts`: `getNotificationPreferences()`, `updateNotificationPreferences(items)`
  - `web/src/shared/notifications/NotificationPreferencesCard.tsx`: `export function NotificationPreferencesCard()` (zero WASM/PowerSync imports)

- [ ] **Step 1: Write failing frontend tests**

- `NotificationPreferencesCard.test.tsx`: renders 3 switches for a requester and 7 for an operator; shows administrator-disabled info notice when `email_delivery_enabled: false`; toggling a switch sends `PATCH /api/v1/notifications/preferences` and updates state; reverts and shows inline error alert on failure.
- `App.deep-link.test.tsx`: pins Review Focus #4 — after signing in as a requester with `location.state.from = { pathname: '/portal/tickets/abc' }`, redirects to `/portal/tickets/abc`; with `from = { pathname: '/ops/tickets/abc' }` (cross-role) or `//evil.example`, redirects to `/portal`; after signing in as an operator with `from = { pathname: '/ops/tickets/abc' }`, redirects to `/ops/tickets/abc`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd web && npm test -- --run src/shared/notifications/__tests__/NotificationPreferencesCard.test.tsx src/__tests__/App.deep-link.test.tsx`
Expected: FAIL.

- [ ] **Step 3: Implement shared types, API/format helpers, `NotificationPreferencesCard`, `ProfileView`, `NotificationHistoryView`, `App.tsx`, `PortalApp.tsx`, and `OpsApp.tsx` deep-link handling**

Ensure:
- `NotificationPreferencesCard` uses shadcn/ui `Card`, `Switch`, `Alert` (`web/src/components/ui/`) and zero imports from `web/src/ops/` or PowerSync.
- `App.tsx::resolveSafePostLoginRoute(from, role)` accepts only relative single-slash paths (starts with `/` and not `//`) matching `/ops` (`isWorkbenchRole(role)`) or `/portal` (`!isWorkbenchRole(role)`).
- `OpsApp.tsx` extracts `/ops/tickets/:ticketId` via `useLocation()` on mount, opens the tab as soon as the ticket is found in local SQLite, falls back to `ArchiveSearchView` once `status.hasSynced` is `true`, and cleans the URL via `navigate('/ops', { replace: true })`.

- [ ] **Step 4: Run build and tests to verify they pass**

Run: `cd web && npm run build && npm test -- --run`
Expected: PASS (including `bundle-isolation.test.ts`).

- [ ] **Step 5: Commit**

```bash
git add web/src/shared/ web/src/App.tsx web/src/portal/PortalApp.tsx web/src/ops/OpsApp.tsx web/src/__tests__/
git commit -m "feat(web): add notification preferences UI, 7-event types, and deep-link routing"
```

---

### Task 7: Admin UI — Administration -> Notifications & Integrations (`web/src/ops/`)

**Files:**
- Create: `web/src/ops/notificationsAdminApi.ts`
- Create: `web/src/ops/components/NotificationsAdminView.tsx`
- Modify: `web/src/ops/components/TicketSidebar.tsx` (add admin-only `INT` / `Notifications & Integrations` nav item)
- Modify: `web/src/ops/OpsApp.tsx` (wire `notificationsAdmin` view state and sidebar callback)
- Create: `web/src/ops/components/__tests__/NotificationsAdminView.test.tsx`
- Modify: `web/src/ops/components/__tests__/TicketSidebar.test.tsx` (cover new admin nav item)

**Interfaces:**
- Consumes: `/api/v1/admin/notifications/smtp*`, `/api/v1/admin/notifications/outbox*`, `useAdminRequest`, shadcn/ui `Tabs`, `Card`, `Switch`, `Select`, `Input`, `Button`, `DataTable`, `Badge`, `Dialog`, `AlertDialog`, `Alert`
- Produces:
  - `web/src/ops/components/NotificationsAdminView.tsx`: `export function NotificationsAdminView({ onBack }: NotificationsAdminViewProps)`

- [ ] **Step 1: Write failing tests in `web/src/ops/components/__tests__/NotificationsAdminView.test.tsx`**

Tests:
- `loads_and_saves_smtp_settings_preserving_and_clearing_password`: loads settings with `password_set: true` (renders `"Saved"` placeholder), saving without typing a password omits `password`; checking "Clear saved password" sends `password: null`; shows `APP_BASE_URL` missing banner when `app_base_url_configured: false`.
- `sends_test_email_to_current_admin_and_reports_result`: clicks **Send Test Email**, calls `POST /api/v1/admin/notifications/smtp/test`, renders confirmation naming `sent_to`; displays error alert on failure.
- `lists_filters_inspects_retries_and_deletes_outbox_deliveries`: switches to **Delivery Queue** tab, shows status counts, filters to `Failed`, opens Inspect dialog showing `last_error` and plain-text body, clicks **Retry** (`POST .../retry`), and confirms **Delete** via `AlertDialog` (`DELETE .../{id}`).

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd web && npm test -- --run src/ops/components/__tests__/NotificationsAdminView.test.tsx`
Expected: FAIL.

- [ ] **Step 3: Implement `notificationsAdminApi.ts`, `NotificationsAdminView.tsx`, and wire into `TicketSidebar.tsx` & `OpsApp.tsx`**

Follow `DESIGN.md` tokens and existing admin view layout (`UserManagementView` / `QueuesView`). Ensure `ConflictToast` / modal layering stays clean (`z-50` Radix overlays).

- [ ] **Step 4: Run frontend build and full test suite**

Run: `cd web && npm run build && npm test -- --run`
Expected: PASS (all unit/component tests + `bundle-isolation.test.ts` green).

- [ ] **Step 5: Commit**

```bash
git add web/src/ops/
git commit -m "feat(web): add Administration Notifications & Integrations view"
```

---

### Task 8: Compose/AWS Config, Bilingual Manual (`en` & `ja`), and Final Verification

**Files:**
- Modify: `docker-compose.yml`
- Modify: `infra/aws/docker-compose.yml`
- Modify: `infra/aws/demo-reset.sql`
- Modify: `website/docs/guides/notifications.md` & `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/notifications.md`
- Modify: `website/docs/guides/administration.md` & `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/administration.md`
- Modify: `website/docs/operations/configuration.md` & `website/i18n/ja/docusaurus-plugin-content-docs/current/operations/configuration.md`
- Modify: `website/docs/operations/deployment.md` & `website/i18n/ja/docusaurus-plugin-content-docs/current/operations/deployment.md`

- [ ] **Step 1: Update `docker-compose.yml`, `infra/aws/docker-compose.yml`, and `infra/aws/demo-reset.sql`**

- Add optional `APP_BASE_URL`, `SECRET_ENCRYPTION_KEY`, `SECRET_ENCRYPTION_KEY_FALLBACKS`, `SMTP_*`, and `EMAIL_*` env passthroughs to `kinet-api` in both compose files (defaulting `APP_BASE_URL` in `infra/aws/docker-compose.yml` to `${APP_BASE_URL:-${APP_URL}}` and keeping SMTP disabled by default).
- Add `DELETE FROM notification_outbox;` and `DELETE FROM user_notification_preferences;` to `infra/aws/demo-reset.sql` before `DELETE FROM tickets;`.

- [ ] **Step 2: Update English and Japanese manual pages with matching `{#anchor}` heading IDs**

Update both `website/docs/` and `website/i18n/ja/docusaurus-plugin-content-docs/current/`:
- `guides/notifications.md`: document all 7 event types, email delivery (threading, role-based deep links, requester audience filtering), delivery queue retries & dead letters, and per-user email preferences in Profile.
- `guides/administration.md`: document **Notifications & Integrations** (SMTP configuration, write-only password, self-addressed test email, Delivery Queue inspection/retry/delete).
- `operations/configuration.md`: document `APP_BASE_URL`, `SECRET_ENCRYPTION_KEY` / `SECRET_KEY_FILE` / `SECRET_ENCRYPTION_KEY_FALLBACKS` (including key rotation), `SMTP_*` startup overrides, and `EMAIL_*` worker tunables.
- `operations/deployment.md`: document in-process default (`EMAIL_WORKER_IN_PROCESS=true`) vs dedicated `kinet-api email-worker` process layout and HA failover behavior.

- [ ] **Step 3: Run full-repo static checks, tests, and bilingual manual build**

Run:
```bash
cd crates/kinet-api && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cd ../../web && npm run build && npm test -- --run
cd ../website && npm run build
```
Expected: All commands exit 0 with zero warnings/errors.

- [ ] **Step 4: Commit**

```bash
git add docker-compose.yml infra/aws/docker-compose.yml infra/aws/demo-reset.sql website/
git commit -m "docs(infra): add SMTP env config, demo reset cleanup, and bilingual manuals"
```
