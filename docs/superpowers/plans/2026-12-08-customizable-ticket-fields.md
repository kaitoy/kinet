# Customizable Ticket Fields and Selectable Option Lists Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace hardcoded ticket `status`, `priority`, and type-specific `details` field/option definitions with runtime-customizable metadata synced via PowerSync to the Operator Workbench, exposed via REST to the Requester Portal, dynamically validated server-side, integrated with Decision API suggestions, and managed through an Admin UI.

**Architecture:** Unified 2-table PostgreSQL metadata model (`ticket_field_definitions` + `ticket_field_options`) plus `schema_audit_logs`, seeded with 100% backward-compatible defaults in migration `0005_custom_ticket_fields.sql`. Both metadata tables replicate to Operator Workbench OPFS SQLite via PowerSync for 0ms local-first rendering, while `kinet-api` validates mutations dynamically and serves a filtered REST schema to the zero-WASM Requester Portal.

**Tech Stack:** Rust (`Axum`, `SQLx`, `utoipa`), PostgreSQL 17, PowerSync (`@powersync/web`, `@powersync/react`), React 19 + TypeScript + Vite (`vitest`, `@testing-library/react`), `@hey-api/openapi-ts`.

**Spec:** `docs/superpowers/specs/2026-12-08-customizable-ticket-fields-design.md`

## Global Constraints

- All code, comments, documentation, commit messages, and tests must be written in English.
- Every new or modified public/exported Rust symbol (`pub`) requires `///` doc comments; every exported TypeScript symbol requires JSDoc (`/** ... */`).
- **Critical UI boundary:** Never import `@powersync/*`, `@journeyapps/wa-sqlite`, or `web/src/ops/*` into `web/src/portal/`, `web/src/auth/`, or `web/src/shared/`. Enforced by `web/src/ops/__tests__/bundle-isolation.test.ts` (must run `npm run build` before `npm test -- --run`).
- Static checks must pass cleanly: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `npx tsc --noEmit`, `npm run build`.
- OpenAPI (`crates/kinet-api/openapi.json`) and generated TS bindings (`web/src/generated/api/`) must be regenerated via `cargo run --bin export_openapi` and `npm run generate:api` — never hand-edited.
- Field keys match `^[a-z][a-z0-9_]{0,63}$` and cannot collide with reserved ticket columns (`id`, `ticket_key`, `ticket_type`, `title`, `description`, `status`, `priority`, `requester_id`, `requester_email`, `requester_name`, `assignee_id`, `details`, `version`, `is_archived`, `created_at`, `updated_at`, `closed_at`) or across `global` vs per-type scopes. Option keys match `^[a-z0-9][a-z0-9_-]{0,63}$`.
- Safe removal policy: referenced fields/options (active or archived tickets) return `409 Conflict` on `DELETE` and can only be deactivated; unused non-system fields and unused options can be hard-deleted.
- Status workflow invariants per ticket type: `>= 1` active open status, `>= 1` active closed status, exactly `1` active `is_initial` open status, exactly `1` active `is_reopen_target` open status; `is_closed` cannot be mutated if any active or archived ticket uses that status (`409 Conflict`). `priority` always retains `>= 1` active option.

## Review Focus

- **Atomic status workflow flag transfer:** Promoting another active open status to `is_initial = true` or `is_reopen_target = true` must clear the previous flag atomically inside the transaction without failing on partial unique indexes -> tested in Task 3 (`schema_api_test.rs`).
- **Archived-only ticket references block deletion and `is_closed` flip:** A field or option used exclusively by an archived (`is_archived = TRUE`) ticket must still fail with `409 Conflict` on `DELETE` and `is_closed` mutation -> tested in Task 3 (`schema_api_test.rs`).
- **PATCH grandfathering with deactivated values + newly required fields:** Patching an unrelated column (e.g. `title`) on a ticket that holds a deactivated status, deactivated priority, deactivated select option, and misses a newly added required field must succeed (`200`), while explicitly clearing an already-populated required field must fail (`400`) -> tested in Task 2 & Task 4.
- **Portal server-enforced privacy boundary:** An operator-only (`requester_visible = FALSE`) custom field stored on an `inquiry` or `request` ticket must be stripped from all `/api/v1/portal/tickets*` responses, and submitting an operator-only field key to `POST /api/v1/portal/tickets` must return `400` -> tested in Task 4 (`schema_api_test.rs`).
- **Tri-state boolean & `multi_select` partial edits with deactivated options:** Leaving an optional `boolean` unset omits the key from `details` (does not write `false`), and editing a `multi_select` that retains an existing deactivated option while adding/removing active options succeeds -> tested in Task 2, Task 5, & Task 6.

---

### Task 1: Database Migration `0005_custom_ticket_fields.sql` and PowerSync Sync Rules

**Files:**
- Create: `crates/kinet-api/migrations/0005_custom_ticket_fields.sql`
- Modify: `infra/powersync/sync-rules.yaml:1-18`
- Test: `crates/kinet-api/tests/schema_api_test.rs` (initial migration/seed test)

**Interfaces:**
- Produces: PostgreSQL tables `ticket_field_definitions`, `ticket_field_options`, `schema_audit_logs`; drops `tickets_priority_check`; adds both metadata tables to `powersync` publication and `infra/powersync/sync-rules.yaml`.

- [ ] **Step 1: Write failing integration test verifying seeded schema tables and unconstrained `tickets.priority`**

Create `crates/kinet-api/tests/schema_api_test.rs` with `#[sqlx::test(migrations = "./migrations")] async fn migration_seeds_builtin_fields_options_and_drops_priority_check(pool: PgPool)` asserting:
- `ticket_field_definitions` contains 1 `priority` row (`scope = 'global'`, `is_system = true`, `default_value = '"medium"'`), 6 `status` rows (`is_system = true`), and 24 `detail` rows (`is_system = false`, all `default_value IS NULL`, `requester_visible = true` for `inquiry.category`, `inquiry.channel`, `request.request_category`, `request.target_system`, `request.requested_due_at` and `false` for all other detail rows).
- `ticket_field_options` contains 4 `priority` options (`urgent`, `high`, `medium`, `low`), exact open/closed/initial/reopen-target status counts per ticket type matching `TicketType`, and exact seeded select options for `severity` (4), `change_type` (3), `risk_level` (3), `channel` (4) with non-empty `description`.
- `schema_audit_logs` table exists and accepts inserts.
- `tickets_priority_check` constraint no longer exists on `tickets`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd crates/kinet-api && cargo test --test schema_api_test migration_seeds_builtin_fields_options_and_drops_priority_check`
Expected: FAIL (`relation "ticket_field_definitions" does not exist`).

- [ ] **Step 3: Create `crates/kinet-api/migrations/0005_custom_ticket_fields.sql` and update `infra/powersync/sync-rules.yaml`**

Implement `0005_custom_ticket_fields.sql` per Spec Section 4.1 & 4.2:
- `ALTER TABLE tickets DROP CONSTRAINT IF EXISTS tickets_priority_check;`
- Create `ticket_field_definitions`, `ticket_field_options`, and `schema_audit_logs` with all `CHECK` constraints, `UNIQUE` constraints, partial unique indexes (`uq_ticket_field_options_initial`, `uq_ticket_field_options_reopen_target`), and ordering indexes.
- Seed deterministic UUIDs for:
  - `priority` (global) + 4 options with exact existing Decision API descriptions from `tickets/suggestions.rs`.
  - 6 per-type `status` definitions + all existing open/closed statuses with exact `is_closed`, `is_initial`, `is_reopen_target` flags from `domain/ticket.rs`.
  - All 24 built-in detail fields (matching `web/src/ops/ticketFieldMeta.ts` labels, placeholders, kinds, display order, `default_value = NULL`, and `requester_visible` per Spec Section 4.1) + options for `severity`, `change_type`, `risk_level`, `channel` with exact Decision API descriptions.
- Idempotent `DO $$` block adding `ticket_field_definitions` and `ticket_field_options` to `powersync` publication if it exists.
- Update `infra/powersync/sync-rules.yaml` to include both `SELECT` statements under `operator_active.data`.

- [ ] **Step 4: Run test to verify it passes**

Run: `cd crates/kinet-api && cargo test --test schema_api_test migration_seeds_builtin_fields_options_and_drops_priority_check`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/migrations/0005_custom_ticket_fields.sql infra/powersync/sync-rules.yaml crates/kinet-api/tests/schema_api_test.rs
git commit -m "feat(schema): add custom ticket fields migration, seed data, and PowerSync sync rules"
```

---

### Task 2: Backend Schema Snapshot & Dynamic Validation Engine (`crates/kinet-api/src/schema/mod.rs`)

**Files:**
- Create: `crates/kinet-api/src/schema/mod.rs`
- Modify: `crates/kinet-api/src/domain/ticket.rs:268-276` (change `fn is_valid_iso8601` to `pub(crate) fn is_valid_iso8601`)
- Modify: `crates/kinet-api/src/lib.rs:1-14` (declare `pub mod schema;`)

**Interfaces:**
- Consumes: `TicketType`, `is_valid_iso8601` (`domain/ticket.rs`), `ApiError` (`error.rs`), `0005_custom_ticket_fields.sql` tables.
- Produces in `crate::schema`:
  - `pub enum FieldScope { Global, Incident, ChangeRequest, Inquiry, Problem, Release, Request }` with `parse`, `as_str`, `matches_ticket_type(TicketType)`.
  - `pub enum FieldKind { Text, Textarea, Select, MultiSelect, Number, Datetime, Boolean }` with `parse`, `as_str`, `has_options(&self) -> bool`.
  - `pub enum StorageKind { Status, Priority, Detail }` with `parse`, `as_str`.
  - `pub struct FieldOptionRecord`, `pub struct FieldDefinitionRecord`, `pub struct FieldWithOptions` (`#[derive(Serialize, Deserialize, ToSchema)]`).
  - `pub struct TicketSchemaSnapshot` with:
    - `pub async fn load<'e, E: sqlx::PgExecutor<'e>>(executor: E) -> Result<Self, ApiError>`
    - `pub fn from_parts(fields: Vec<FieldWithOptions>) -> Self`
    - `pub fn fields(&self) -> &[FieldWithOptions]`
    - `pub fn portal_fields(&self) -> Vec<FieldWithOptions>`
    - `pub fn default_priority(&self) -> Result<&str, ApiError>`
    - `pub fn default_initial_status(&self, ticket_type: TicketType) -> Result<&str, ApiError>`
    - `pub fn reopen_target_status(&self, ticket_type: TicketType) -> Result<&str, ApiError>`
    - `pub fn cancel_target_status(&self, ticket_type: TicketType) -> Result<&str, ApiError>`
    - `pub fn is_closed_status(&self, ticket_type: TicketType, status: &str) -> bool`
    - `pub fn is_initial_status(&self, ticket_type: TicketType, status: &str) -> bool`
    - `pub fn has_active_open_status(&self, ticket_type: TicketType, status: &str) -> bool`
    - `pub fn is_known_priority(&self, priority: &str) -> bool`
    - `pub fn active_priority_options(&self) -> Vec<&FieldOptionRecord>`
    - `pub fn suggestable_select_detail_fields(&self, ticket_type: TicketType) -> Vec<&FieldWithOptions>`
    - `pub fn validate_priority(&self, priority: &str, existing: Option<&str>) -> Result<(), ApiError>`
    - `pub fn validate_status(&self, ticket_type: TicketType, status: &str, existing: Option<&str>) -> Result<(), ApiError>`
    - `pub fn normalize_and_validate_details_for_create(&self, ticket_type: TicketType, raw: &Map<String, Value>, requester_only: bool) -> Result<Map<String, Value>, ApiError>`
    - `pub fn validate_details_for_patch(&self, ticket_type: TicketType, existing: &Map<String, Value>, merged: &Map<String, Value>, touched_keys: &HashSet<String>) -> Result<(), ApiError>`
    - `pub fn filter_portal_details(&self, ticket_type: TicketType, details: &Value) -> Value`
  - `pub fn validate_field_key(key: &str) -> Result<(), ApiError>`
  - `pub fn validate_option_key(key: &str) -> Result<(), ApiError>`
  - `pub fn validate_default_value(kind: FieldKind, value: &Value, active_option_keys: &[&str]) -> Result<(), ApiError>`

- [ ] **Step 1: Write failing unit tests in `crates/kinet-api/src/schema/mod.rs`**

Add `#[cfg(test)] mod tests` testing:
- `validate_field_key` rejects reserved ticket column names (`status`, `priority`, `details`, `id`), uppercase, leading digits, >64 chars; accepts `customer_tier`, `sla_hours_24`.
- `validate_option_key` rejects uppercase/spaces/>64 chars; accepts `sev1`, `tier-2`, `p0_critical`.
- `normalize_and_validate_details_for_create` validates all 7 `FieldKind` types (`text`, `textarea`, `select`, `multi_select`, `number`, `datetime`, `boolean`), enforces `is_required` (including `requester_only` ignoring hidden required fields while still populating hidden `default_value`), rejects inactive options/fields, rejects duplicate items in `multi_select`, rejects non-finite numbers and bad ISO-8601 strings, and rejects `requester_visible = false` keys when `requester_only = true`.
- `validate_details_for_patch` grandfathering:
  - Editing unrelated field (`touched_keys` empty) passes even when ticket has deactivated status/priority/select option and lacks a newly added required field.
  - Explicitly clearing an existing required field fails (`400`).
  - Editing a `multi_select` containing `[deactivated_opt, active_a]` to `[deactivated_opt, active_b]` succeeds, while adding an unrecognized/newly-picked deactivated option fails.
  - Clearing an inactive detail field (`null`) succeeds; writing a new non-null value to an inactive detail field fails.
- `filter_portal_details` keeps only keys whose field definition has `requester_visible = true` (active or inactive) and strips operator-only keys.
- `is_closed_status`, `is_initial_status`, `cancel_target_status` (prefers active closed `cancelled`, falls back to first active closed status), `reopen_target_status`.

- [ ] **Step 2: Run unit tests to verify they fail**

Run: `cd crates/kinet-api && cargo test --lib schema::`
Expected: FAIL (unimplemented/missing module).

- [ ] **Step 3: Implement `crates/kinet-api/src/schema/mod.rs`, expose `is_valid_iso8601`, and wire `pub mod schema;` in `lib.rs`**

Implement all types, `TicketSchemaSnapshot::load`, and pure validation/filtering logic cleanly with full `///` doc comments.

- [ ] **Step 4: Run unit tests to verify they pass**

Run: `cd crates/kinet-api && cargo test --lib schema::`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/schema/mod.rs crates/kinet-api/src/domain/ticket.rs crates/kinet-api/src/lib.rs
git commit -m "feat(schema): implement TicketSchemaSnapshot loader and dynamic validation engine"
```

---

### Task 3: Schema Management REST Endpoints and Audit Logs (`crates/kinet-api/src/schema/routes.rs`)

**Files:**
- Create: `crates/kinet-api/src/schema/routes.rs`
- Modify: `crates/kinet-api/src/schema/mod.rs` (add `pub mod routes; pub use routes::router;`)
- Modify: `crates/kinet-api/src/lib.rs:52-62` (merge `schema::router()`)
- Test: `crates/kinet-api/tests/schema_api_test.rs`

**Interfaces:**
- Consumes: `AdminUser`, `OperatorUser`, `RequesterUser` (`auth`), `TicketSchemaSnapshot`, `validate_field_key`, `validate_option_key`, `validate_default_value` (`schema`), `ApiError` (`error`).
- Produces: Axum `Router<AppState>` implementing all 11 endpoints from Spec Section 5.3:
  - `GET /api/v1/schema` (`OperatorUser`) -> `TicketSchemaResponse { fields: Vec<FieldWithOptions> }`
  - `GET /api/v1/portal/schema` (`RequesterUser`) -> `TicketSchemaResponse { fields: Vec<FieldWithOptions> }`
  - `POST /api/v1/schema/fields` (`AdminUser`) -> `201 FieldWithOptions`
  - `PATCH /api/v1/schema/fields/{id}` (`AdminUser`) -> `200 FieldWithOptions`
  - `POST /api/v1/schema/fields/reorder` (`AdminUser`) -> `200 TicketSchemaResponse`
  - `DELETE /api/v1/schema/fields/{id}` (`AdminUser`) -> `204 No Content` (or `409 Conflict` / `400 Bad Request`)
  - `POST /api/v1/schema/fields/{id}/options` (`AdminUser`) -> `201 FieldOptionRecord`
  - `PATCH /api/v1/schema/options/{id}` (`AdminUser`) -> `200 FieldOptionRecord`
  - `POST /api/v1/schema/fields/{id}/options/reorder` (`AdminUser`) -> `200 FieldWithOptions`
  - `DELETE /api/v1/schema/options/{id}` (`AdminUser`) -> `204 No Content` (or `409 Conflict` / `400 Bad Request`)
  - `GET /api/v1/schema/audit-logs` (`AdminUser`) -> `200 SchemaAuditLogsResponse { items, total, limit, offset }`

- [ ] **Step 1: Write failing integration tests in `crates/kinet-api/tests/schema_api_test.rs`**

Add integration tests covering:
- RBAC: operator & requester receive `403` on all admin mutations and `GET /api/v1/schema/audit-logs`; operator gets `200` on `GET /api/v1/schema`, requester gets `403` on `GET /api/v1/schema` and `200` on `GET /api/v1/portal/schema` (and `GET /api/v1/portal/schema` excludes `incident`/`problem`/`change_request`/`release` fields and `requester_visible = false` fields while keeping inactive options on visible fields).
- Field CRUD & reorder: create global and per-type custom fields (all kinds including `select` with initial options), reject duplicate/global-vs-type key collision (`409`), reject reserved keys (`400`), edit label/required/default/placeholder/requester_visible/is_active, reorder fields within a scope, reject deactivating/deleting system `status`/`priority` fields (`400`).
- Safe field deletion: unused custom field deletes (`204`); custom field present in an **archived-only** ticket's `details` returns `409 Conflict`, then deactivating it succeeds (`200`).
- Option CRUD, reorder & workflow invariants:
  - Add/edit/reorder options on `priority`, `status`, and `select`/`multi_select` detail fields.
  - **Atomic flag transfer:** creating or patching a second open status with `is_initial = true` or `is_reopen_target = true` atomically clears the flag on the previous option and succeeds (`200`/`201`).
  - Reject unsetting `is_initial`/`is_reopen_target` directly (`400`), rejecting closed status as initial/reopen (`400`), rejecting deactivating/deleting the last active closed status, last active open status, current initial/reopen status, or last active priority (`400`).
  - **Archived-only reference guard:** option referenced only by an archived ticket returns `409 Conflict` on `DELETE` AND on flipping `is_closed` (`PATCH`), while unused option allows both `is_closed` toggle and `DELETE` (`204`).
  - Deactivating the option currently set as `priority.default_value` auto-updates `default_value` to the first remaining active priority option.
- Audit log: `GET /api/v1/schema/audit-logs` returns chronological diffs with `actor_display_name` and `request_id` for create, update, reorder, deactivate, reactivate, and delete actions.

- [ ] **Step 2: Run integration tests to verify they fail**

Run: `cd crates/kinet-api && cargo test --test schema_api_test`
Expected: FAIL (404 / routes not implemented).

- [ ] **Step 3: Implement `crates/kinet-api/src/schema/routes.rs` and mount in `lib.rs`**

Implement all 11 handlers with `#[utoipa::path(...)]` annotations, `SELECT ... FOR UPDATE` on the parent `ticket_field_definitions` row inside transactions, full invariant & usage queries across active + archived tickets, atomic `is_initial`/`is_reopen_target` swaps, `default_value` reconciliation, and `schema_audit_logs` inserts.

- [ ] **Step 4: Run integration tests to verify they pass**

Run: `cd crates/kinet-api && cargo test --test schema_api_test`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/schema/routes.rs crates/kinet-api/src/schema/mod.rs crates/kinet-api/src/lib.rs crates/kinet-api/tests/schema_api_test.rs
git commit -m "feat(schema): add admin schema CRUD, reorder, safe deletion, portal schema, and audit log endpoints"
```

---

### Task 4: Wire Dynamic Schema into Ticket Flows, Decision API Suggestions, and OpenAPI/TS Bindings

**Files:**
- Modify: `crates/kinet-api/src/sync/upload.rs` (load `TicketSchemaSnapshot` in `handle_upload`, dynamic PUT validation + PATCH grandfathering + dynamic `is_closed_status`)
- Modify: `crates/kinet-api/src/tickets/reopen.rs` (load `TicketSchemaSnapshot`, dynamic `is_closed_status` & `reopen_target_status`)
- Modify: `crates/kinet-api/src/portal/routes.rs` (load `TicketSchemaSnapshot`, dynamic initial/cancel/comment-resume/priority/details validation, server-side `filter_portal_details` on all portal ticket responses)
- Modify: `crates/kinet-api/src/tickets/search.rs` (validate `priority` filter against `schema.is_known_priority`)
- Modify: `crates/kinet-api/src/tickets/suggestions.rs` (change `TicketSuggestionsRequest.priority` to `Option<String>`, load `TicketSchemaSnapshot`, build `priority` and `detail__*` Choice questions dynamically from active options & descriptions)
- Modify: `crates/kinet-api/src/openapi.rs` (register all 11 schema paths + DTO schemas + update `expected_paths` unit test)
- Regenerate: `crates/kinet-api/openapi.json` and `web/src/generated/api/*`
- Test: `crates/kinet-api/tests/schema_api_test.rs` (end-to-end dynamic flow tests) + all existing backend tests

**Interfaces:**
- Consumes: `TicketSchemaSnapshot` (`schema/mod.rs`), schema route handlers & DTOs (`schema/routes.rs`).
- Produces: Dynamic runtime behavior across `/api/v1/sync/upload`, `/api/v1/tickets/{id}/reopen`, `/api/v1/tickets/search`, `/api/v1/tickets/{id}/suggestions`, `/api/v1/portal/*`, updated `openapi.json`, and regenerated `web/src/generated/api/`.

- [ ] **Step 1: Write failing end-to-end integration tests in `crates/kinet-api/tests/schema_api_test.rs`**

Add integration tests covering:
- `sync/upload` `PUT` with custom priority, custom status, global + per-type custom fields (`number`, `boolean`, `multi_select`, `select`, `datetime`, `text`, `textarea`), default application, and `400` rejection on missing required field or deactivated option.
- `sync/upload` `PATCH` grandfathering: after deactivating a ticket's status, priority, and select option and adding a new required custom field, patching `title` succeeds (`200`), while changing `priority` to a deactivated value or clearing an already-set required field fails (`400`).
- `reopen`: setting a custom active open status as `is_reopen_target = true` causes `POST /api/v1/tickets/{id}/reopen` to transition closed/archived tickets to that custom status.
- `portal`:
  - Custom `requester_visible = true` field accepted on `POST /api/v1/portal/tickets` and returned; `requester_visible = false` field rejected (`400`) on create and stripped from `GET /api/v1/portal/tickets`, `GET /api/v1/portal/tickets/{id}`, and `POST /api/v1/portal/tickets/{id}/cancel` when set by an operator via `sync/upload`.
  - Custom `is_initial` status governs cancel eligibility; cancelling transitions to active closed `cancelled` (or first active closed status if `cancelled` is deactivated).
- `search`: `GET /api/v1/tickets/search?priority=<custom_or_deactivated>` returns matching tickets (`200`), while `?priority=nonexistent` returns `400`.
- `suggestions`: with mock Decision API server, adding a custom priority option (`p0_blocker`) and a custom `select` detail field (`component` with options `api`/`web`) causes `POST /api/v1/tickets/{id}/suggestions` to send dynamic criteria for both and return accepted suggestions for custom values.

- [ ] **Step 2: Run new integration tests to verify they fail**

Run: `cd crates/kinet-api && cargo test --test schema_api_test`
Expected: FAIL (hardcoded validation rejects custom fields/options).

- [ ] **Step 3: Update `upload.rs`, `reopen.rs`, `portal/routes.rs`, `search.rs`, `suggestions.rs`, and `openapi.rs`**

- In `sync/upload.rs`: load `TicketSchemaSnapshot::load(&mut *tx)` once per upload transaction; use dynamic `validate_status`, `validate_priority`, `normalize_and_validate_details_for_create`, `validate_details_for_patch`, `is_closed_status`. Note: remove eager `validate_status`/`Priority::parse` inside `parse_ticket_patch` so PATCH grandfathering can compare against `row.status`/`row.priority` after merge.
- In `tickets/reopen.rs`: load `TicketSchemaSnapshot::load(&mut *tx)`; use `is_closed_status` and `reopen_target_status`.
- In `portal/routes.rs`: load `TicketSchemaSnapshot`; validate `create_ticket` with `requester_only = true`, apply `inquiry.channel = "portal"` when active and unset, apply `filter_portal_details` on all returned `TicketRecord`s; use dynamic `is_closed_status`, `has_active_open_status`, `is_initial_status`, `cancel_target_status`.
- In `tickets/search.rs`: validate optional `priority` query param against `schema.is_known_priority`.
- In `tickets/suggestions.rs`: change `TicketSuggestionsRequest.priority` to `Option<String>`; build `priority` and `detail__*` questions from `TicketSchemaSnapshot`; keep pure helper `build_suggestion_questions(&TicketSchemaSnapshot, TicketType, &[CandidateTicket])` and `filter_and_build_response(&TicketSchemaSnapshot, ...)` unit-tested.
- In `openapi.rs`: register all 11 schema paths and DTOs under tag `"schema"` and update `expected_paths` in `openapi::tests`.

- [ ] **Step 4: Regenerate OpenAPI spec and TypeScript API client, then run full backend tests & linters**

Run:
```powershell
cd crates/kinet-api; cargo run --bin export_openapi
cd ../../web; npm run generate:api
cd ../crates/kinet-api; cargo fmt --check; cargo clippy --all-targets -- -D warnings; cargo test
```
Expected: All unit tests, integration tests (including existing `portal_test`, `sync_upload_test`, `tickets_search_reopen_test`, `suggestions_test`, and `schema_api_test`), `cargo fmt`, and `cargo clippy` PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/ crates/kinet-api/tests/schema_api_test.rs crates/kinet-api/openapi.json web/src/generated/api/
git commit -m "feat(api): wire dynamic ticket schema into sync, portal, reopen, search, suggestions, and OpenAPI"
```

---

### Task 5: Shared TypeScript Schema Types, Defaults, and Validation Helpers (`web/src/shared/`)

**Files:**
- Modify: `web/src/shared/types.ts` (widen `Priority`, `TicketStatus`, `TicketDetails`, add schema & audit log interfaces)
- Create: `web/src/shared/ticketSchema.ts` (zero PowerSync/WASM imports)
- Create: `web/src/shared/__tests__/ticketSchema.test.ts`

**Interfaces:**
- Consumes: `TICKET_TYPES`, `PRIORITIES`, `OPEN_STATUSES`, `CLOSED_STATUSES`, `DEFAULT_INITIAL_STATUS`, `REOPEN_TARGET_STATUS` (`web/src/shared/types.ts`).
- Produces in `web/src/shared/ticketSchema.ts`:
  - `DEFAULT_TICKET_SCHEMA: TicketSchemaBundle`
  - `formatSchemaSnakeLabel(value: string): string`
  - `isValidSchemaIso8601(raw: string): boolean`
  - `getPriorityOptions(schema, opts?: { includeInactive?: boolean; includeCurrentKey?: string | null }): TicketFieldOption[]`
  - `getStatusOptions(schema, ticketType, opts?: { includeInactive?: boolean; includeCurrentKey?: string | null }): TicketFieldOption[]`
  - `getAllStatusOptions(schema, opts?: { includeInactive?: boolean }): TicketFieldOption[]`
  - `getDefaultPriority(schema): string`
  - `getInitialStatus(schema, ticketType): string`
  - `getReopenTargetStatus(schema, ticketType): string`
  - `isClosedStatusFromSchema(schema, ticketType, status): boolean`
  - `isInitialStatusFromSchema(schema, ticketType, status): boolean`
  - `getDetailFields(schema, ticketType, opts?: { requesterOnly?: boolean; includeInactive?: boolean; existingDetails?: Record<string, unknown> | null }): TicketFieldDefinition[]`
  - `formatPriorityLabel(schema, key): string`
  - `formatStatusLabel(schema, ticketType, key): string`
  - `formatDetailOptionLabel(field, key, opts?: { markInactive?: boolean }): string`
  - `formatDetailDisplayValue(field, value): string | null`
  - `type DetailDraftValue = string | string[]` (`boolean` stored in draft as `'' | 'true' | 'false'`; `number` as string; `multi_select` as `string[]`)
  - `buildDynamicDetailsDraft(fields, existingDetails?, opts?: { applyDefaults?: boolean }): Record<string, DetailDraftValue>`
  - `buildDynamicDetailsPayload(fields, draft, opts: { mode: 'create' | 'update'; existingDetails?: Record<string, unknown> | null }): { details: Record<string, unknown>; error: string | null }`

- [ ] **Step 1: Write failing unit tests in `web/src/shared/__tests__/ticketSchema.test.ts`**

Test:
- `DEFAULT_TICKET_SCHEMA` reproduces all built-in priorities, statuses (open/closed/initial/reopen), and 24 detail fields with exact `requester_visible` flags.
- `getPriorityOptions` / `getStatusOptions` exclude inactive options by default unless `includeInactive` or `includeCurrentKey` matches an inactive value.
- `getDetailFields` orders global fields before ticket-type fields, respects `requesterOnly`, and includes inactive fields only when `existingDetails` has a non-null value.
- `buildDynamicDetailsDraft` & `buildDynamicDetailsPayload` for all 7 field kinds:
  - Tri-state `boolean`: `''` omits key on create (does NOT write `false`) and sends `null` on update if previously set; `'true'` -> `true`, `'false'` -> `false`; required boolean rejects `''`.
  - `number`: parses valid numbers (`42`, `3.5`), rejects non-numeric text (`'abc'`).
  - `multi_select`: emits `string[]` when non-empty, omits/`null` when empty, enforces required.
  - `datetime`: validates ISO-8601 strings.
  - Grandfathering on `mode: 'update'`: untouched missing required field does not block saving unrelated changes, while explicitly clearing a previously populated required field returns a validation error.

- [ ] **Step 2: Run unit tests to verify they fail**

Run: `cd web && npx vitest run src/shared/__tests__/ticketSchema.test.ts`
Expected: FAIL (module not found).

- [ ] **Step 3: Update `web/src/shared/types.ts` and implement `web/src/shared/ticketSchema.ts`**

Keep `web/src/shared/ticketSchema.ts` 100% pure TypeScript with JSDoc on every exported symbol and zero PowerSync/WASM imports.

- [ ] **Step 4: Run unit tests and typecheck**

Run: `cd web && npx tsc --noEmit && npx vitest run src/shared/__tests__/ticketSchema.test.ts`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/shared/types.ts web/src/shared/ticketSchema.ts web/src/shared/__tests__/ticketSchema.test.ts
git commit -m "feat(web): add shared dynamic ticket schema types, defaults, and validation helpers"
```

---

### Task 6: Operator Workbench PowerSync Schema Sync & Dynamic Ticket Rendering (`web/src/ops/`)

**Files:**
- Modify: `web/src/ops/sync/schema.ts` (add `ticket_field_definitions` and `ticket_field_options` tables)
- Modify: `web/src/ops/sync/queries.ts` (add `useTicketSchema()` reading synced tables with `DEFAULT_TICKET_SCHEMA` fallback)
- Modify: `web/src/ops/sync/mutations.ts` (accept optional `schema?: TicketSchemaBundle` in `createTicketOptimistic` and `updateTicketOptimistic`)
- Create: `web/src/ops/TicketSchemaContext.tsx` (`TicketSchemaProvider`, `useOpsTicketSchema`)
- Modify: `web/src/ops/components/TicketDetailsFields.tsx` (render all 7 field kinds including tri-state `boolean` and `multi_select` checkboxes, inactive field/option badges, required indicators, dynamic `SuggestionChip` labels)
- Modify: `web/src/ops/components/CreateTicketModal.tsx` (dynamic status, priority, default values, detail fields)
- Modify: `web/src/ops/components/TicketDetail.tsx` (dynamic status/priority/reopen/closed/detail fields, `DetailDraftValue`, dynamic suggestion labels)
- Modify: `web/src/ops/hooks/useTicketSuggestions.ts` (accept `detailsDraft: Record<string, DetailDraftValue>`)
- Modify: `web/src/ops/components/TicketList.tsx` (dynamic status & priority filter options and badge labels)
- Modify: `web/src/ops/components/ArchiveSearchView.tsx` (dynamic status & priority filter options including inactive options, and badge labels)
- Modify: `web/src/ops/OpsApp.tsx` (call `useTicketSchema()`, wrap shell in `TicketSchemaProvider`, dynamic sidebar status filter reset)
- Test: `web/src/ops/__tests__/operator-ui.test.tsx`, `web/src/ops/__tests__/workbench.test.tsx`, `web/src/ops/__tests__/ticket-suggestions.test.tsx`

**Interfaces:**
- Consumes: `web/src/shared/ticketSchema.ts`, synced SQLite `ticket_field_definitions` & `ticket_field_options`.
- Produces: `useTicketSchema()`, `TicketSchemaProvider`, `useOpsTicketSchema()`, dynamically rendered Operator Workbench components.

- [ ] **Step 1: Write failing component tests for dynamic Operator Workbench rendering**

Add tests in `web/src/ops/__tests__/operator-ui.test.tsx` and `web/src/ops/__tests__/ticket-suggestions.test.tsx`:
- `CreateTicketModal` with custom schema (custom priority `p0`, custom status `awaiting_vendor`, custom `number` + `boolean` + `multi_select` + `select` fields, required field) renders all controls, enforces required validation, omits unset optional `boolean`, and creates a ticket with typed `details` JSON.
- `TicketDetail` with a ticket holding a deactivated status, deactivated priority, and deactivated `select`/`multi_select` option displays the historical options labeled `(Inactive)` and allows saving edits without losing deactivated `multi_select` values.
- `TicketDetail` displays Decision API suggestions for a custom priority and a custom `select` detail field using configured option labels.
- `TicketList` and `ArchiveSearchView` render custom status and priority options in filters and badges.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd web && npx vitest run src/ops/__tests__/operator-ui.test.tsx src/ops/__tests__/ticket-suggestions.test.tsx`
Expected: FAIL (static `PRIORITIES`/`TICKET_STATUSES`/`TICKET_DETAIL_FIELDS` ignore custom schema).

- [ ] **Step 3: Implement PowerSync schema sync, `TicketSchemaContext`, and dynamic rendering across Operator Workbench components**

Update `schema.ts`, `queries.ts`, `mutations.ts`, create `TicketSchemaContext.tsx`, and update `TicketDetailsFields.tsx`, `CreateTicketModal.tsx`, `TicketDetail.tsx`, `useTicketSuggestions.ts`, `TicketList.tsx`, `ArchiveSearchView.tsx`, and `OpsApp.tsx`. Preserve full backward compatibility for standalone component rendering without a provider (defaults to `DEFAULT_TICKET_SCHEMA`).

- [ ] **Step 4: Run all ops tests and typecheck**

Run: `cd web && npx tsc --noEmit && npx vitest run src/ops/__tests__/operator-ui.test.tsx src/ops/__tests__/workbench.test.tsx src/ops/__tests__/ticket-suggestions.test.tsx src/ops/__tests__/connector.test.ts`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/ops/
git commit -m "feat(ops): sync ticket field metadata via PowerSync and render Operator Workbench dynamically"
```

---

### Task 7: Admin Field & Option Customization Screen (`web/src/ops/components/FieldCustomizationView.tsx`)

**Files:**
- Create: `web/src/ops/components/FieldCustomizationView.tsx`
- Modify: `web/src/ops/components/TicketSidebar.tsx` (add `fieldsOpen`, `onOpenFields`, render `Ticket Fields` item under `Administration` when `isAdmin`)
- Modify: `web/src/ops/components/CommandPalette.tsx` (add `onOpenFields` command when `isAdmin`)
- Modify: `web/src/ops/OpsApp.tsx` (add `'fields'` to `activeView`, wire `FieldCustomizationView`)
- Modify: `web/src/styles.css` (add clean layout/badge/reorder styles reusing existing CSS tokens)
- Create: `web/src/ops/__tests__/field-customization.test.tsx`

**Interfaces:**
- Consumes: Admin schema endpoints (`GET/POST/PATCH/DELETE /api/v1/schema/*`), `apiFetch` (`web/src/shared/api.ts`), `TicketFieldDefinition`, `TicketFieldOption`, `SchemaAuditLogRecord` (`web/src/shared/types.ts`).
- Produces: `FieldCustomizationView` component, sidebar & command-palette navigation for admins.

- [ ] **Step 1: Write failing tests in `web/src/ops/__tests__/field-customization.test.tsx`**

Test:
- Loads schema from `GET /api/v1/schema` and switches between `Global` (showing `Priority` + global custom fields) and ticket-type scopes (showing `Status` + type-specific fields).
- Creates a custom `select` field with initial options (`POST /api/v1/schema/fields`), updates a field (`PATCH /api/v1/schema/fields/{id}`), reorders fields (`POST /api/v1/schema/fields/reorder`), deactivates a field, and surfaces `409 Conflict` message cleanly on `DELETE /api/v1/schema/fields/{id}`.
- Adds, edits (including status `is_closed`/`is_initial`/`is_reopen_target`), reorders, deactivates, and deletes selectable options (`status`, `priority`, and custom `select` fields).
- Switches to the `Audit Log` tab and renders entries from `GET /api/v1/schema/audit-logs`.
- Admin sees `Ticket Fields` in `TicketSidebar` while regular `operator` does not.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd web && npx vitest run src/ops/__tests__/field-customization.test.tsx`
Expected: FAIL (component not found).

- [ ] **Step 3: Implement `FieldCustomizationView.tsx`, wire navigation in `TicketSidebar`, `CommandPalette`, and `OpsApp`, and add styles in `web/src/styles.css`**

Follow existing `UserManagementView.tsx` patterns for accessible dialogs, status notices, error alerts, and `AbortController` cleanup. Re-fetch `GET /api/v1/schema` after every mutation so the Admin UI updates immediately.

- [ ] **Step 4: Run tests and typecheck**

Run: `cd web && npx tsc --noEmit && npx vitest run src/ops/__tests__/field-customization.test.tsx src/ops/__tests__/user-management.test.tsx src/ops/__tests__/workbench.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/ops/components/FieldCustomizationView.tsx web/src/ops/components/TicketSidebar.tsx web/src/ops/components/CommandPalette.tsx web/src/ops/OpsApp.tsx web/src/styles.css web/src/ops/__tests__/field-customization.test.tsx
git commit -m "feat(ops): add admin Ticket Fields and Options customization screen"
```

---

### Task 8: Requester Portal Dynamic Rendering & Full-Stack Verification (`web/src/portal/`)

**Files:**
- Modify: `web/src/portal/PortalApp.tsx` (fetch `GET /api/v1/portal/schema` with `AbortController` and `DEFAULT_TICKET_SCHEMA` fallback; pass `schema` to child views)
- Modify: `web/src/portal/PortalCreateTicket.tsx` (accept optional `schema`, dynamically render active priorities and active `requester_visible` detail fields across all 7 kinds using `web/src/shared/ticketSchema.ts`)
- Modify: `web/src/portal/PortalTicketDetail.tsx` (accept optional `schema`, render `requester_visible` detail values & labels dynamically, use `isClosedStatusFromSchema` and `isInitialStatusFromSchema`)
- Modify: `web/src/portal/PortalTicketList.tsx` (accept optional `schema`, format status & priority labels from schema)
- Modify: `web/src/portal/__tests__/portal-ui.test.tsx`

**Interfaces:**
- Consumes: `GET /api/v1/portal/schema`, `web/src/shared/ticketSchema.ts` (zero PowerSync/WASM imports).
- Produces: Fully dynamic Requester Portal respecting strict bundle isolation.

- [ ] **Step 1: Write failing tests in `web/src/portal/__tests__/portal-ui.test.tsx`**

Add tests verifying:
- `PortalApp` fetches `GET /api/v1/portal/schema` and propagates custom priorities, custom statuses, and custom `requester_visible` fields (`select`, `multi_select`, `number`, `boolean`, `datetime`, `text`) into `PortalCreateTicket`, `PortalTicketDetail`, and `PortalTicketList`.
- `PortalCreateTicket` omits hidden (`requester_visible = false`) fields, enforces custom required fields, omits unset optional `boolean` fields, and submits typed JSON values in `details`.
- `PortalTicketDetail` displays custom `requester_visible` detail values, hides non-`requester_visible` keys, locks replies on a custom closed status (including a deactivated closed status), and shows `Cancel Ticket` only on the custom `is_initial` status.

- [ ] **Step 2: Run portal tests to verify they fail**

Run: `cd web && npx vitest run src/portal/__tests__/portal-ui.test.tsx`
Expected: FAIL (portal views ignore dynamic schema).

- [ ] **Step 3: Update `PortalApp.tsx`, `PortalCreateTicket.tsx`, `PortalTicketDetail.tsx`, and `PortalTicketList.tsx`**

Ensure zero imports from `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite`. Default `schema` prop to `DEFAULT_TICKET_SCHEMA` so existing standalone component tests work seamlessly.

- [ ] **Step 4: Run full frontend build + full frontend test suite (including bundle isolation) + full backend checks**

Run:
```powershell
cd web; npx tsc --noEmit; npm run build; npm test -- --run
cd ../crates/kinet-api; cargo fmt --check; cargo clippy --all-targets -- -D warnings; cargo test
```
Expected: Every test in `web/` (including `bundle-isolation.test.ts` and `portal-ui.test.tsx`) and `crates/kinet-api/` PASSES with zero warnings.

- [ ] **Step 5: Commit**

```bash
git add web/src/portal/
git commit -m "feat(portal): render Requester Portal forms, details, and labels dynamically from ticket schema"
```
