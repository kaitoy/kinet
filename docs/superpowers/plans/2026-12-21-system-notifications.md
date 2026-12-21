# System Notifications Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add `a2flow`-style in-app system notifications (app-bar bell with unread badge and unread-only dropdown, plus a full sortable/filterable notification history view with delete confirmation) across both the Operator Workbench (`/ops/*`) and the Requester Portal (`/portal/*`).

**Architecture:** Persist per-user notifications transactionally in a new PostgreSQL `notifications` table inside the same transaction as ticket assignment, status change, reopen, portal auto-resume, and portal cancel mutations, with workbench-notification cleanup on role demotion. Expose four `AuthUser`-scoped REST endpoints under `/api/v1/notifications` reusing `crates/kinet-api/src/query.rs`, regenerate OpenAPI + TypeScript bindings, and mount shared zero-WASM notification state (10s + 0–2s jitter chained polling) and UI components from `web/src/shared/notifications/` into both `OpsWorkspaceShell` and `PortalApp`.

**Tech Stack:** Rust (`Axum`, `SQLx`, `utoipa`, PostgreSQL 17), TypeScript + React 19 + Tailwind CSS v4 + shadcn/ui (Radix UI, `lucide-react`, `@tanstack/react-virtual` via `DataTable`), `@hey-api/openapi-ts`, Vitest + Testing Library, Docusaurus (`en` + `ja`).

**Spec:** `docs/superpowers/specs/2026-12-21-system-notifications-design.md`

## Global Constraints

- All code comments, documentation (except `website/i18n/ja/`), commit messages, and new spec/plan text must be written in English.
- Every public/exported Rust symbol (`///` / `//!`) and TypeScript symbol (`/** ... */`) added or modified must include documentation comments.
- Notifications are strictly in-app (no SMTP/email delivery, no PowerSync publication entry, no SSE).
- No self-notifications (`recipient_id == actor_id`); cross-user `PATCH`/`DELETE` returns `404 Not Found`.
- Requesters only receive `ticket_status_changed` notifications for `inquiry` and `request` tickets they own (`requester_id`) or participate in (`participant`), and never see internal metadata or internal ticket types.
- `web/src/shared/` and `web/src/portal/` must never import `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite` (enforced by `web/src/ops/__tests__/bundle-isolation.test.ts`).
- Polling runs every `10_000` ms + random jitter in `[0, 2_000)` ms using chained `setTimeout`, pausing when `document.visibilityState === 'hidden'` and refreshing immediately when visible again.
- Static checks (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `npm run build`, `npm test -- --run`, `cd website && npm run build`) must all pass.

## Review Focus

1. **Multi-byte Unicode ticket title truncation (`notifications/mod.rs`):** Japanese or emoji ticket titles longer than 200 characters must truncate by Unicode scalar values (`chars().take(200)`) with `…`, never panicking on UTF-8 byte boundaries. (Pinned in Task 1)
2. **Internal ticket / non-workbench recipient boundary (`notifications/emit.rs`):** Status changes on internal ticket types (`incident`, `problem`, `change_request`, `release`) whose `requester_id` is a `requester` user must emit zero notifications to that requester, and inactive users never receive notifications. (Pinned in Task 2)
3. **Stale in-flight poll resolving after user switch or sign-out (`NotificationsContext.tsx`):** A poll started for User A that resolves after User B signs in (or User A signs out) must be discarded and never overwrite User B's unread items or badge. (Pinned in Task 4)
4. **In-flight poll racing an optimistic `markRead` / `markAllRead` (`NotificationsContext.tsx`):** A poll started before `markRead(id)` or `markAllRead()` that resolves afterward must not resurrect the just-read notification into the bell dropdown. (Pinned in Task 4)
5. **Deleting the last notification on page 2+ (`NotificationHistoryView.tsx`):** Deleting the sole remaining item on a page with `offset > 0` must step `offset` back by one page so the user is not stranded on an empty page while older notifications exist. (Pinned in Task 5)

---

## File Structure

### Backend (`crates/kinet-api/`)
- Create `crates/kinet-api/migrations/0012_notifications.sql` — `notifications` table, check constraint, and indexes (`user_id + created_at`, partial unread index, `ticket_id`).
- Modify `crates/kinet-api/src/schema/mod.rs` — add `TicketSchemaSnapshot::status_label`.
- Create `crates/kinet-api/src/notifications/mod.rs` — DTOs (`NotificationType`, `NotificationRecord`, `NotificationListResponse`, `UpdateNotificationRequest`, `MarkAllReadResponse`), title/body/payload builders, and module exports.
- Create `crates/kinet-api/src/notifications/emit.rs` — transactional notification emission (`emit_ticket_notifications`), recipient resolution, per-operation deduplication/priority, and demotion cleanup (`purge_workbench_notifications_for_demoted_user`).
- Create `crates/kinet-api/src/notifications/routes.rs` — `GET /api/v1/notifications`, `PATCH /api/v1/notifications/{id}`, `POST /api/v1/notifications/read-all`, `DELETE /api/v1/notifications/{id}` using `AuthUser` and `parse_list_query`.
- Modify `crates/kinet-api/src/sync/upload.rs` — emit notifications in `put_ticket` and `patch_ticket`.
- Modify `crates/kinet-api/src/tickets/reopen.rs` — emit notifications in `handle_reopen`.
- Modify `crates/kinet-api/src/portal/routes.rs` — emit notifications in `add_comment` (auto-resume) and `cancel_ticket`.
- Modify `crates/kinet-api/src/users/routes.rs` — purge workbench/non-portal notifications in `update_user` on demotion to `requester`.
- Modify `crates/kinet-api/src/lib.rs` and `crates/kinet-api/src/openapi.rs` — wire module, router, and OpenAPI docs.
- Regenerate `crates/kinet-api/openapi.json` and `web/src/generated/api/*`.
- Create `crates/kinet-api/tests/notifications_emit_test.rs` and `crates/kinet-api/tests/notifications_api_test.rs`.

### Frontend (`web/src/`)
- Modify `web/src/shared/types.ts` — export notification TypeScript types.
- Create `web/src/shared/notifications/format.ts` — shared relative/full timestamps, type labels, and 10s+jitter delay calculator.
- Create `web/src/shared/notifications/api.ts` — `apiFetch` wrappers for all 4 notification endpoints.
- Create `web/src/shared/notifications/NotificationsContext.tsx` — provider + `useNotifications` hook with chained 10s+jitter polling, visibility pause/resume, request-epoch race guards, and optimistic mutations.
- Create `web/src/shared/notifications/NotificationPanel.tsx` — portaled `z-50` `role="dialog"` unread dropdown.
- Create `web/src/shared/notifications/NotificationBell.tsx` — app-bar bell trigger + `99+` badge + panel.
- Create `web/src/shared/notifications/NotificationHistoryView.tsx` — sortable/filterable `DataTable` history view with `ColumnPicker`, pagination, mark-read, ticket open, and `AlertDialog` delete confirmation.
- Modify `web/src/ops/components/TicketSidebar.tsx`, `web/src/ops/components/ArchiveSearchView.tsx`, `web/src/ops/OpsApp.tsx` — `/ops` header bell, sidebar `History -> Notifications`, active tab open + archived ticket fallback.
- Modify `web/src/portal/PortalApp.tsx` — `/portal` header bell and `/portal/notifications` route.
- Create `web/src/shared/notifications/__tests__/notifications-context.test.tsx`, `web/src/shared/notifications/__tests__/notification-ui.test.tsx`, `web/src/ops/__tests__/notifications-ops.test.tsx`, `web/src/portal/__tests__/notifications-portal.test.tsx`.

### Manual Site (`website/`)
- Create `website/docs/guides/notifications.md` and `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/notifications.md`.
- Modify `website/sidebars.ts`, `website/docs/guides/operator-workbench.md`, `website/docs/guides/requester-portal.md`, and their Japanese translations.

---

### Task 1: Database Migration, Notification Core Types, and Status Label Resolution

**Files:**
- Create: `crates/kinet-api/migrations/0012_notifications.sql`
- Modify: `crates/kinet-api/src/schema/mod.rs`
- Create: `crates/kinet-api/src/notifications/mod.rs`
- Modify: `crates/kinet-api/src/lib.rs`
- Test: unit tests in `crates/kinet-api/src/notifications/mod.rs` and `crates/kinet-api/src/schema/mod.rs`; migration check in `crates/kinet-api/tests/migration_test.rs`

**Interfaces:**
- Consumes: `crate::domain::TicketType`, `crate::schema::TicketSchemaSnapshot`, `crate::error::ApiError`.
- Produces:
  - `TicketSchemaSnapshot::status_label(&self, ticket_type: TicketType, status_key: &str) -> String`
  - `pub enum NotificationType { TicketAssigned, TicketGroupAssigned, TicketStatusChanged }` with `parse(&str) -> Result<Self, ApiError>` and `as_str(&self) -> &'static str`
  - `pub struct NotificationRecord`, `NotificationListResponse`, `UpdateNotificationRequest`, `MarkAllReadResponse` (all deriving `ToSchema`)
  - `pub(crate) fn format_notification_content(kind: NotificationType, ticket_key: &str, ticket_type: TicketType, ticket_title: &str, group: Option<(Uuid, &str)>, status_change: Option<(&str, &str, &str, &str)>) -> (String, Option<String>, serde_json::Value)`

- [ ] **Step 1: Add migration `crates/kinet-api/migrations/0012_notifications.sql`**

Create the `notifications` table exactly as specified in Spec Section 4 (`id`, `user_id` `ON DELETE CASCADE`, `ticket_id` `ON DELETE CASCADE`, `actor_id` `ON DELETE SET NULL`, `notification_type` with `CHECK`, `title`, `body`, `payload`, `read`, `created_at`) plus `idx_notifications_user_created`, `idx_notifications_user_unread` (`WHERE read = FALSE`), and `idx_notifications_ticket_id`. Do **not** add `notifications` to the `powersync` publication.

- [ ] **Step 2: Write failing unit tests for `status_label` and `format_notification_content`**

In `crates/kinet-api/src/schema/mod.rs` (tests module), add a test verifying `TicketSchemaSnapshot::status_label` returns the configured option label (e.g. `"Waiting on Requester"` for `waiting_on_requester`) and falls back to title-cased snake case (e.g. `"Custom Wait"` for `"custom_wait"`) when absent.

In `crates/kinet-api/src/notifications/mod.rs` (tests module), add unit tests asserting:
1. `ticket_assigned`: `title == "INC-42 assigned to you"`, `body == Some("Database latency spike")`, `payload` contains `ticket_key`, `ticket_type`, `ticket_title`.
2. `ticket_group_assigned`: `title == "INC-42 assigned to Platform Ops"`, `body == Some("Database latency spike")`, `payload` contains `group_id` and `group_name`.
3. `ticket_status_changed`: `title == "REQ-18 status changed to In Progress"`, `body == Some("VPN access (New → In Progress)")`, `payload` contains `from_status`, `to_status`, `from_status_label`, `to_status_label` and does **not** contain `group_id` or `group_name`.
4. **Review Focus #1 (Unicode truncation):** Passing a 250-character Japanese title (e.g. `"あ".repeat(250)`) produces a body truncated to 200 Unicode scalar values followed by `"…"` without panicking, and `NotificationType::parse` accepts all 3 snake_case strings and rejects unknown values with `ApiError::Validation`.

- [ ] **Step 3: Run unit tests to verify they fail**

Run: `cd crates/kinet-api && cargo test --lib notifications`
Expected: FAIL (module/functions not yet implemented).

- [ ] **Step 4: Implement `TicketSchemaSnapshot::status_label` and `crates/kinet-api/src/notifications/mod.rs`**

- Implement `TicketSchemaSnapshot::status_label(&self, ticket_type: TicketType, status_key: &str) -> String` in `crates/kinet-api/src/schema/mod.rs` (looking up matching `option_key` in `self.status_field(ticket_type)`, else title-casing `_`-separated segments).
- Create `crates/kinet-api/src/notifications/mod.rs` defining `NotificationType`, `NotificationRecord`, `NotificationListResponse`, `UpdateNotificationRequest`, `MarkAllReadResponse`, `truncate_chars(text: &str, max_chars: usize) -> String`, and `format_notification_content(...)` with `///` doc comments on all public items.
- Expose `pub mod notifications;` in `crates/kinet-api/src/lib.rs`.
- Extend `crates/kinet-api/tests/migration_test.rs` (if it checks table presence) to verify `notifications` exists and is **not** in `pg_publication_tables` for `powersync`.

- [ ] **Step 5: Run unit & migration tests**

Run: `cd crates/kinet-api && cargo test --lib notifications && cargo test --lib schema`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add crates/kinet-api/migrations/0012_notifications.sql crates/kinet-api/src/schema/mod.rs crates/kinet-api/src/notifications/mod.rs crates/kinet-api/src/lib.rs crates/kinet-api/tests/migration_test.rs
git commit -m "feat(api): add notifications migration, DTOs, and formatting helpers"
```

---

### Task 2: Transactional Notification Emitter, Ticket Write Hooks, and Role Demotion Cleanup

**Files:**
- Create: `crates/kinet-api/src/notifications/emit.rs`
- Modify: `crates/kinet-api/src/notifications/mod.rs`
- Modify: `crates/kinet-api/src/sync/upload.rs` (`put_ticket`, `patch_ticket`, `TicketLockRow`)
- Modify: `crates/kinet-api/src/tickets/reopen.rs` (`handle_reopen`, `ReopenLockRow`)
- Modify: `crates/kinet-api/src/portal/routes.rs` (`add_comment`, `cancel_ticket`, `PortalTicketLockRow`, `lock_portal_ticket`, `lock_own_portal_ticket`)
- Modify: `crates/kinet-api/src/users/routes.rs` (`update_user`)
- Test: Create `crates/kinet-api/tests/notifications_emit_test.rs`

**Interfaces:**
- Consumes: `NotificationType`, `format_notification_content` from Task 1; `TicketSchemaSnapshot::status_label`; `crate::portal::routes::portal_access_predicate`.
- Produces:
  - `pub(crate) struct TicketNotificationContext<'a> { pub ticket_id: Uuid, pub ticket_key: &'a str, pub ticket_type: TicketType, pub title: &'a str, pub actor_id: Uuid, pub current_assignee_id: Option<Uuid>, pub current_assignee_group_id: Option<Uuid>, pub current_requester_id: Option<Uuid> }`
  - `pub(crate) struct TicketNotificationChange<'a> { pub newly_assigned_user_id: Option<Uuid>, pub newly_assigned_group_id: Option<Uuid>, pub status_changed: Option<(&'a str, &'a str)> }`
  - `pub(crate) async fn emit_ticket_notifications(tx: &mut Transaction<'_, Postgres>, schema: &TicketSchemaSnapshot, ctx: &TicketNotificationContext<'_>, change: &TicketNotificationChange<'_>) -> Result<(), ApiError>`
  - `pub(crate) async fn purge_workbench_notifications_for_demoted_user(tx: &mut Transaction<'_, Postgres>, user_id: Uuid) -> Result<(), ApiError>`

- [ ] **Step 1: Write failing SQLx integration tests in `crates/kinet-api/tests/notifications_emit_test.rs`**

Add `#[sqlx::test(migrations = "./migrations")]` tests covering:
1. `put_ticket` assignment emission:
   - Creating a ticket with `assignee_id` notifies the assignee (`ticket_assigned`) and does not emit `ticket_status_changed`.
   - Creating a ticket with `assignee_group_id` notifies every active workbench member of the group (`ticket_group_assigned`), excluding inactive members and the actor.
   - Creating a ticket with both `assignee_id = bob` and `assignee_group_id = g` (where `bob` and `charlie` are in `g`) gives `bob` exactly 1 `ticket_assigned` and `charlie` exactly 1 `ticket_group_assigned`.
   - Self-assignment (`actor == assignee_id`) emits 0 notifications; replaying the same `PUT` op (idempotent retry) does not duplicate notifications.
2. `patch_ticket` assignment + status transitions + deduplication:
   - Changing `assignee_id` from `None -> Some(bob)` notifies `bob`; changing `Some(bob) -> None` (unassign) notifies nobody.
   - Changing `assignee_id = bob`, `assignee_group_id = g` (`bob`, `charlie`), and `status` in one `PATCH` while `dave` watches gives `bob` 1 `ticket_assigned`, `charlie` 1 `ticket_group_assigned`, `dave` 1 `ticket_status_changed`, and `actor` 0 notifications.
   - Changing `status` on an `inquiry`/`request` notifies active `requester_id` and active `requester` accounts whose email matches a `participant` row, with `ticket_status_changed` (no group info in title/body/payload).
   - **Review Focus #2 (internal ticket boundary & inactive exclusion):** Changing `status` on an `incident` whose `requester_id` is a `requester` user emits 0 notifications to that requester; inactive operators/watchers/requesters receive 0 notifications.
3. `reopen`, `portal/add_comment` auto-resume, and `portal/cancel_ticket`:
   - `POST /api/v1/tickets/{id}/reopen` emits `ticket_status_changed` to assignee, group members, watchers, and (for `inquiry`/`request`) requester + participants (excluding actor).
   - `POST /api/v1/portal/tickets/{id}/comments` emits `ticket_status_changed` to assignee/group/watchers and other participants when auto-resuming `waiting_on_requester -> in_progress` (excluding commenting requester), and emits 0 notifications on a regular comment when status does not change.
   - `POST /api/v1/portal/tickets/{id}/cancel` emits `ticket_status_changed` to assignee/group/watchers and participants (excluding cancelling requester).
4. Role demotion cleanup in `PATCH /api/v1/users/{id}`:
   - Demoting an `operator` to `requester` deletes all their `ticket_assigned` and `ticket_group_assigned` notifications, deletes `ticket_status_changed` notifications for non-portal tickets (`incident`) and for `request` tickets they do not own/participate in, and **keeps** `ticket_status_changed` notifications for `inquiry`/`request` tickets where they are `requester_id` or `participant`.

- [ ] **Step 2: Run integration test to verify it fails**

Run: `cd crates/kinet-api && cargo test --test notifications_emit_test`
Expected: FAIL (notifications not emitted yet).

- [ ] **Step 3: Implement `crates/kinet-api/src/notifications/emit.rs`**

Implement `emit_ticket_notifications`:
- Early return if `newly_assigned_user_id`, `newly_assigned_group_id`, and `status_changed` are all `None`.
- Resolve eligible active recipients in deterministic precedence order (`BTreeMap<Uuid, NotificationType>` or `HashMap<Uuid, NotificationType>` with `entry(...).or_insert(...)`):
  1. `ticket_assigned`: check `users` for `id = $1 AND is_active = TRUE AND role IN ('operator', 'admin')`.
  2. `ticket_group_assigned`: fetch group name from `user_groups WHERE id = $1` and member IDs from `user_group_members JOIN users` where `is_active = TRUE AND role IN ('operator', 'admin')`.
  3. `ticket_status_changed`:
     - Workbench recipients: union of `current_assignee_id`, active workbench members of `current_assignee_group_id`, and active workbench `ticket_watchers` (`role = 'watcher'`).
     - Portal recipients (only when `ctx.ticket_type.is_portal()`): union of `current_requester_id` (`is_active = TRUE AND role = 'requester'`) and active `role = 'requester'` users matching `ticket_watchers` (`role = 'participant'`, `lower(trim(u.email)) = w.email`).
- Remove `ctx.actor_id` from the recipient map.
- Batch-insert one `notifications` row per `(recipient_id, kind)` with `Uuid::now_v7()` inside `tx`.

Implement `purge_workbench_notifications_for_demoted_user(tx, user_id)`:
- Delete from `notifications n` where `n.user_id = $1` and (`n.notification_type IN ('ticket_assigned', 'ticket_group_assigned')` OR `NOT EXISTS (SELECT 1 FROM tickets t WHERE t.id = n.ticket_id AND <portal_access_predicate("t", 1)>)`).

- [ ] **Step 4: Wire hooks into all 5 ticket write paths and `users/routes.rs`**

- `crates/kinet-api/src/sync/upload.rs`:
  - In `put_ticket` (inside `Some(committed_key)` branch only): call `emit_ticket_notifications` with `newly_assigned_user_id: assignee_id`, `newly_assigned_group_id: assignee_group_id`, `status_changed: None`.
  - In `patch_ticket`: add `ticket_key` to `TicketLockRow` and its `SELECT`, compute `newly_assigned_user_id = (merged.assignee_id != row.assignee_id).then_some(merged.assignee_id).flatten()`, `newly_assigned_group_id = (merged.assignee_group_id != row.assignee_group_id).then_some(merged.assignee_group_id).flatten()`, `status_changed = status_changed.then_some((row.status.as_str(), merged.status.as_str()))`, and call `emit_ticket_notifications` after `UPDATE tickets`.
- `crates/kinet-api/src/tickets/reopen.rs`:
  - Call `emit_ticket_notifications` after `UPDATE tickets` using `updated_ticket` fields (`ticket_key`, `title`, `assignee_id`, `assignee_group_id`, `requester_id`) and `status_changed: Some((&row.status, target_status))`.
- `crates/kinet-api/src/portal/routes.rs`:
  - Extend `PortalTicketLockRow` (and `lock_portal_ticket` / `lock_own_portal_ticket`) with `ticket_key`, `title`, `assignee_id`, `assignee_group_id`.
  - In `add_comment` (inside the `waiting_on_requester -> in_progress` branch): call `emit_ticket_notifications` with `actor_id: requester.user_id` and `status_changed: Some((&row.status, next_status))`.
  - In `cancel_ticket`: call `emit_ticket_notifications` using `updated_ticket` and `status_changed: Some((&row.status, &cancel_status))`.
- `crates/kinet-api/src/users/routes.rs`:
  - Inside `if !final_role.is_workbench_role()` in `update_user`, call `crate::notifications::emit::purge_workbench_notifications_for_demoted_user(&mut tx, user_id).await?`.

- [ ] **Step 5: Run integration tests to verify they pass**

Run: `cd crates/kinet-api && cargo test --test notifications_emit_test && cargo test --test sync_upload_test && cargo test --test portal_test && cargo test --test users_test`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add crates/kinet-api/src/notifications/ crates/kinet-api/src/sync/upload.rs crates/kinet-api/src/tickets/reopen.rs crates/kinet-api/src/portal/routes.rs crates/kinet-api/src/users/routes.rs crates/kinet-api/tests/notifications_emit_test.rs
git commit -m "feat(api): emit ticket notifications transactionally and clean up on demotion"
```

---

### Task 3: Notifications REST API Routes, OpenAPI Export, and TypeScript API Codegen

**Files:**
- Create: `crates/kinet-api/src/notifications/routes.rs`
- Modify: `crates/kinet-api/src/notifications/mod.rs`
- Modify: `crates/kinet-api/src/lib.rs`
- Modify: `crates/kinet-api/src/openapi.rs`
- Regenerate: `crates/kinet-api/openapi.json`
- Regenerate: `web/src/generated/api/*`
- Test: Create `crates/kinet-api/tests/notifications_api_test.rs`

**Interfaces:**
- Consumes: `AuthUser`, `crate::query::parse_list_query`, `crate::tickets::search::escape_ilike_pattern`, DTOs from Task 1.
- Produces:
  - `pub fn router() -> Router<AppState>` registering:
    - `GET /api/v1/notifications` (`list_notifications`, `operation_id = "notifications_list"`)
    - `POST /api/v1/notifications/read-all` (`mark_all_read`, `operation_id = "notifications_mark_all_read"`)
    - `PATCH /api/v1/notifications/{id}` (`update_notification`, `operation_id = "notifications_update"`)
    - `DELETE /api/v1/notifications/{id}` (`delete_notification`, `operation_id = "notifications_delete"`)

- [ ] **Step 1: Write failing SQLx integration tests in `crates/kinet-api/tests/notifications_api_test.rs`**

Add `#[sqlx::test(migrations = "./migrations")]` tests covering:
1. Unauthenticated requests to all 4 endpoints return `401 Unauthorized`.
2. `GET /api/v1/notifications`:
   - Scoped strictly to authenticated user (works for `admin`, `operator`, and `requester`).
   - Default order is `-created_at` (tie-broken by `-id`), default `limit = 20`, `offset = 0`.
   - `unread_count` reflects total unread rows for the user even when `limit` is smaller (e.g. 3 unread rows with `limit=1` returns `items.len() == 1`, `total == 3`, `unread_count == 3`) and even when filtering `q=read:eq:true`.
   - Supports `q=read:eq:false`, `q=read:eq:true`, `q=notification_type:eq:...`, `q=notification_type:in:ticket_assigned,ticket_status_changed`, `q=title:like:...` (escaped `%`/`_`), `q=ticket_id:eq:...`, `q=created_at:gte:...`, and `s=title,-created_at` (including camelCase aliases `notificationType`, `createdAt`, `ticketId`).
   - Rejects unknown query parameters, `field=...`, unknown filter/sort columns, or invalid boolean/UUID/timestamp values with `400 Bad Request`.
3. `PATCH /api/v1/notifications/{id}`:
   - Marks unread → read (`{"read": true}`) and read → unread (`{"read": false}`), returning updated `NotificationRecord`.
   - Attempting to patch another user's notification or a non-existent UUID returns `404 Not Found`.
4. `POST /api/v1/notifications/read-all`:
   - Marks all unread notifications of the caller read, returns `updated_count`, leaves other users' unread notifications untouched.
5. `DELETE /api/v1/notifications/{id}`:
   - Deletes caller's notification (`204 No Content`); subsequent `GET` omits it.
   - Attempting to delete another user's notification or a non-existent UUID returns `404 Not Found`.

- [ ] **Step 2: Run API test to verify it fails**

Run: `cd crates/kinet-api && cargo test --test notifications_api_test`
Expected: FAIL (404 / routes not registered yet).

- [ ] **Step 3: Implement `crates/kinet-api/src/notifications/routes.rs` and wire into `lib.rs` and `openapi.rs`**

- Implement the 4 `#[utoipa::path(...)]` handlers in `crates/kinet-api/src/notifications/routes.rs` with `NotificationListQuery` (`IntoParams`) documenting `limit`, `offset`, `s`, `q`.
  - Reject non-empty `list_query.fields` (`field=` param) with `400 Validation("unsupported query parameter 'field'")`.
  - Run `total` (filtered count), `unread_count` (`WHERE user_id = $1 AND read = FALSE`), and paginated `items` queries cleanly against `&state.pool`.
- Re-export `pub mod routes; pub use routes::router;` from `crates/kinet-api/src/notifications/mod.rs`.
- Merge `.merge(notifications::router())` in `crates/kinet-api/src/lib.rs::build_router`.
- Register tag `"notifications"`, all 4 paths, and all 5 schemas in `crates/kinet-api/src/openapi.rs` and add `/api/v1/notifications`, `/api/v1/notifications/read-all`, `/api/v1/notifications/{id}` to `expected_paths` in its unit test.

- [ ] **Step 4: Regenerate OpenAPI JSON and TypeScript bindings**

Run:
```bash
cd crates/kinet-api && cargo run --bin export_openapi -- --output openapi.json
cd ../../web && npm run generate:api
```
Expected: `crates/kinet-api/openapi.json` and `web/src/generated/api/*` updated cleanly with `notifications_*` operations and types.

- [ ] **Step 5: Run backend tests, fmt, clippy, and OpenAPI scalar test**

Run: `cd crates/kinet-api && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --test notifications_api_test --test openapi_scalar_test && cargo test --lib openapi`
Expected: PASS with zero warnings.

- [ ] **Step 6: Commit**

```bash
git add crates/kinet-api/src/notifications/ crates/kinet-api/src/lib.rs crates/kinet-api/src/openapi.rs crates/kinet-api/openapi.json crates/kinet-api/tests/notifications_api_test.rs web/src/generated/api/
git commit -m "feat(api): add notifications REST endpoints and regenerate OpenAPI client"
```

---

### Task 4: Shared Notification Types, API Wrappers, Formatting, and `NotificationsProvider` (10s+Jitter Polling)

**Files:**
- Modify: `web/src/shared/types.ts`
- Create: `web/src/shared/notifications/format.ts`
- Create: `web/src/shared/notifications/api.ts`
- Create: `web/src/shared/notifications/NotificationsContext.tsx`
- Test: Create `web/src/shared/notifications/__tests__/notifications-context.test.tsx`

**Interfaces:**
- Consumes: `apiFetch` from `web/src/shared/api.ts`; REST endpoints from Task 3.
- Produces:
  - In `web/src/shared/types.ts`: `NotificationType`, `NOTIFICATION_TYPES`, `NotificationPayload`, `NotificationRecord`, `NotificationListResponse`, `MarkAllReadResponse`.
  - In `web/src/shared/notifications/format.ts`: `NOTIFICATION_POLL_BASE_MS = 10_000`, `NOTIFICATION_POLL_JITTER_MS = 2_000`, `computeNextPollDelayMs(randomFn?: () => number): number`, `NOTIFICATION_TYPE_LABELS: Record<NotificationType, string>`, `formatNotificationRelativeTime(iso: string): string`, `formatNotificationFullTimestamp(iso: string): string`.
  - In `web/src/shared/notifications/api.ts`: `listNotifications(params?: ListNotificationsParams, signal?: AbortSignal): Promise<NotificationListResponse>`, `updateNotificationRead(id: string, read: boolean): Promise<NotificationRecord>`, `markAllNotificationsRead(): Promise<MarkAllReadResponse>`, `deleteNotification(id: string): Promise<void>`.
  - In `web/src/shared/notifications/NotificationsContext.tsx`: `NotificationsProvider({ userId, pollRandom?, children })` and `useNotifications()` returning `{ unreadItems, unreadCount, isLoading, error, mutationVersion, refresh, markRead, markAllRead, removeNotification }`.

- [ ] **Step 1: Write failing tests in `web/src/shared/notifications/__tests__/notifications-context.test.tsx`**

Using Vitest fake timers (`vi.useFakeTimers()`) and mocked `globalThis.fetch`, write tests asserting:
1. Fetches `GET /api/v1/notifications?q=read:eq:false&limit=50&s=-created_at` immediately on mount when `userId` is set, and schedules the next poll using `10_000 + Math.floor(pollRandom() * 2_000)` (e.g. with `pollRandom = () => 0.5`, next poll fires at `11_000` ms, not at `10_000` ms).
2. Does not schedule overlapping polls while a fetch is still pending (chained `setTimeout` starts only after settlement).
3. Pauses polling when `document.visibilityState` transitions to `'hidden'` and immediately fetches when it returns to `'visible'`.
4. **Review Focus #3 (user switch / sign-out race):** A slow in-flight poll started for `user-a` that resolves after `userId` changes to `user-b` (or `null`) is ignored and does not pollute `user-b`'s `unreadItems` or `unreadCount`.
5. **Review Focus #4 (optimistic mutation racing an in-flight poll):** Calling `markRead(id)` optimistically removes `id` and decrements `unreadCount`, and a poll that began *before* `markRead(id)` resolving afterward does **not** resurrect `id`; `markAllRead()` clears all unread items and sets `unreadCount = 0` with the same guard; `removeNotification(id, true)` removes `id` and decrements `unreadCount`; failed mutation triggers a refresh to reconcile server truth.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd web && npm test -- --run src/shared/notifications/__tests__/notifications-context.test.tsx`
Expected: FAIL (modules do not exist yet).

- [ ] **Step 3: Implement shared notification types, `format.ts`, `api.ts`, and `NotificationsContext.tsx`**

- Add exported notification types with JSDoc to `web/src/shared/types.ts`.
- Create `web/src/shared/notifications/format.ts` (zero imports from `web/src/ops/`).
- Create `web/src/shared/notifications/api.ts` building query strings (`limit`, `offset`, `s`, repeatable `q`) and delegating to `apiFetch`.
- Create `web/src/shared/notifications/NotificationsContext.tsx` using a monotonic `mutationEpochRef` (incremented on every user switch and every optimistic mutation; any poll whose captured epoch differs from `mutationEpochRef.current` on resolve discards its stale result and lets the scheduled/triggered refresh win).

- [ ] **Step 4: Run tests and typecheck**

Run: `cd web && npx tsc --noEmit && npm test -- --run src/shared/notifications/__tests__/notifications-context.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/shared/types.ts web/src/shared/notifications/
git commit -m "feat(web): add shared notifications API client and 10s+jitter polling context"
```

---

### Task 5: Shared `NotificationBell`, `NotificationPanel`, and `NotificationHistoryView` Components

**Files:**
- Create: `web/src/shared/notifications/NotificationPanel.tsx`
- Create: `web/src/shared/notifications/NotificationBell.tsx`
- Create: `web/src/shared/notifications/NotificationHistoryView.tsx`
- Test: Create `web/src/shared/notifications/__tests__/notification-ui.test.tsx`

**Interfaces:**
- Consumes: `useNotifications`, `listNotifications`, `formatNotification*`, `NOTIFICATION_TYPE_LABELS` from Task 4; shared UI primitives from `web/src/components/ui/` (`alert`, `alert-dialog`, `badge`, `button`, `card`, `column-picker`, `data-table`, `tooltip`) and `web/src/lib/useColumnVisibility.ts`.
- Produces:
  - `NotificationBellProps { onOpenTicket: (notification: NotificationRecord) => void; onOpenHistory: () => void; buttonSize?: 'sm' | 'default'; }`
  - `NotificationHistoryViewProps { workspaceKey: 'ops' | 'portal'; allowedTypes: readonly NotificationType[]; backLabel: string; onBack: () => void; onOpenTicket: (notification: NotificationRecord) => void; }`

- [ ] **Step 1: Write failing component tests in `web/src/shared/notifications/__tests__/notification-ui.test.tsx`**

Write Testing Library tests asserting:
1. `NotificationBell` renders badge hidden when `unreadCount === 0`, numeric count when `1..99`, and `99+` when `unreadCount === 120`; accessible label updates accordingly (`"Notifications"` vs `"Notifications (120 unread)"`).
2. Clicking the bell opens portaled `NotificationPanel` (`role="dialog"`, `z-50`) showing unread rows only, **Mark all read**, and **View all notifications**, with **no** delete buttons inside the panel.
3. Clicking a notification row marks it read (`PATCH /api/v1/notifications/{id}`), closes the panel, and invokes `onOpenTicket(notification)`.
4. Clicking the per-row checkmark (`Mark as read`) marks it read without invoking `onOpenTicket` and removes it from the dropdown immediately.
5. Pressing `Escape` closes the panel and returns focus to the bell button; clicking outside closes the panel; clicking **View all notifications** closes the panel and calls `onOpenHistory`.
6. `NotificationHistoryView`:
   - Loads `GET /api/v1/notifications?limit=20&offset=0&s=-created_at`, displays Title, Type, Read (`✓`/`—`), Created, and Actions columns.
   - Changing sort or column filters (`title`, `notification_type`, `read`) re-queries with `s=` / `q=` and resets `offset` to `0`.
   - Clicking a row's Title marks it read (if unread) and calls `onOpenTicket`; clicking per-row Mark as read updates both the table and the bell's `unreadCount`.
   - Clicking Delete opens `AlertDialog` confirmation; confirming calls `DELETE /api/v1/notifications/{id}` and updates the bell badge.
   - **Review Focus #5 (last row on page 2+):** When `offset = 20` and deleting the sole remaining row on that page (`rows.length === 1`), reloads with `offset = 0` rather than staying on an empty page at `offset = 20`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd web && npm test -- --run src/shared/notifications/__tests__/notification-ui.test.tsx`
Expected: FAIL (components not created yet).

- [ ] **Step 3: Implement `NotificationPanel.tsx`, `NotificationBell.tsx`, and `NotificationHistoryView.tsx`**

- `NotificationPanel.tsx`:
  - Portaled to `document.body` at `z-50`, `role="dialog"`, `aria-label="Notifications"`, anchored under `anchorRef` with viewport clamping (`width: min(360px, window.innerWidth - 16)`), repositioned on scroll/resize, Escape + outside-click handlers with focus restoration to `anchorRef.current`.
  - Uses `DESIGN.md` semantic popover/card/primary tokens (`bg-popover`, `text-popover-foreground`, `border-border`, `shadow-[var(--surfaces-shadow-dialog)]`).
  - Header (`Notifications` + `Mark all read` while `unreadCount > 0`), scrollable unread list (`max-h-[60dvh]`), empty state (`"No unread notifications"`), and footer button (`"View all notifications"`).
- `NotificationBell.tsx`:
  - Renders `Tooltip` + `Button` (`variant="outline"`, `Bell` icon, `aria-haspopup="dialog"`, `aria-expanded={open}`) + corner unread badge (`99+` cap) + `NotificationPanel`.
- `NotificationHistoryView.tsx`:
  - Renders header `Card` (title, `"Mark all read"` when `unreadCount > 0`, `"Refresh"`, `ColumnPicker` keyed `${workspaceKey}-notifications`, and workspace `backLabel` button), error `Alert`, paginated `DataTable` (`limit = 20`, `Showing X–Y of Z`, `Previous` / `Next`), and `AlertDialog` delete confirmation.
  - Subscribes to `mutationVersion` from `useNotifications()` so bell actions (e.g., "Mark all read") reload the history table automatically.

- [ ] **Step 4: Run tests and typecheck**

Run: `cd web && npx tsc --noEmit && npm test -- --run src/shared/notifications/__tests__/notification-ui.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/shared/notifications/NotificationPanel.tsx web/src/shared/notifications/NotificationBell.tsx web/src/shared/notifications/NotificationHistoryView.tsx web/src/shared/notifications/__tests__/notification-ui.test.tsx
git commit -m "feat(web): add shared NotificationBell, NotificationPanel, and NotificationHistoryView"
```

---

### Task 6: Integrate Notifications into Operator Workbench (`/ops/*`) and Requester Portal (`/portal/*`)

**Files:**
- Modify: `web/src/ops/components/TicketSidebar.tsx`
- Modify: `web/src/ops/components/ArchiveSearchView.tsx`
- Modify: `web/src/ops/OpsApp.tsx`
- Modify: `web/src/portal/PortalApp.tsx`
- Test: Create `web/src/ops/__tests__/notifications-ops.test.tsx`, `web/src/portal/__tests__/notifications-portal.test.tsx`, and verify existing tests (`operator-ui.test.tsx`, `portal-ui.test.tsx`, `bundle-isolation.test.ts`)

**Interfaces:**
- Consumes: `NotificationsProvider`, `NotificationBell`, `NotificationHistoryView`, `useNotifications` from Tasks 4–5.
- Produces:
  - `TicketSidebarProps` additions: `notificationsOpen?: boolean`, `unreadNotificationCount?: number`, `onOpenNotifications?: () => void`.
  - `ArchiveSearchViewProps` addition: `initialTicketId?: string | null` (auto-loads detail via `GET /api/v1/tickets/{id}` when provided or changed).
  - `/ops`: header `NotificationBell`, sidebar `History -> NTF Notifications`, `'notifications'` `activeView`, `openTicketFromNotification` (active local SQLite → `openTicketTab`, else `'archive'` view with `initialTicketId`).
  - `/portal`: header `NotificationBell`, `/portal/notifications` route rendering `NotificationHistoryView` with `allowedTypes={['ticket_status_changed']}`.

- [ ] **Step 1: Write failing integration tests for `/ops` and `/portal`**

- In `web/src/ops/__tests__/notifications-ops.test.tsx`:
  - Renders `OpsWorkspaceShell` with mocked PowerSync DB + mocked `/api/v1/notifications` fetch:
    - Verifies header bell displays unread badge and sidebar shows `NTF` `Notifications` under `History`.
    - Clicking an active ticket notification opens it in a Ticket Detail tab (`activeTabId === ticketId`).
    - Clicking an archived ticket notification (not present in local SQLite) switches to `Archive Search` and fetches `GET /api/v1/tickets/{ticketId}` to display its detail pane.
    - Clicking `View all notifications` or the sidebar `Notifications` button opens `NotificationHistoryView` with all 3 type filter options.
    - Opening the bell dropdown suppresses single-key workbench shortcuts (`c` does not open `CreateTicketModal`).
- In `web/src/portal/__tests__/notifications-portal.test.tsx`:
  - Renders `PortalApp` inside `MemoryRouter` with mocked `/api/v1/notifications` + `/api/v1/portal/*`:
    - Verifies header bell displays unread badge.
    - Clicking a notification navigates to `/portal/tickets/{ticketId}` and marks it read.
    - Clicking `View all notifications` navigates to `/portal/notifications`, renders `NotificationHistoryView` (Type filter scoped to `Status changed`), and clicking `Back to My Tickets` returns to `/portal`.

- [ ] **Step 2: Run new integration tests to verify they fail**

Run: `cd web && npm test -- --run src/ops/__tests__/notifications-ops.test.tsx src/portal/__tests__/notifications-portal.test.tsx`
Expected: FAIL (not wired into `OpsApp` / `PortalApp` yet).

- [ ] **Step 3: Wire notifications into `TicketSidebar`, `ArchiveSearchView`, `OpsApp`, and `PortalApp`**

- `web/src/ops/components/TicketSidebar.tsx`: add `notificationsOpen`, `unreadNotificationCount`, `onOpenNotifications`; render `NTF` `Notifications` button inside `History` alongside `ARC` `Archive Search` (showing `count={unreadNotificationCount > 0 ? unreadNotificationCount : undefined}` and updating `showQueueSelection`).
- `web/src/ops/components/ArchiveSearchView.tsx`: accept `initialTicketId?: string | null` and trigger `void handleSelectRow(initialTicketId)` when it changes to a non-null ID.
- `web/src/ops/OpsApp.tsx`:
  - Wrap `OpsWorkspaceShell` contents in `<NotificationsProvider userId={user?.id ?? null}>` (using an inner shell component so it can read `useNotifications().unreadCount` for the sidebar badge).
  - Mount `<NotificationBell buttonSize="sm" ... />` in `<nav aria-label="Operator workspace">` right before `<ThemeToggle />`.
  - Add `'notifications'` to `activeView` and `archiveTargetTicketId` state.
  - Implement `handleOpenNotificationTicket(notification)`: check `db.getOptional<{ id: string }>('SELECT id FROM tickets WHERE id = ?', [notification.ticket_id])` (falling back to in-memory `tickets` array when in SSR/test mode if needed); if found call `openTicketTab(notification.ticket_id)`, else set `archiveTargetTicketId(notification.ticket_id)` and `setActiveView('archive')`.
  - Note: verify existing `OpsApp` tests mock `/api/v1/notifications` gracefully (or ignore/return empty list if fetch mock doesn't match; update any strict fetch mocks in existing tests if needed!).
- `web/src/portal/PortalApp.tsx`:
  - Wrap `PortalApp` in `<NotificationsProvider userId={user?.id ?? null}>`.
  - Mount `<NotificationBell ... />` in `<nav aria-label="Requester portal">` right before `<ThemeToggle />`.
  - Add `<Route path="notifications" element={<NotificationHistoryView workspaceKey="portal" allowedTypes={['ticket_status_changed']} backLabel="Back to My Tickets" onBack={() => navigate('/portal')} onOpenTicket={(n) => navigate(\`/portal/tickets/\${encodeURIComponent(n.ticket_id)}\`)} />} />`.
  - Update any strict `fetch` mocks in existing `web/src/portal/__tests__/portal-ui.test.tsx` if they throw on `/api/v1/notifications`.

- [ ] **Step 4: Build production bundle and run full frontend test suite (including `bundle-isolation.test.ts`)**

Run: `cd web && npm run build && npm test -- --run`
Expected: `tsc --noEmit` succeeds, Vite build succeeds, and **all** Vitest suites pass including `bundle-isolation.test.ts`.

- [ ] **Step 5: Commit**

```bash
git add web/src/ops/ web/src/portal/
git commit -m "feat(web): integrate system notifications into Operator Workbench and Requester Portal"
```

---

### Task 7: Bilingual User Manual (`en` & `ja`) and Final Verification

**Files:**
- Create: `website/docs/guides/notifications.md`
- Create: `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/notifications.md`
- Modify: `website/sidebars.ts`
- Modify: `website/docs/guides/operator-workbench.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/operator-workbench.md`
- Modify: `website/docs/guides/requester-portal.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/requester-portal.md`

**Interfaces:**
- Consumes: Observable UI labels, workflows, and behavior from Tasks 1–6 (user/operator audience only — no internal Rust module names or DB columns).
- Produces: Synchronized `en` and `ja` manual pages with matching `{#anchor}` heading IDs and relative `.md` cross-links.

- [ ] **Step 1: Write English and Japanese notification guides and update sidebar & cross-links**

- Create `website/docs/guides/notifications.md` covering:
  - What triggers notifications (personal assignment, group assignment, status changes for operators/watchers and portal requesters/participants; deduplication & no self-notifications).
  - The app-bar bell icon, unread badge (`99+`), and unread dropdown (click to open & mark read, per-row checkmark, **Mark all read**, **View all notifications**, background refresh ~every 10 seconds).
  - The **Notifications** history page (`{#notification-history}`): full read/unread history, sorting, filtering (**Title**, **Type**, **Read**), column picker, mark as read, and permanent deletion with confirmation.
  - Per-user privacy & behavior on archived tickets (opens in Archive Search for operators) and role demotion.
- Create matching Japanese translation `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/notifications.md` with matching `{#anchor}` IDs on every heading.
- Add `'guides/notifications'` to `Guides` in `website/sidebars.ts`.
- Update `operator-workbench.md` and `requester-portal.md` (both `en` and `ja`) to mention the bell icon in the header and `NTF` **Notifications** under **History** (with relative `./notifications.md` links).

- [ ] **Step 2: Build the manual site across all locales and run translation check**

Run:
```bash
cd website && npm run build
python scripts/check-translations.py
```
Expected: Both `en` and `ja` builds succeed with zero broken links and `check-translations.py` passes.

- [ ] **Step 3: Run full repository verification (backend + frontend + docs)**

Run:
```bash
cd crates/kinet-api && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cd ../../web && npm run build && npm test -- --run
cd ../website && npm run build
```
Expected: Every static check, unit test, SQLx integration test, bundle-isolation check, and Docusaurus build passes with zero warnings or errors.

- [ ] **Step 4: Commit**

```bash
git add website/
git commit -m "docs(website): add bilingual Notifications guide and update workbench/portal docs"
```
