# Single Source of Truth for Requester Notification Rules

**Issue:** #64 ("Define in one place which notifications a requester may receive")

## Intent and Why

Requester notification rules currently live in six separate places:
- `NotificationType::allowed_for_role` / `REQUESTER_NOTIFICATION_TYPES` in `crates/kinet-api/src/notifications/mod.rs`
- `deliver_notifications` in `crates/kinet-api/src/notifications/emit.rs` (hardcodes `kind != NotificationType::ApprovalRequested`)
- `is_outbox_recipient_eligible` in `crates/kinet-api/src/notifications/worker.rs` (hardcodes `parsed_type == NotificationType::ApprovalRequested`)
- `purge_workbench_notifications_for_demoted_user` in `crates/kinet-api/src/notifications/emit.rs` (hardcodes SQL string literals in two differently shaped `DELETE` statements)
- `format_email_content` in `crates/kinet-api/src/notifications/mod.rs` (hardcodes `input.kind == NotificationType::ApprovalRequested` for requester email deep links)
- `web/src/portal/PortalApp.tsx` (hardcodes the requester type list for the history filter and `approval_requested` for in-app links)

Keeping these rules in one place prevents enqueue, delivery, cleanup, and link formatting from drifting when notification types change.

## Goals, Non-Goals, and Constraints

- **Goal:** Define what a `Role::Requester` needs for every `NotificationType` once, and drive enqueue checks, email worker eligibility, demotion cleanup (both in-app and outbox), and requester email deep links from that definition.
- **Goal:** Remove all SQL string literals for notification types in `purge_workbench_notifications_for_demoted_user` and apply one shared predicate to both `notifications` and `notification_outbox`.
- **Goal:** Let the portal take its filter types and in-app links from the API. The only contract change is the added `NotificationRecord.path`.
- **Non-goal:** No database schema changes and no manual site changes (external behavior is already aligned after PR #62's `2d646e8` fix).
- **Constraint:** Preserve canonical ordering of `NotificationType::allowed_for_role(Role::Requester)` used by notification preferences. Add `///` doc comments on all new public items per `AGENTS.md`.

## Approaches Considered

1. **Exhaustive enum method `NotificationType::requester_requirement(self) -> Option<RequesterRequirement>` (Selected)**
   - `RequesterRequirement` has two variants: `TicketAccess` (requester must be able to open the ticket in the portal) and `Approver` (requester must be an approver of a pending step on an open ticket). `None` means the notification is not allowed for requesters.
   - Exhaustive `match` forces the Rust compiler to flag any newly added `NotificationType`.
2. **Boolean helper `needs_portal_ticket_access(self) -> bool` (Rejected)**
   - Cannot distinguish "disallowed for requesters" from "allowed for approvers", so callers still have to remember a separate role check.
3. **Separate `const` arrays per rule (Rejected)**
   - Adding a new `NotificationType` variant does not trigger a compiler error if one array is missed.

## Design

- **`crates/kinet-api/src/notifications/mod.rs`**
  - Add `pub enum RequesterRequirement { TicketAccess, Approver }`.
  - Add `pub const fn requester_requirement(self) -> Option<RequesterRequirement>` on `NotificationType`.
  - Implement `NotificationType::is_allowed_for_role` for `Role::Requester` via `self.requester_requirement().is_some()`.
  - Delete `REQUESTER_NOTIFICATION_TYPES` and derive `allowed_for_role` by filtering `ALL_NOTIFICATION_TYPES` with `is_allowed_for_role`, which keeps canonical order.
  - Add `notification_path(kind, role, ticket_id)`, which checks for `RequesterRequirement::Approver`. `format_email_content` uses it for deep links and the notifications API returns it as `NotificationRecord.path`.
- **`crates/kinet-api/src/notifications/emit.rs`**
  - In `deliver_notifications`, check `kind.requester_requirement()` for `Role::Requester`.
  - In `purge_workbench_notifications_for_demoted_user`, filter `ALL_NOTIFICATION_TYPES` by `requester_requirement()` into `approver_types` and `ticket_access_types`, bind both slices, and share one `DELETE` condition between `notifications` and `notification_outbox`.
- **`crates/kinet-api/src/notifications/worker.rs`**
  - In `is_outbox_recipient_eligible`, match on `parsed_type.requester_requirement()` for `Role::Requester`.
- **`web/src/portal/PortalApp.tsx`**
  - Navigate to `notification.path`, and fill the history type filter from `GET /api/v1/notifications/preferences`. The filter offers every type until that request succeeds.
- **Tests**
  - Unit tests in `notifications::tests` verify the types each requirement covers, the exact `allowed_for_role` list per role, and requester deep-link routing for `ApprovalRequested`.
  - Integration tests in `notifications_emit_test.rs` verify demotion keeps both in-app and pending outbox `approval_requested` notifications while purging `approval_decided` and inaccessible portal-ticket notifications.
