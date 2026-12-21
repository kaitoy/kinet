# System Notifications Design

**Date:** 2026-12-21
**Status:** Approved

## 1. Intent & Why

Operators, administrators, and portal requesters currently have to watch queues or refresh ticket lists to discover when a ticket is assigned to them or when a ticket they care about changes status. `kinet` needs an in-app notification system modeled after `a2flow` so every signed-in user receives timely, per-user notifications in the top app bar and can jump straight to the affected ticket or review past notifications in a dedicated history view.

## 2. Goals, Non-Goals, and Anti-Goals

### Goals

- Generate per-user notifications transactionally on:
  - Ticket assignment to an individual operator (`assignee_id`) or operator group (`assignee_group_id`) on create or update.
  - Ticket status changes across all mutation paths: operator patch (`POST /api/v1/sync/upload`), operator reopen (`POST /api/v1/tickets/{id}/reopen`), portal comment auto-resume (`waiting_on_requester` → `in_progress`), and portal cancel (`POST /api/v1/portal/tickets/{id}/cancel`).
- Serve notifications in both **Operator Workbench (`/ops/*`)** and **Requester Portal (`/portal/*`)** through a single authenticated REST API (`/api/v1/notifications*`) reusing `kinet`'s `a2flow`-style query parser (`limit`, `offset`, `s`, `q`).
- Display a bell icon with unread-count badge (`99+` cap) in both app bars, opening an unread-only dropdown with click-to-open + mark-read, per-row mark-read without navigating, **Mark all read**, and a link to the full notification history view.
- Provide a sortable, filterable **Notification History** view in both workspaces (using the shared `DataTable`, `ColumnPicker`, and `AlertDialog`) where users can inspect read and unread notifications, mark unread items read, open the referenced ticket, and permanently delete individual notifications with confirmation.
- Poll unread notifications every **10 seconds plus jitter** (10–12 seconds) with polite background-tab pausing and immediate refresh on tab focus or user switch.
- Preserve `kinet`'s strict zero-WASM / zero-PowerSync bundle isolation for `/portal/*`, regenerate OpenAPI + TypeScript API bindings, and update the bilingual user manual (`en` and `ja`).

### Non-Goals

- Email (SMTP) delivery, outgoing mail queues, webhooks, or browser Web Push notifications.
- Per-user notification preferences, muting, or digest scheduling.
- Notifications for comments (unless a portal comment triggers a status transition), watcher additions/removals, link changes, or non-status field edits.
- Real-time PowerSync replication or Server-Sent Events (SSE) for notifications.

### Anti-Goals

- **No self-notifications:** Never notify a user for an action they performed themselves (`recipient_id == actor_id`).
- **No cross-user leakage:** Accessing, updating, or deleting another user's notification must return `404 Not Found`, indistinguishable from a missing ID.
- **No internal data leakage to requesters:** Requesters only receive status-change notifications for `inquiry` and `request` tickets they own (`requester_id`) or participate in (`participant`), and notification text/payloads must never include internal-only metadata (such as internal comments, operator group names, or internal ticket types).
- **No account-existence probing via participants:** Notifications are strictly private per `user_id`; notifying a matching requester account on a shared ticket must never expose account status to the ticket owner or other users.
- **No permanent deletion in the bell dropdown:** Marking read clears items from the dropdown; permanent deletion happens only from the Notification History view after confirmation.
- **No PowerSync/WASM in shared or portal bundles:** `web/src/shared/` and `web/src/portal/` must never import `@powersync/*`, `@journeyapps/wa-sqlite`, or `web/src/ops/*`.

## 3. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
|---|---|---|---|
| **A. Shared REST API + 10s+jitter polling** | Persist notifications in Postgres; expose a single REST API for all roles; share polling hook, bell dropdown, and history view in `web/src/shared/` across `/ops` and `/portal`. | Single code path across both workspaces; zero PowerSync sync-rule/schema churn or sync-echo races; archived tickets work identically; mirrors `a2flow`. Up to ~10–12s polling lag. | **Selected** |
| **B. Hybrid (PowerSync for `/ops` bell + REST for `/portal` & history)** | Same Postgres table & REST API, plus a per-user PowerSync bucket (`user_id = request.user_id()`) syncing unread rows to `/ops` WA-SQLite. | Near-instant push in `/ops`, but adds a second unread data path, PowerSync sync-rule/publication changes, client SQLite schema changes, and optimistic read-state reconciliation against async sync echo. | Rejected |
| **C. REST API + Server-Sent Events (SSE)** | Add an SSE push stream backed by Postgres `LISTEN/NOTIFY` for both `/ops` and `/portal`. | Instant delivery in both workspaces, but introduces Bearer-auth-over-SSE complexity, Nginx long-lived connection tuning, and PG listener reconnection infrastructure disproportionate to scope. | Rejected |

User selected **Approach A** with a **10 seconds + jitter** polling interval.

## 4. Database Schema

Add migration `crates/kinet-api/migrations/0012_notifications.sql`:

```sql
CREATE TABLE notifications (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    ticket_id UUID NOT NULL REFERENCES tickets(id) ON DELETE CASCADE,
    actor_id UUID REFERENCES users(id) ON DELETE SET NULL,
    notification_type TEXT NOT NULL CHECK (
        notification_type IN (
            'ticket_assigned',
            'ticket_group_assigned',
            'ticket_status_changed'
        )
    ),
    title TEXT NOT NULL,
    body TEXT,
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    read BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_notifications_user_created
    ON notifications (user_id, created_at DESC, id DESC);

CREATE INDEX idx_notifications_user_unread
    ON notifications (user_id, created_at DESC, id DESC)
    WHERE read = FALSE;

CREATE INDEX idx_notifications_ticket_id
    ON notifications (ticket_id);
```

Design notes:

- `notifications` is **not** added to the `powersync` publication (REST-only per Approach A).
- `id` uses `Uuid::now_v7()`.
- Notifications are **not** archived when `tickets.is_archived` flips to `TRUE`; users can still view and open notifications for archived tickets.
- `ON DELETE CASCADE` on `user_id` and `ticket_id` ensures notifications disappear automatically if a user or ticket is deleted.

## 5. Notification Generation Rules

All notifications are written inside the **same PostgreSQL transaction** as the triggering ticket mutation via a shared helper module `crates/kinet-api/src/notifications/emit.rs`. If the ticket mutation fails or rolls back, no notification is persisted.

### 5.1 Trigger Points

| Mutation path | Handler | Events emitted |
|---|---|---|
| Operator creates ticket | `sync/upload.rs::put_ticket` (only when row is newly inserted, not idempotent `ON CONFLICT DO NOTHING` retry) | `ticket_assigned` if `assignee_id` is `Some`; `ticket_group_assigned` if `assignee_group_id` is `Some`. Does **not** emit `ticket_status_changed`. |
| Operator updates ticket | `sync/upload.rs::patch_ticket` (after `UPDATE tickets`) | `ticket_assigned` if `assignee_id` changed to `Some(u)`; `ticket_group_assigned` if `assignee_group_id` changed to `Some(g)`; `ticket_status_changed` if `status` changed. Unassigning (`Some -> None`) does not notify. |
| Operator reopens ticket | `tickets/reopen.rs::handle_reopen` (after `UPDATE tickets`) | `ticket_status_changed` (from closed status to reopen target status). |
| Requester comments (auto-resume) | `portal/routes.rs::add_comment` (only when `waiting_on_requester` → `in_progress` occurs) | `ticket_status_changed`. Regular comments that do not change status emit nothing. |
| Requester cancels ticket | `portal/routes.rs::cancel_ticket` (after `UPDATE tickets`) | `ticket_status_changed` (from initial status to cancel target status). |

### 5.2 Recipient Resolution

All recipients must be **active** users (`users.is_active = TRUE`) and must not be the actor (`recipient_id != actor_id`).

1. **`ticket_assigned`** (new `assignee_id = Some(u)`):
   - Recipient: `u`, if `u` is active and has a workbench role (`operator` or `admin`).
2. **`ticket_group_assigned`** (new `assignee_group_id = Some(g)`):
   - Recipients: every active workbench user (`operator` or `admin`) in `user_group_members` for group `g` (only when group `g` exists).
3. **`ticket_status_changed`** (`from_status != to_status`):
   - **Workbench recipients** (all ticket types, active `operator` or `admin` users):
     - Current `assignee_id` (post-update)
     - Active workbench members of current `assignee_group_id` (post-update)
     - Active workbench watchers (`ticket_watchers` where `ticket_id = $1 AND role = 'watcher'`)
   - **Portal recipients** (`ticket_type IN ('inquiry', 'request')` only, active `requester` users):
     - Ticket `requester_id` (post-update)
     - Any active `requester` user whose `lower(trim(users.email))` matches a `ticket_watchers` row with `ticket_id = $1 AND role = 'participant'`

### 5.3 Per-Operation Deduplication & Priority

Within a single ticket operation (for example, a `patch_ticket` that sets `assignee_id`, `assignee_group_id`, and `status` together), each `recipient_id` receives **at most one** notification. When a user qualifies for more than one event in the same operation, precedence is:

1. `ticket_assigned` (highest — direct individual assignment)
2. `ticket_group_assigned` (group assignment)
3. `ticket_status_changed` (status transition)

Example: If Alice updates `INC-42` to assign Bob, assign group `Platform Ops` (containing Bob and Charlie), and move status to `in_progress`, while Dave is watching:
- Bob gets 1 `ticket_assigned` notification.
- Charlie gets 1 `ticket_group_assigned` notification.
- Dave gets 1 `ticket_status_changed` notification.
- Alice gets 0 notifications (actor excluded).

### 5.4 Title, Body, and Payload Format

Status labels are resolved from `TicketSchemaSnapshot` (falling back to title-cased snake case if an inactive/unknown key is encountered). Long ticket titles in `body` are truncated at 200 Unicode scalar values with `…` if needed.

| `notification_type` | `title` | `body` | `payload` keys |
|---|---|---|---|
| `ticket_assigned` | `{ticket_key} assigned to you` | `{ticket_title}` | `ticket_key`, `ticket_type`, `ticket_title` |
| `ticket_group_assigned` | `{ticket_key} assigned to {group_name}` | `{ticket_title}` | `ticket_key`, `ticket_type`, `ticket_title`, `group_id`, `group_name` |
| `ticket_status_changed` | `{ticket_key} status changed to {to_status_label}` | `{ticket_title} ({from_status_label} → {to_status_label})` | `ticket_key`, `ticket_type`, `ticket_title`, `from_status`, `to_status`, `from_status_label`, `to_status_label` |

Note that `ticket_status_changed` carries only ticket key, title, and status labels—no internal group names, assignee info, or internal notes—so the exact same row format is safe for both operators and requesters.

### 5.5 Role Demotion Cleanup (Design Call)

Consistent with the existing demotion cleanup in `crates/kinet-api/src/users/routes.rs::update_user` (which purges `user_group_members` and `watcher` rows when `!final_role.is_workbench_role()`), demoting an `operator` or `admin` to `requester` also deletes workbench-only and non-portal notifications inside the same transaction:

- All `ticket_assigned` and `ticket_group_assigned` notifications for `user_id`.
- Any `ticket_status_changed` notification for `user_id` whose `ticket_id` is not accessible to the user in the portal (i.e., non-portal ticket types or `inquiry`/`request` tickets the user neither owns as `requester_id` nor participates in via `participant` email).

This upholds the requester isolation anti-goal without adding `tickets` joins to hot `/api/v1/notifications` polling queries.

## 6. REST API Contract

Module: `crates/kinet-api/src/notifications/`. Registered in `build_router()` and `ApiDoc` (tag: `"notifications"`).

All endpoints use the `AuthUser` extractor (accepting `admin`, `operator`, and `requester` roles) and filter strictly by `user_id = auth_user.user_id`. All responses use `kinet`'s standard `{ meta, data, error }` envelope via `ApiOk` / `ApiError`.

### 6.1 Data Transfer Objects

- **`NotificationType`** enum (`snake_case`): `ticket_assigned`, `ticket_group_assigned`, `ticket_status_changed`.
- **`NotificationRecord`**:
  - `id: Uuid`
  - `ticket_id: Uuid`
  - `actor_id: Option<Uuid>`
  - `notification_type: NotificationType`
  - `title: String`
  - `body: Option<String>`
  - `payload: serde_json::Value` (JSON object)
  - `read: bool`
  - `created_at: DateTime<Utc>`
- **`NotificationListResponse`**:
  - `items: Vec<NotificationRecord>`
  - `total: i64` (total rows matching the active filters for this user)
  - `unread_count: i64` (total unread rows for this user, independent of filters/pagination, so the bell badge stays exact even when `limit < unread_count`)
  - `limit: i64`
  - `offset: i64`
- **`UpdateNotificationRequest`**:
  - `read: bool`
- **`MarkAllReadResponse`**:
  - `updated_count: i64`

### 6.2 Endpoints

1. **`GET /api/v1/notifications`** (`operation_id = "notifications_list"`)
   - Parses raw query string with `crate::query::parse_list_query`:
     - `limit`: `1..=1000` (default `20`)
     - `offset`: `>= 0` (default `0`)
     - `s`: comma-separated sort fields, `-` prefix for descending (default `-created_at`, tie-broken by `id` in matching direction). Allowed fields (accepting `snake_case` and `camelCase` aliases): `id`, `ticket_id`/`ticketId`, `notification_type`/`notificationType`, `title`, `read`, `created_at`/`createdAt`.
     - `q`: repeatable `field:op:value` filters (`eq`, `ne`, `lt`, `lte`, `gt`, `gte`, `like`, `in`). Allowed fields match the sortable fields above:
       - `read` supports `eq` / `ne` (`true` / `false`)
       - `notification_type` supports `eq` / `ne` / `in`
       - `title` supports `eq` / `ne` / `like` (escaped `ILIKE`)
       - `id` / `ticket_id` support `eq` / `ne` / `in`
       - `created_at` supports `eq` / `ne` / `lt` / `lte` / `gt` / `gte` (RFC 3339)
     - Unknown query params, unknown fields, unsupported `field` param, or invalid values return `400 Validation`.
   - Returns `200 OK` with `ApiResponse<NotificationListResponse>`.

2. **`PATCH /api/v1/notifications/{id}`** (`operation_id = "notifications_update"`)
   - Body: `UpdateNotificationRequest { read: bool }`.
   - Updates `read` where `id = $1 AND user_id = $2`.
   - Returns `200 OK` with `ApiResponse<NotificationRecord>`, or `404 Not Found` if missing or owned by another user.

3. **`POST /api/v1/notifications/read-all`** (`operation_id = "notifications_mark_all_read"`)
   - Sets `read = TRUE` for all rows where `user_id = $1 AND read = FALSE`.
   - Returns `200 OK` with `ApiResponse<MarkAllReadResponse>`.

4. **`DELETE /api/v1/notifications/{id}`** (`operation_id = "notifications_delete"`)
   - Deletes where `id = $1 AND user_id = $2`.
   - Returns `204 No Content`, or `404 Not Found` if missing or owned by another user.

### 6.3 OpenAPI & TypeScript Codegen

After adding the endpoints to `crates/kinet-api/src/openapi.rs` (including updating its `expected_paths` test):
1. Export `crates/kinet-api/openapi.json` via `cargo run --bin export_openapi -- --output openapi.json`.
2. Regenerate `web/src/generated/api/` via `npm run generate:api` in `web/`.

## 7. Frontend Design

### 7.1 Architectural Placement & Bundle Isolation

All notification logic and UI components live under `web/src/shared/notifications/` (plus exported types in `web/src/shared/types.ts`):

- `api.ts` — typed wrappers around `apiFetch` for listing, marking read, marking all read, and deleting notifications.
- `NotificationsContext.tsx` — React provider + `useNotifications()` hook managing unread items, `unreadCount`, polling, and optimistic mutations shared between the bell dropdown and the history view.
- `NotificationBell.tsx` — app-bar bell trigger button + unread count badge + anchored `NotificationPanel`.
- `NotificationPanel.tsx` — portaled unread-only dropdown dialog (`z-50`, `role="dialog"`).
- `NotificationHistoryView.tsx` — full read + unread history `DataTable` with filtering, sorting, column picker, pagination, mark-read, ticket open, and delete confirmation dialog (`AlertDialog`).
- `format.ts` — shared relative/full timestamp and notification type label helpers (zero imports from `web/src/ops/`).

None of these files import from `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite`, guaranteeing `web/src/ops/__tests__/bundle-isolation.test.ts` continues to pass.

### 7.2 Polling & Shared State Behavior

- `NotificationsProvider` mounts inside `OpsWorkspaceShell` and `PortalApp`, receiving `userId = user?.id ?? null`.
- On mount or `userId` change:
  - Resets local state and aborts any in-flight request.
  - If `userId` is present, fetches `GET /api/v1/notifications?q=read:eq:false&limit=50&s=-created_at` immediately.
- **Polling schedule (10s + jitter):**
  - After each poll settles (success or error), schedules the next poll with `setTimeout` after `10_000 + Math.floor(Math.random() * 2_000)` ms (10–12s). Using chained `setTimeout` instead of `setInterval` prevents overlapping requests on slow networks.
  - When `document.visibilityState === 'hidden'`, clears the pending timer and skips polling until `visibilitychange` reports `'visible'`, at which point it triggers an immediate refresh and resumes the schedule.
- **Optimistic synchronization between bell and history:**
  - `markRead(id)`: optimistically removes `id` from `unreadItems` and decrements `unreadCount` (clamped at `0`), calls `PATCH /api/v1/notifications/{id}` with `{ read: true }`, and refreshes on failure.
  - `markAllRead()`: optimistically clears `unreadItems` and sets `unreadCount = 0`, calls `POST /api/v1/notifications/read-all`, and refreshes on failure.
  - `deleteNotification(id, wasUnread)`: calls `DELETE /api/v1/notifications/{id}` and updates `unreadItems` / `unreadCount` if the deleted item was unread.
  - Also exposes a monotonic `mutationVersion` counter (or listener) so if the user clicks "Mark all read" in the bell while viewing the Notification History view, the history table stays in sync.

### 7.3 Bell Button & Unread Dropdown (`NotificationBell` + `NotificationPanel`)

- **Bell button:**
  - Uses shared `Button` (`variant="outline"` or ghost icon button matching `ThemeToggle` sizing in each workspace header) with `lucide-react` `Bell` icon and `Tooltip`.
  - Accessible label: `"Notifications"` when `unreadCount === 0`, `"Notifications (N unread)"` when `unreadCount > 0`; `aria-haspopup="dialog"`, `aria-expanded={open}`.
  - Badge: positioned at top-right corner when `unreadCount > 0`, showing `unreadCount > 99 ? '99+' : String(unreadCount)` with `tabular-nums`, semantic accent/primary tokens (`bg-primary text-primary-foreground`).
- **Dropdown panel:**
  - Rendered via `createPortal(..., document.body)` with `z-50`, `role="dialog"`, `aria-label="Notifications"`, opaque `bg-popover text-popover-foreground border border-border shadow-[var(--surfaces-shadow-dialog)]` matching `DESIGN.md` and Radix overlays (above `ConflictToast` at `z-40`).
  - Anchored below the bell button (`width: min(360px, viewport - 16px)`), clamped to viewport edges, repositioned on scroll/resize.
  - Closes on outside click, `Escape` (returning focus to the bell button), selecting a notification, or clicking "View all notifications".
  - Because it carries `role="dialog"`, `OpsWorkspaceShell`'s existing `hasOpenModalOverlay()` automatically suppresses single-key workbench shortcuts (`c`, `/`, `j`/`k`) while the dropdown is open, and `ConflictToast` stays cleanly beneath it.
  - Header row: `"Notifications"` heading + `"Mark all read"` button (shown while `unreadCount > 0`).
  - List body (`max-h-[60dvh] overflow-y-auto`): unread items newest-first. Each row contains:
    - Main clickable area: unread indicator dot (`bg-primary`), `title` (truncated), optional `body` (`line-clamp-2`), and relative timestamp with full timestamp `Tooltip`. Clicking marks the item read, closes the panel, and calls `onOpenTicket(notification)`.
    - Trailing icon button (`Check`, `aria-label="Mark as read"`): marks read without navigating or closing the panel.
    - Empty state: `"No unread notifications"`.
  - Footer row: `"View all notifications"` button that closes the panel and opens the Notification History view (`onOpenHistory()`).
  - No delete action in the dropdown.

### 7.4 Notification History View (`NotificationHistoryView`)

- Uses shared `Card`, `DataTable`, `ColumnPicker`, `Button`, `Alert`, `AlertDialog`, and `Tooltip`.
- Maintains its own server-backed query state (`limit = 20`, `offset`, `sort` defaulting to `created_at` descending, and per-column `filters`) calling `GET /api/v1/notifications`.
- Columns:
  - **Title** (`visibility: 'always'`, sortable `title`, text filter `title:like:...`): displays `title` as a link-styled button (opens the ticket and marks read if unread) with muted `body` subtitle underneath.
  - **Type** (sortable `notification_type`, select filter `notification_type:eq:...`): `/ops` offers all three options (`Assigned to you`, `Group assigned`, `Status changed`); `/portal` offers `Status changed` (demotion cleanup guarantees no assignment notifications remain for requesters). Rendered with semantic `Badge`.
  - **Read** (sortable `read`, select filter `read:eq:true|false` using `BOOL_FILTER_OPTIONS` and `boolCell`).
  - **Created** (sortable `created_at`, relative timestamp with full timestamp `Tooltip`).
  - **Actions** (`visibility: 'always'`, `noTruncate`):
    - Mark as read (`Check` button) shown when `!notification.read`.
    - Delete (`Trash2` button) opening an `AlertDialog` confirmation (`"Delete notification?"` with notification title and `"This action cannot be undone."`). Confirming calls `deleteNotification` and reloads the current page (stepping back a page if the last row on a non-zero offset page was deleted).
- Top bar includes title (`"Notifications"`), `"Mark all read"` button (when `unreadCount > 0`), `"Refresh"` button, `ColumnPicker` (persisted per workspace key, e.g. `ops-notifications` / `portal-notifications`), and workspace back button (`"Back to Active Queue"` in `/ops`, `"Back to My Tickets"` in `/portal`).
- Pagination header (`Showing X–Y of Z`, `Previous` / `Next` buttons) using `total` from `NotificationListResponse`.

### 7.5 Workspace Integrations

#### Operator Workbench (`/ops/*`)
- **App bar (`OpsWorkspaceShell`):** Mount `NotificationBell` in `<nav aria-label="Operator workspace">` right before `ThemeToggle`.
- **Sidebar (`TicketSidebar`):** Add a `"Notifications"` button (prefix `NTF`, optional unread count badge when `unreadCount > 0`) inside the `History` section alongside `"Archive Search"`.
- **Active view:** Extend `activeView` union in `OpsWorkspaceShell` with `'notifications'`. Opening from the bell footer or sidebar switches `activeView` to `'notifications'`.
- **Opening a ticket from a notification (`onOpenTicket`):**
  1. Check local SQLite (`db.getOptional('SELECT id FROM tickets WHERE id = ?', [ticketId])`).
  2. If found (active ticket), call `openTicketTab(ticketId)` for an immediate 0ms tab open.
  3. If not found locally (archived ticket or not yet synced), switch `activeView` to `'archive'` and pass `initialTicketId` to `ArchiveSearchView` so it fetches `GET /api/v1/tickets/{ticketId}` and displays the full read-only detail pane (with comments, links, attachments, watchers, and the Reopen action). If `GET /api/v1/tickets/{ticketId}` returns `404` (e.g., ticket was removed), `ArchiveSearchView` surfaces its existing error alert cleanly.

#### Requester Portal (`/portal/*`)
- **App bar (`PortalApp`):** Mount `NotificationBell` in `<nav aria-label="Requester portal">` right before `ThemeToggle`.
- **Routes:** Add `<Route path="notifications" element={...} />` rendering `NotificationHistoryView` inside `PortalApp`.
- **Opening a ticket from a notification (`onOpenTicket`):** Navigate to `/portal/tickets/${encodeURIComponent(notification.ticket_id)}`. If the requester no longer has access (for example, they were removed as a participant after the notification was created), `PortalTicketDetail` already handles `404` cleanly with an error state and back button.

## 8. Left to the Builder

- Exact Rust submodule file breakdown under `crates/kinet-api/src/notifications/` (`mod.rs`, `routes.rs`, `emit.rs`, etc.) and exact SQL query-builder structure.
- Exact CSS/Tailwind spacing classes, icon sizing, and responsive refinements within `DESIGN.md` tokens.
- Exact test file placement and mock helper organization across `crates/kinet-api/tests/` and `web/src/**/__tests__/`.
- Exact manual prose and navigation placement in `website/docs/guides/notifications.md` and `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/notifications.md`.

## 9. Verification & Documentation Sync

- **Backend:**
  - `cargo fmt --check`
  - `cargo clippy --all-targets -- -D warnings`
  - `cargo test` (including new SQLx integration tests covering all 5 trigger paths, deduplication/priority, self-action exclusion, inactive user exclusion, portal vs workbench scoping, demotion cleanup in `users/routes.rs::update_user`, query filters/sorting/pagination, `unread_count`, `PATCH`, `POST /read-all`, `DELETE`, and cross-user `404` isolation)
  - Regenerate `crates/kinet-api/openapi.json`
- **Frontend:**
  - Regenerate `web/src/generated/api/` via `npm run generate:api`
  - `npm run build` (`tsc --noEmit && vite build`)
  - `npm test -- --run` (including new unit/component tests for polling with jitter, bell/panel, history table, `/ops` + `/portal` integration, and existing `bundle-isolation.test.ts`)
- **Manual site (`website/`):**
  - Add `website/docs/guides/notifications.md` and Japanese translation `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/notifications.md` (with matching `{#anchor}` IDs), register in `website/sidebars.ts`, and cross-link from `operator-workbench.md` and `requester-portal.md`.
  - Verify `cd website && npm run build` (and `python scripts/check-translations.py` if applicable).
