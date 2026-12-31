# Requester Notification Rules Consolidation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Define in one place on `NotificationType` what a requester needs to receive each notification type, and use that single source of truth across enqueue checks, email worker eligibility, demotion cleanup, and email deep links.

**Architecture:** Introduce `RequesterRequirement` (`TicketAccess`, `Approver`) and `NotificationType::requester_requirement(self) -> Option<RequesterRequirement>` in `crates/kinet-api/src/notifications/mod.rs`. Replace hardcoded `ApprovalRequested` checks and SQL notification-type literals in `emit.rs`, `worker.rs`, and `mod.rs` with checks and bound slices derived from `requester_requirement()`.

**Tech Stack:** Rust (`kinet-api`), SQLx (PostgreSQL).

**Spec:** `docs/superpowers/specs/2026-12-31-requester-notification-rules-design.md`

## Global Constraints

- Follow `AGENTS.md`: English-only docs/comments/commits; `///` doc comments on all new public symbols; `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` must pass.
- Preserve canonical ordering of `NotificationType::allowed_for_role(Role::Requester)`.
- No DB migration. The only API contract change is the added `NotificationRecord.path` (Task 3).

## Review Focus

- A newly added workbench-only `NotificationType` must be purged on demotion even on a portal-accessible ticket (allowlist-based SQL predicate instead of denylist).
- Pending outbox rows with `ticket_id IS NULL` must be purged on demotion regardless of `notification_type`, matching the worker's rejection of `ticket_id == None`.
- `approval_requested` in-app notifications and pending outbox rows must both survive demotion (even on non-portal tickets), while `approval_decided` must be purged from both tables.
- Requester email deep links must point to `/portal/approvals` for `RequesterRequirement::Approver` and `/portal/tickets/{id}` for `RequesterRequirement::TicketAccess`.
- `NotificationType::allowed_for_role(Role::Requester)` and `NotificationType::requester_requirement()` must never disagree.

---

### Task 1: Add `RequesterRequirement` and `NotificationType::requester_requirement`

**Files:**
- Modify: `crates/kinet-api/src/notifications/mod.rs`

**Interfaces:**
- Produces:
  - `pub enum RequesterRequirement { TicketAccess, Approver }`
  - `pub const fn NotificationType::requester_requirement(self) -> Option<RequesterRequirement>`

- [ ] **Step 1: Write failing unit tests in `crates/kinet-api/src/notifications/mod.rs`**
  - Assert `requester_requirement()` returns:
    - `Some(RequesterRequirement::TicketAccess)` for `TicketCreated`, `TicketStatusChanged`, `PublicCommentAdded`
    - `Some(RequesterRequirement::Approver)` for `ApprovalRequested`
    - `None` for `TicketAssigned`, `TicketGroupAssigned`, `InternalCommentAdded`, `PriorityEscalated`, `ApprovalDecided`
  - Assert the exact list `NotificationType::allowed_for_role` returns for each role.
  - Assert `format_email_content` routes `ApprovalRequested` for `Role::Requester` to `/portal/approvals`.

- [ ] **Step 2: Run unit test to verify it fails**
  - Run: `cargo test --lib notifications::tests`
  - Expected: compile error (`RequesterRequirement` / `requester_requirement` not found).

- [ ] **Step 3: Implement `RequesterRequirement`, `NotificationType::requester_requirement`, and deep-link routing in `crates/kinet-api/src/notifications/mod.rs`**
  - Add documented `pub enum RequesterRequirement { TicketAccess, Approver }`.
  - Add documented `pub const fn requester_requirement(self) -> Option<RequesterRequirement>`.
  - Update `is_allowed_for_role` so `Role::Requester` delegates to `self.requester_requirement().is_some()`.
  - Delete `REQUESTER_NOTIFICATION_TYPES` and derive `allowed_for_role` by filtering `ALL_NOTIFICATION_TYPES`.
  - Add `notification_path(kind, role, ticket_id)` and build the `format_email_content` deep link from it.

- [ ] **Step 4: Run unit tests to verify they pass**
  - Run: `cargo test --lib notifications::tests`
  - Expected: PASS.

---

### Task 2: Unify enqueue check, demotion cleanup, and email worker eligibility

**Files:**
- Modify: `crates/kinet-api/src/notifications/emit.rs`
- Modify: `crates/kinet-api/src/notifications/worker.rs`
- Test: `crates/kinet-api/tests/notifications_emit_test.rs`

**Interfaces:**
- Consumes: `crate::notifications::{NotificationType, RequesterRequirement}`

- [ ] **Step 1: Add/expand integration test assertions in `crates/kinet-api/tests/notifications_emit_test.rs`**
  - In the in-app demotion test: seed `approval_requested` on an incident (must be kept) and `approval_decided` on an own inquiry (must be purged).
  - In `demotion_and_deactivation_purge_pending_outbox_rows`: seed pending `approval_requested` on an incident (must be kept), pending `approval_decided` on an own inquiry (must be purged), and a pending `approval_requested` with `ticket_id = NULL` (must be purged).

- [ ] **Step 2: Run targeted integration tests to confirm RED on the new `ticket_id = NULL` outbox case**
  - Run: `cargo test --test notifications_emit_test demotion`
  - Expected: FAIL because current `outbox_sql` keeps `approval_requested` even when `ticket_id IS NULL`.

- [ ] **Step 3: Refactor `deliver_notifications`, `purge_workbench_notifications_for_demoted_user`, and `is_outbox_recipient_eligible`**
  - In `crates/kinet-api/src/notifications/emit.rs`:
    - Replace the `Role::Requester` guard in `deliver_notifications` with a check of `kind.requester_requirement()`.
    - In `purge_workbench_notifications_for_demoted_user`, filter `ALL_NOTIFICATION_TYPES` by `requester_requirement()` into `approver_types: Vec<&str>` and `ticket_access_types: Vec<&str>`, bind both arrays, and use a single `purge_predicate` for both `notifications` and `notification_outbox`.
  - In `crates/kinet-api/src/notifications/worker.rs`:
    - Replace the `Role::Requester` check in `is_outbox_recipient_eligible` with `match parsed_type.requester_requirement()`.

- [ ] **Step 4: Run full verification suite**
  - Run `cargo fmt --check`
  - Run `cargo clippy --all-targets -- -D warnings`
  - Run `cargo test`
  - Expected: all checks and tests pass with 0 warnings and 0 failures.

---

### Task 3: Drive the portal from the API

**Files:**
- Modify: `crates/kinet-api/src/notifications/routes.rs`, `web/src/shared/types.ts`, `web/src/portal/PortalApp.tsx`
- Regenerate: `crates/kinet-api/openapi.json`, `web/src/generated/api/`
- Test: `crates/kinet-api/tests/notifications_api_test.rs`, `web/src/portal/__tests__/notifications-portal.test.tsx`

- [ ] **Step 1: Return `path` on `NotificationRecord` from `notification_path`, then regenerate the OpenAPI spec and TypeScript bindings**
- [ ] **Step 2: In `PortalApp.tsx`, navigate to `notification.path` and take the history filter types from `GET /api/v1/notifications/preferences`**
- [ ] **Step 3: Run the backend suite, `pnpm run build`, and `pnpm test --run`**
