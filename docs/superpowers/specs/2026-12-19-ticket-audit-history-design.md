# Ticket Change History API, ID Resolution, and Viewing UI Design

**Issue:** GitHub #22 (Items 1, 3, and 4; automated archival audit recording in `archive_job.rs` is explicitly out of scope)
**Date:** 2026-12-19

## Intent & Why

`kinet` already persists append-only audit entries in `ticket_audit_logs` across ticket creation, field/details edits, comment creation/edits, link creation/removal, portal flows, and reopens, and renders a basic **Audit History** tab in `TicketDetail`. However, three gaps remain before Issue #22 can be closed:

1. `GET /api/v1/tickets/{id}/audit-logs` returns all rows unpaginated with no filtering or sorting controls.
2. Diff entries show raw internal action strings, raw field keys (`details.severity`), and raw UUIDs (`assignee_id`, `requester_id`, `target_ticket_id`), which breaks readability—especially on archived tickets whose referenced peers or inactive users are absent from local SQLite.
3. Frontend test coverage does not yet verify inspecting audit history from `ArchiveSearchView`, pagination, filtering, or resolved reference rendering.

## Goals, Non-Goals, and Anti-Goals

### Goals
- Add `a2flow`-style collection query parameters (`limit`, `offset`, `s`, repeatable `q=field:op:value`, plus repeatable `field` for JSONB `diffs` key presence) to `GET /api/v1/tickets/{id}/audit-logs`.
- Adopt the `a2flow`-style `{ meta, data, error }` response envelope (using `snake_case` keys matching `kinet`'s wire convention) on the three endpoints in scope, backed by a per-request context middleware issuing `request_id` and `received_at`.
- Provide dedicated batch name-resolution endpoints (`POST /api/v1/users/resolve-names` and `POST /api/v1/tickets/resolve-names`) so operators can resolve referenced user and ticket UUIDs—including inactive users and archived tickets—in one request per resource type without bloating list responses.
- Upgrade the Operator Workbench **Audit History** UI with filtering, sort order, incremental pagination ("Load more"), refresh, and human-readable action/field/value formatting (works identically in active `TicketDetail` and read-only `ArchiveSearchView`).
- Regenerate OpenAPI (`crates/kinet-api/openapi.json`) and generated TypeScript API bindings (`web/src/generated/api/`), add full backend & frontend tests, and update the bilingual (`en` & `ja`) manual.

### Non-Goals
- Recording automated archival events in `tickets/archive_job.rs` or altering `ticket_audit_logs.actor_id` nullability (explicitly deferred).
- Migrating existing unrelated `kinet-api` endpoints (`auth`, `portal`, `sync`, `tickets/search`, `schema`, `users` CRUD) to the `{ meta, data, error }` envelope in this change.
- Exposing ticket audit history or name-resolution endpoints to the Requester Portal (`/portal/*`).

### Anti-Goals
- Blocking 0ms local-first ticket opening with eager audit-log network fetches (audit logs must still load strictly on demand when the **Audit History** tab is opened).
- Breaking Requester Portal bundle isolation (`web/src/ops/__tests__/bundle-isolation.test.ts` must continue passing with zero PowerSync/WASM imports in shared/portal modules).
- Failing history rendering when a referenced user/ticket ID cannot be resolved (resolution must be best-effort with graceful fallback to the raw UUID).

## Constraints

- **Wire naming:** `snake_case` JSON fields everywhere (`meta: { request_id, received_at, responded_at }`, `data`, `error`).
- **Query validation:** Unknown field names, unknown filter operators, or uncoercible values must return HTTP `400`.
- **RBAC:** All three endpoints require `OperatorUser` (operators and admins); requesters receive HTTP `403`.
- **UI consistency:** Use existing `web/src/components/ui/` primitives, `web/src/shared/DesignPrimitives.tsx`, and `DESIGN.md` tokens; preserve 200ms delayed Skeleton loading.
- **Documentation & contracts:** All code comments/docs/specs/plans in English; update both English and Japanese manual pages (`website/docs/` and `website/i18n/ja/`).

## Approaches Considered

1. **Sidecar resolution maps embedded in `GET /api/v1/tickets/{id}/audit-logs` (`{ items, total, resolved_users, resolved_tickets }`)**
   - *Tradeoff:* Fewer HTTP round trips, but couples audit-log queries to user/ticket lookup semantics and diverges from `a2flow`'s clean separation of concerns.
2. **`a2flow`-style decoupled collection query + `{ meta, data, error }` envelope + batch `resolve-names` endpoints (Selected)**
   - *Tradeoff:* One lightweight batch `POST` per resource kind present in the rendered page of diffs, in exchange for reusable list-query primitives, lean list responses without expensive `COUNT(*)` or sidecar maps, and reusable user/ticket name resolution endpoints.
   - *Envelope scope:* Scoped to the three endpoints introduced/updated in this task (Option A), rather than migrating the entire API surface at once (Option B), to keep blast radius focused on Issue #22 while establishing the reusable `RequestContext` and `ApiResponse<T>` primitives.

## Design Summary

### Backend (`crates/kinet-api`)

1. **Request context middleware & envelope (`src/response.rs`)**
   - `request_context_middleware` attaches `RequestContext { request_id, received_at }` to Axum request extensions (honoring a valid inbound `X-Request-Id` header or generating a UUIDv4) and sets the `X-Request-Id` response header.
   - `ApiMeta { request_id: String, received_at: DateTime<Utc>, responded_at: DateTime<Utc> }`
   - `ApiEnvelopeError { code: String, message: String, details: Option<Value> }`
   - `ApiResponse<T> { meta: ApiMeta, data: Option<T>, error: Option<ApiEnvelopeError> }`
   - Helper to wrap handler `Result<T, ApiError>` into `ApiResponse<T>` for success (`error: null`) and handler errors (`data: null, error: { code, message }`) with matching HTTP status codes.

2. **Reusable list query parser (`src/query.rs`)**
   - Parses raw query strings (`RawQuery`) to support repeated parameters without adding new crate dependencies:
     - `limit`: integer `1..=1000`, default `20`
     - `offset`: integer `>= 0`, default `0`
     - `s`: comma-separated sort tokens; leading `-` means `DESC`
     - `q`: repeatable `field:op:value` where `op ∈ { eq, ne, lt, lte, gt, gte, like, in }`
     - `field`: repeatable JSONB diff-key presence filter (`a.diffs ? $n`, conjunctive)
   - Only fields exposed in `AuditLogItem` (`id`, `actor_id`, `actor_display_name`, `action`, `request_id`, `created_at` — accepting both `snake_case` and `camelCase` aliases) are filterable/sortable; unknown fields/operators/values return HTTP `400`.
   - Default ordering when `s` is omitted: `created_at DESC, id DESC`.

3. **Endpoints**
   - `GET /api/v1/tickets/{id}/audit-logs` (`OperatorUser`)
     - Query params: `limit`, `offset`, `s`, `q` (repeatable), `field` (repeatable).
     - Returns `ApiResponse<Vec<AuditLogItem>>` (`{ meta, data: AuditLogItem[], error: null }`).
     - Returns `404` envelope if the ticket does not exist.
   - `POST /api/v1/users/resolve-names` (`OperatorUser`)
     - Body: `{ ids: Vec<Uuid> }` (max `1000`; `> 1000` returns HTTP `400`).
     - Deduplicates IDs, queries `users` (including inactive users), omits missing IDs silently.
     - Returns `ApiResponse<Vec<ResolvedUserName>>` where `ResolvedUserName { id: Uuid, display_name: String }`.
   - `POST /api/v1/tickets/resolve-names` (`OperatorUser`)
     - Body: `{ ids: Vec<Uuid> }` (max `1000`; `> 1000` returns HTTP `400`).
     - Deduplicates IDs, queries `tickets` (including archived tickets), omits missing IDs silently.
     - Returns `ApiResponse<Vec<ResolvedTicketName>>` where `ResolvedTicketName { id: Uuid, ticket_key: String, title: String }`.

### Frontend (`web/`)

1. **API client & types (`web/src/shared/api.ts`, `web/src/shared/types.ts`, `web/src/ops/hooks/useResolvedNames.ts`)**
   - Extend `parseErrorEnvelope` in `web/src/shared/api.ts` so it extracts `code`/`message` cleanly from both legacy `{ error: string, message }` and enveloped `{ meta, data: null, error: { code, message } }` responses.
   - Add `ApiEnvelope<T>`, `ResolvedUserName`, `ResolvedTicketName`, and `AuditHistoryQuery` helpers.
   - Add a `useNames`-style hook (`web/src/ops/hooks/useResolvedNames.ts`) that deduplicates and sorts IDs from loaded audit entries, calls `POST /api/v1/users/resolve-names` (for `assignee_id` / `requester_id` IDs not already in `usersById`) and `POST /api/v1/tickets/resolve-names` (for `target_ticket_id`), caches resolved labels across pages, and gracefully falls back to the raw UUID on missing IDs or errors.

2. **Audit History UI (`web/src/ops/components/TicketAuditHistory.tsx` embedded in `TicketDetail.tsx`)**
   - Extract the **Audit History** panel into a focused `TicketAuditHistory` component used by `TicketDetail` (automatically covering both active tickets and `ArchiveSearchView`'s read-only preview).
   - Compact filter/control toolbar:
     - **Action** filter (`All actions` or specific action via `q=action:eq:<action>`)
     - **Field** filter (input/combobox matching `field=<key>`, e.g., `status`, `priority`, `assignee_id`, `details.severity`)
     - **Order** toggle (`Newest first` `-created_at` / `Oldest first` `created_at`)
     - **Refresh** button and **Reset** button (when filters are active)
   - Timeline list + **Load more** button at the bottom whenever the last fetched page returned `limit` items (`offset += limit`, appending deduplicated entries).
   - Human-readable entry rendering:
     - Action badge formatted cleanly (`status_changed` → `Status Changed`, `comment_added` → `Comment Added`, etc.)
     - Field label resolved via active `TicketSchemaSnapshot` for `details.<key>` and readable core labels (`assignee_id` → `Assignee`, `target_ticket_id` → `Target Ticket`, `requester_id` → `Requester`, etc.)
     - Values formatted per field semantics: user UUIDs → display name; `target_ticket_id` → `KEY — Title` (clickable when `onSelectTicket` is provided); `status` / `priority` → schema labels; `link_type` / `visibility` / `ticket_type` → readable labels; `null`/empty → `—`; objects/arrays → compact JSON.

### Verification & Documentation
- Regenerate `crates/kinet-api/openapi.json` and `web/src/generated/api/`.
- Update `crates/kinet-api/src/openapi.rs` unit test for the two new paths and new schemas.
- Add backend integration tests for pagination, `s` sorting, `q` operators, `field` JSONB filtering, `400` validation errors, `{ meta, data, error }` envelope structure, `X-Request-Id` header, `POST /api/v1/users/resolve-names`, `POST /api/v1/tickets/resolve-names` (including inactive users & archived tickets), and requester `403` RBAC.
- Add frontend tests covering filtering, sorting, "Load more" pagination, refresh, human-readable diff/ID resolution & fallback, and opening **Audit History** inside `ArchiveSearchView`.
- Update `website/docs/guides/tickets.md`, `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/tickets.md`, and verify bilingual Docusaurus build.
