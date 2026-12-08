# Customizable Ticket Fields and Selectable Option Lists Design (#20)

## 1. Intent & Problem Statement

Currently, `kinet` hardcodes ticket statuses, priorities, and type-specific `details` field definitions across PostgreSQL `CHECK` constraints (`0002_tickets_core.sql`), Rust domain validation (`domain/ticket.rs`, `sync/upload.rs`, `tickets/reopen.rs`, `portal/routes.rs`, `tickets/suggestions.rs`), and frontend metadata (`shared/types.ts`, `ops/ticketFieldMeta.ts`, `portal/PortalCreateTicket.tsx`).

Operators and administrators need runtime customization of:
- **Ticket fields** stored in `tickets.details` (global or scoped to a specific `ticket_type`), supporting rich input types (`text`, `textarea`, `select`, `multi_select`, `number`, `datetime`, `boolean`), required flags, default values, display ordering, requester visibility, and deactivation/deletion.
- **Selectable option lists** for `status` (including open/closed, initial, and reopen-target workflow semantics per ticket type), `priority`, and any built-in or custom `select`/`multi_select` field.

Customization must preserve `kinet`'s two core architectural invariants:
1. **0ms local-first Operator Workbench (`/ops/*`)**: field and option metadata syncs via PowerSync into local OPFS SQLite so forms, filters, lists, and detail panes render with zero network wait.
2. **Lightweight REST-only Requester Portal (`/portal/*`)**: zero WASM and zero PowerSync imports; the portal fetches requester-visible metadata (including inactive labels/closed-status flags needed to render historical tickets accurately) via a dedicated REST endpoint.

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- Model built-in (`status`, `priority`, seeded type-specific `details`) and custom fields/options in normalized PostgreSQL metadata tables seeded with 100% backward-compatible defaults.
- Remove the rigid PostgreSQL `CHECK` constraint on `tickets.priority` and enforce dynamic server-side validation backed by metadata tables across `sync/upload`, `portal`, `reopen`, and `search`.
- Support safe removal semantics: **deactivate (archive)** options or fields referenced by any existing or archived ticket (preserving historical values and readable labels without breaking edits), and allow **hard-delete** only for unused non-system fields and unused options.
- Enforce per-ticket-type workflow invariants atomically: every ticket type must always have at least one active open status, at least one active closed status, exactly one active `is_initial` open status, and exactly one active `is_reopen_target` open status; `priority` must always have at least one active option.
- Record every schema mutation in a dedicated `schema_audit_logs` table.
- Sync metadata tables to Operator Workbench via PowerSync (`powersync` publication + `infra/powersync/sync-rules.yaml`).
- Feed active priority and `select` field options dynamically into Decision API suggestions (`POST /api/v1/tickets/{id}/suggestions`).
- Provide an Admin-only Field & Option Customization UI in the Operator Workbench, and update all Operator Workbench and Requester Portal ticket views/forms/filters to render dynamically.
- Keep OpenAPI 3.1 (`crates/kinet-api/openapi.json`) and generated TypeScript bindings (`web/src/generated/api/`) strictly in sync.

### Non-Goals
- Adding, renaming, or removing the six ITSM `TicketType` values (`incident`, `change_request`, `inquiry`, `problem`, `release`, `request`).
- Customizing `LinkType` or `CommentVisibility`.
- Bulk value migration/remapping when removing an option (explicitly excluded in favor of deactivate-when-in-use + delete-when-unused).
- Status transition state machines or conditional field visibility rules.
- Arbitrary custom-field filter columns in `TicketList` or `ArchiveSearchView` (existing Status and Priority filters become dynamic; adding new filter widgets for arbitrary `details` keys is out of scope).

### Anti-Goals
- Never import `@powersync/*`, `@journeyapps/wa-sqlite`, or `web/src/ops/*` into `web/src/portal/`, `web/src/auth/`, or `web/src/shared/`.
- Never block 0ms Operator Workbench rendering or local mutations on REST schema fetches.
- Never break editing unrelated fields on an existing or archived ticket because it holds a previously deactivated option or deactivated field.
- Never allow mutating a field's `field_key`, `scope`, `field_kind`, or `storage_kind` after creation (preventing type corruption in existing `tickets.details` JSONB).

## 3. Approaches Considered

| Approach | Summary | Trade-offs |
|---|---|---|
| **A. Unified 2-Table Metadata Model (Selected)** | Store `priority`, per-type `status`, and all built-in/custom `details` fields in `ticket_field_definitions`, and all selectable options (with status workflow flags) in `ticket_field_options`, plus `schema_audit_logs`. | Single CRUD/reorder/deactivate/delete abstraction across DB, PowerSync (2 tables), REST API, OpenAPI, Decision API, and Admin UI. Requires partial unique indexes and service-layer checks to enforce status-only flags on `ticket_field_options`. |
| **B. Separate 4-Table Model** | Separate `ticket_statuses`, `ticket_priorities`, `ticket_field_definitions`, and `ticket_field_options` tables, plus `schema_audit_logs`. | Keeps status-only columns off generic options, but triples PowerSync sync tables, REST endpoints, OpenAPI schemas, validation code, and Admin UI management logic. |

**Selection**: Approach **A** was selected by the user because it minimizes sync surface area and keeps schema management, dynamic validation, Decision API integration, and the Admin UI cohesive.

## 4. Database Schema & PowerSync Sync

### 4.1 Migration `crates/kinet-api/migrations/0005_custom_ticket_fields.sql`

#### Drop Static Priority Constraint
```sql
ALTER TABLE tickets DROP CONSTRAINT IF EXISTS tickets_priority_check;
```

#### Table `ticket_field_definitions`
| Column | Type | Constraints / Notes |
|---|---|---|
| `id` | `UUID` | `PRIMARY KEY` |
| `field_key` | `TEXT` | `NOT NULL`, snake_case regex `^[a-z][a-z0-9_]{0,63}$` |
| `label` | `TEXT` | `NOT NULL`, trimmed 1..=100 chars |
| `scope` | `TEXT` | `NOT NULL CHECK (scope IN ('global', 'incident', 'change_request', 'inquiry', 'problem', 'release', 'request'))` |
| `field_kind` | `TEXT` | `NOT NULL CHECK (field_kind IN ('text', 'textarea', 'select', 'multi_select', 'number', 'datetime', 'boolean'))` |
| `storage_kind` | `TEXT` | `NOT NULL DEFAULT 'detail' CHECK (storage_kind IN ('status', 'priority', 'detail'))` |
| `is_system` | `BOOLEAN` | `NOT NULL DEFAULT FALSE` |
| `is_required` | `BOOLEAN` | `NOT NULL DEFAULT FALSE` |
| `default_value` | `JSONB` | Nullable; JSON value matching `field_kind` |
| `placeholder` | `TEXT` | Nullable; optional UI hint (max 200 chars) |
| `display_order` | `INTEGER` | `NOT NULL DEFAULT 0` |
| `requester_visible` | `BOOLEAN` | `NOT NULL DEFAULT FALSE` |
| `is_active` | `BOOLEAN` | `NOT NULL DEFAULT TRUE` |
| `created_at` | `TIMESTAMPTZ` | `NOT NULL DEFAULT NOW()` |
| `updated_at` | `TIMESTAMPTZ` | `NOT NULL DEFAULT NOW()` |

Constraints & Indexes:
- `UNIQUE (scope, field_key)`
- `CHECK` constraint enforcing system storage mapping:
  - `(storage_kind = 'priority' AND scope = 'global' AND field_key = 'priority' AND field_kind = 'select' AND is_system = TRUE)`
  - `OR (storage_kind = 'status' AND scope <> 'global' AND field_key = 'status' AND field_kind = 'select' AND is_system = TRUE)`
  - `OR (storage_kind = 'detail')`
- `CREATE INDEX idx_ticket_field_definitions_scope_order ON ticket_field_definitions (scope, display_order ASC, id ASC);`
- `CREATE INDEX idx_ticket_field_definitions_active ON ticket_field_definitions (is_active);`

Additional service-layer key rules for `storage_kind = 'detail'`:
- Reject reserved ticket column keys: `id`, `ticket_key`, `ticket_type`, `title`, `description`, `status`, `priority`, `requester_id`, `requester_email`, `requester_name`, `assignee_id`, `details`, `version`, `is_archived`, `created_at`, `updated_at`, `closed_at`.
- Prevent ambiguous `details` keys across scopes: creating a `scope = 'global'` detail field fails with `409 Conflict` if any ticket type already defines that `field_key` (active or inactive); creating a per-type detail field fails with `409 Conflict` if a `global` detail field already defines that `field_key`.

#### Table `ticket_field_options`
| Column | Type | Constraints / Notes |
|---|---|---|
| `id` | `UUID` | `PRIMARY KEY` |
| `field_definition_id` | `UUID` | `NOT NULL REFERENCES ticket_field_definitions(id) ON DELETE CASCADE` |
| `option_key` | `TEXT` | `NOT NULL`, slug regex `^[a-z0-9][a-z0-9_-]{0,63}$` |
| `label` | `TEXT` | `NOT NULL`, trimmed 1..=100 chars |
| `description` | `TEXT` | Nullable; optional criteria/help text (max 500 chars), also consumed by Decision API |
| `display_order` | `INTEGER` | `NOT NULL DEFAULT 0` |
| `is_active` | `BOOLEAN` | `NOT NULL DEFAULT TRUE` |
| `is_closed` | `BOOLEAN` | `NOT NULL DEFAULT FALSE` (status fields only) |
| `is_initial` | `BOOLEAN` | `NOT NULL DEFAULT FALSE` (status fields only) |
| `is_reopen_target` | `BOOLEAN` | `NOT NULL DEFAULT FALSE` (status fields only) |
| `created_at` | `TIMESTAMPTZ` | `NOT NULL DEFAULT NOW()` |
| `updated_at` | `TIMESTAMPTZ` | `NOT NULL DEFAULT NOW()` |

Constraints & Indexes:
- `UNIQUE (field_definition_id, option_key)`
- `CHECK (NOT (is_closed AND is_initial))`
- `CHECK (NOT (is_closed AND is_reopen_target))`
- `CHECK (NOT (is_initial AND NOT is_active))`
- `CHECK (NOT (is_reopen_target AND NOT is_active))`
- `CREATE UNIQUE INDEX uq_ticket_field_options_initial ON ticket_field_options (field_definition_id) WHERE is_initial = TRUE;`
- `CREATE UNIQUE INDEX uq_ticket_field_options_reopen_target ON ticket_field_options (field_definition_id) WHERE is_reopen_target = TRUE;`
- `CREATE INDEX idx_ticket_field_options_field_order ON ticket_field_options (field_definition_id, display_order ASC, id ASC);`

#### Table `schema_audit_logs`
| Column | Type | Constraints / Notes |
|---|---|---|
| `id` | `UUID` | `PRIMARY KEY` |
| `actor_id` | `UUID` | `NOT NULL REFERENCES users(id)` |
| `entity_type` | `TEXT` | `NOT NULL CHECK (entity_type IN ('field_definition', 'field_option'))` |
| `entity_id` | `UUID` | `NOT NULL` (intentionally not FK-constrained so hard-deleted unused entities retain audit history) |
| `action` | `TEXT` | `NOT NULL` (`field_created`, `field_updated`, `field_reordered`, `field_deactivated`, `field_reactivated`, `field_deleted`, `option_created`, `option_updated`, `option_reordered`, `option_deactivated`, `option_reactivated`, `option_deleted`) |
| `diffs` | `JSONB` | `NOT NULL` |
| `request_id` | `TEXT` | Nullable |
| `created_at` | `TIMESTAMPTZ` | `NOT NULL DEFAULT NOW()` |

Indexes:
- `CREATE INDEX idx_schema_audit_logs_created ON schema_audit_logs (created_at DESC, id DESC);`
- `CREATE INDEX idx_schema_audit_logs_entity ON schema_audit_logs (entity_type, entity_id);`

#### Seeded Built-in Definitions
`0005_custom_ticket_fields.sql` seeds deterministic UUIDs for all existing built-in definitions so default behavior is unchanged out of the box:
1. **Priority (`storage_kind = 'priority'`, `scope = 'global'`, `is_system = TRUE`, `is_required = TRUE`, `requester_visible = TRUE`, `default_value = '"medium"'`)**:
   - Options in order: `urgent`, `high`, `medium`, `low` with the existing Decision API classification criteria stored in `description`.
2. **Statuses (`storage_kind = 'status'`, one per `ticket_type`, `is_system = TRUE`, `is_required = TRUE`)**:
   - `requester_visible = TRUE` for `inquiry` and `request`; `FALSE` for others.
   - All existing open and closed statuses per type in their current order, with exact `is_closed`, `is_initial` (`new` for incident/inquiry/problem/request, `draft` for change_request, `planned` for release), and `is_reopen_target` (`in_progress` for incident/inquiry/request, `investigating` for problem, `draft` for change_request, `planned` for release).
3. **Seeded `details` fields (`storage_kind = 'detail'`, `is_system = FALSE`)**:
   - Marked `is_system = FALSE` so administrators can customize, reorder, deactivate, or delete (when unused) built-in detail fields like `severity`, `channel`, or `impact`, fulfilling issue #20's requirement to edit/remove fields and options.
   - All 24 existing per-type fields with matching `field_key`, `label`, `field_kind` (`enum` -> `select`, `iso8601` -> `datetime`, `text` -> `text`, `textarea` -> `textarea`), `placeholder`, and `display_order`.
   - `requester_visible = TRUE` for `inquiry.category`, `inquiry.channel`, `request.request_category`, `request.target_system`, `request.requested_due_at`; `FALSE` for all non-portal ticket types (`incident`, `change_request`, `problem`, `release`). All seeded detail fields start with `default_value = NULL` so operator-created tickets preserve empty `{}` defaults; the portal-specific `"portal"` auto-default for `inquiry.channel` remains in `portal/routes.rs` when `channel` is omitted by a requester.
   - Seeded options for `incident.severity` (`sev1`..`sev4`), `change_request.change_type` (`standard`, `normal`, `emergency`), `change_request.risk_level` (`low`, `medium`, `high`), and `inquiry.channel` (`portal`, `email`, `chat`, `phone`) including their Decision API criteria in `description`.

### 4.2 PowerSync Replication (`0005_custom_ticket_fields.sql` & `infra/powersync/sync-rules.yaml`)
- Add `ticket_field_definitions` and `ticket_field_options` to the `powersync` publication inside the migration's idempotent `DO $$` block.
- Add both tables (both active and inactive rows, so historical tickets still resolve labels and `is_closed` metadata locally) to `operator_active` in `infra/powersync/sync-rules.yaml`:
  ```yaml
  - SELECT id, field_key, label, scope, field_kind, storage_kind, is_system,
           is_required, default_value, placeholder, display_order,
           requester_visible, is_active, created_at, updated_at
    FROM ticket_field_definitions
  - SELECT id, field_definition_id, option_key, label, description,
           display_order, is_active, is_closed, is_initial, is_reopen_target,
           created_at, updated_at
    FROM ticket_field_options
  ```
- `schema_audit_logs` is NOT synced via PowerSync; it is fetched on demand by admins via REST, matching `ticket_audit_logs`.

## 5. Backend Architecture (`crates/kinet-api`)

### 5.1 New Module `crates/kinet-api/src/schema/`
- `mod.rs`:
  - Core types: `FieldScope`, `FieldKind`, `StorageKind`, `FieldDefinitionRecord`, `FieldOptionRecord`, `FieldWithOptions`, `TicketSchemaSnapshot`.
  - `load_schema_snapshot(executor)`: loads `ticket_field_definitions` and `ticket_field_options` ordered by `display_order ASC, id ASC` (callable with either `&PgPool` or `&mut Transaction<'_, Postgres>`).
  - Pure lookup & validation methods on `TicketSchemaSnapshot`:
    - `default_priority(&self) -> Result<&str, ApiError>`
    - `default_initial_status(&self, ticket_type: TicketType) -> Result<&str, ApiError>`
    - `reopen_target_status(&self, ticket_type: TicketType) -> Result<&str, ApiError>`
    - `cancel_target_status(&self, ticket_type: TicketType) -> Result<&str, ApiError>` (prefers active closed `cancelled`, otherwise first active `is_closed = true` status)
    - `is_closed_status(&self, ticket_type: TicketType, status: &str) -> bool` (checks both active and inactive options so archived/legacy tickets retain closed semantics)
    - `is_initial_status(&self, ticket_type: TicketType, status: &str) -> bool`
    - `has_active_open_status(&self, ticket_type: TicketType, status: &str) -> bool`
    - `validate_priority(&self, priority: &str, existing: Option<&str>) -> Result<(), ApiError>`
    - `validate_status(&self, ticket_type: TicketType, status: &str, existing: Option<&str>) -> Result<(), ApiError>`
    - `normalize_and_validate_details_for_create(&self, ticket_type: TicketType, raw: &Map<String, Value>, requester_only: bool) -> Result<Map<String, Value>, ApiError>`
    - `validate_details_for_patch(&self, ticket_type: TicketType, existing: &Map<String, Value>, merged: &Map<String, Value>, touched_keys: &HashSet<String>) -> Result<(), ApiError>`
    - `validate_default_value(kind: FieldKind, value: &Value, active_option_keys: &[&str]) -> Result<(), ApiError>`
- `routes.rs`: Admin CRUD, reorder, deactivate/delete, schema read, portal schema read, and audit logs.

### 5.2 Dynamic Validation Semantics

#### Field Value Types
| `field_kind` | Accepted JSON value (when non-null) | Required check when `is_required = true` |
|---|---|---|
| `text` | `Value::String` (trimmed non-empty when required) | Must be present and non-empty string after trim |
| `textarea` | `Value::String` (trimmed non-empty when required) | Must be present and non-empty string after trim |
| `select` | `Value::String` matching an active `option_key` | Must be present and valid active `option_key` |
| `multi_select` | `Value::Array` of unique `Value::String` items, each matching an active `option_key` | Must be present and non-empty array |
| `number` | Finite `Value::Number` (`as_f64().is_some_and(f64::is_finite)`) | Must be present and finite number |
| `datetime` | `Value::String` matching `is_valid_iso8601` | Must be present and valid ISO-8601 string |
| `boolean` | `Value::Bool` | Must be present (`true` or `false`; non-null) |

#### Ticket Create (`sync/upload` `PUT`, `portal` `POST /tickets`)
1. `priority`: if omitted, resolves to `priority` field's active `default_value` (or first active priority option). Must be an active priority option.
2. `status`: if omitted, resolves to `default_initial_status(ticket_type)`. Must be an active status option for `ticket_type`.
3. `details`:
   - For every key present in the request: must belong to an **active** detail field whose scope is `global` or `ticket_type` (and `requester_visible = true` when called from `portal`).
   - For every active applicable detail field omitted (or `null`) in the request that has a non-null `default_value`: populate `default_value` (for `select`/`multi_select`, only if the default option(s) are still active). On `portal` creates, server-configured `default_value` also initializes internal (`requester_visible = false`) fields in storage, while portal HTTP responses strip non-`requester_visible` keys.
   - For every active applicable detail field with `is_required = true` (filtered to `requester_visible = true` for `portal`): verify a valid non-empty value is present.
   - *(Design call)* `sync/upload` `PUT` validates strictly against active schema definitions; if an offline client submits a `PUT` violating a newly changed schema, the server returns `400` and `KinetPowerSyncConnector` surfaces the validation error via `ConflictToast`, consistent with existing upload error handling.

#### Ticket Update (`sync/upload` `PATCH`) — Grandfathering Rules
To guarantee existing and archived tickets never break when options or fields are deactivated:
- `status`: if `merged.status == existing.status`, accept even if that option is now inactive. If changed, `merged.status` must be an active status option for `ticket_type`.
- `priority`: if `merged.priority == existing.priority`, accept even if inactive. If changed, `merged.priority` must be an active priority option.
- `details`:
  - Determine `touched_keys`: keys present in `patch.details` whose resolved value differs from `existing.details` (or keys explicitly sent as unknown).
  - Unknown keys (no field definition in `global` or `ticket_type`, active or inactive): reject if newly added or modified; tolerate untouched legacy keys if any exist.
  - Inactive field definitions: allow unchanged or cleared (`null`/removed); reject setting a new non-null value.
  - Active field definitions:
    - If untouched (`merged.get(key) == existing.get(key)`): allow unchanged even if the stored option was deactivated or if the field was recently marked `is_required = true` after the ticket was created.
    - If touched: validate against the field's `field_kind` and active options (for `multi_select`, each item must either be an active option OR already present in `existing.details[key]`, so removing one item from a multi-select containing a deactivated option succeeds). If `is_required = true` and the patch clears the value (`null`, empty string, or empty array), reject with `400 Bad Request`.

#### Portal Special Workflows & Visibility Boundary (`crates/kinet-api/src/portal/routes.rs`)
- *(Design call)* `requester_visible = FALSE` is a **server-enforced privacy boundary**: all portal ticket responses (`GET /api/v1/portal/tickets`, `GET /api/v1/portal/tickets/{id}`, `POST /api/v1/portal/tickets`, `POST /api/v1/portal/tickets/{id}/cancel`) filter `ticket.details` to include only keys belonging to detail field definitions with `requester_visible = TRUE` (active or inactive, so retired requester-visible fields remain readable on historical tickets while operator-only fields never leak to requesters).
- `GET /api/v1/portal/schema` returns both active and inactive options/fields within the portal-visible subset (`priority`, `inquiry`/`request` `status`, and `requester_visible = TRUE` detail fields for `global`, `inquiry`, and `request`) so `PortalTicketDetail` accurately evaluates `is_closed` and renders configured labels for retired options/fields while `PortalCreateTicket` renders only active choices.
- `create_ticket`: sets status to `schema.default_initial_status(ticket_type)`, default priority via `schema.default_priority()`, rejects submitted keys that are not active + `requester_visible = TRUE`, applies configured defaults, and auto-sets `details.channel = "portal"` for `inquiry` when `inquiry.channel` is active, has active option `"portal"`, and `channel` was not provided.
- `add_comment`: rejects when `schema.is_closed_status(ticket_type, &row.status)`. Auto-resumes `waiting_on_requester` -> `in_progress` only when `row.status == "waiting_on_requester"` and `schema.has_active_open_status(ticket_type, "in_progress")`.
- `cancel_ticket`: allowed only when `schema.is_initial_status(ticket_type, &row.status)`. Transitions to `schema.cancel_target_status(ticket_type)`.

#### Reopen (`crates/kinet-api/src/tickets/reopen.rs`) & Search (`crates/kinet-api/src/tickets/search.rs`)
- `reopen`: validates `schema.is_closed_status(ticket_type, &row.status)` and transitions to `schema.reopen_target_status(ticket_type)`.
- `search`: removes hardcoded `Priority::parse` restriction; accepts any trimmed priority key that exists in `ticket_field_options` for `priority` (active or inactive, so historical tickets with deactivated priorities remain searchable), returning `400` for unrecognized values.

#### Decision API Suggestions (`crates/kinet-api/src/tickets/suggestions.rs`)
- Change `TicketSuggestionsRequest.priority` from `Option<Priority>` to `Option<String>`.
- Load `TicketSchemaSnapshot` via `load_schema_snapshot(&state.pool)`.
- Build the `priority` `DecisionQuestion::Choice` from active `priority` options (skip if `< 2` active options).
- Build `detail__{field_key}` `DecisionQuestion::Choice` questions for every active `select` detail field in scope (`global` or `req.ticket_type`) that has `>= 2` active options (ordered by `display_order`, `id`).
- For each option's classification criteria string: use trimmed `option.description` when non-empty; otherwise fall back to `"Select '{option.label}' ({option.option_key}) for {field.label}."`.
- Suppress suggestions matching the ticket's current `priority` or current `details[field_key]`, and resolve choices strictly against the active option keys loaded from the schema.

### 5.3 REST API Endpoints & Contracts

All admin mutation endpoints require `AdminUser` (`403` for `operator`/`requester`) and execute inside a PostgreSQL transaction that records a `schema_audit_logs` row with optional `x-request-id`.

| Method & Path | Auth | Operation ID | Description |
|---|---|---|---|
| `GET /api/v1/schema` | `OperatorUser` | `schema_get` | Full schema (`fields` with nested `options`, active & inactive) |
| `GET /api/v1/portal/schema` | `RequesterUser` | `portal_get_schema` | Portal-safe schema (`priority`, `inquiry`/`request` `status`, and `requester_visible` detail fields for `global`/`inquiry`/`request`) |
| `POST /api/v1/schema/fields` | `AdminUser` | `schema_create_field` | Create a custom `detail` field (and optional initial `options` for `select`/`multi_select`) |
| `PATCH /api/v1/schema/fields/{id}` | `AdminUser` | `schema_update_field` | Update `label`, `is_required`, `default_value`, `placeholder`, `requester_visible`, `is_active`, `display_order` |
| `POST /api/v1/schema/fields/reorder` | `AdminUser` | `schema_reorder_fields` | Reorder fields within a `scope` (`{ scope, field_ids }`) |
| `DELETE /api/v1/schema/fields/{id}` | `AdminUser` | `schema_delete_field` | Hard-delete unused non-system field (`409` if referenced by any ticket; `400` if `is_system`) |
| `POST /api/v1/schema/fields/{id}/options` | `AdminUser` | `schema_create_option` | Add option to a `select`/`multi_select` field (`status`, `priority`, or detail) |
| `PATCH /api/v1/schema/options/{id}` | `AdminUser` | `schema_update_option` | Update option `label`, `description`, `is_active`, `display_order`, and status flags (`is_closed`, `is_initial`, `is_reopen_target`) |
| `POST /api/v1/schema/fields/{id}/options/reorder` | `AdminUser` | `schema_reorder_options` | Reorder options within a field (`{ option_ids }`) |
| `DELETE /api/v1/schema/options/{id}` | `AdminUser` | `schema_delete_option` | Hard-delete unused option (`409` if referenced by any ticket; `400` if invariant would break) |
| `GET /api/v1/schema/audit-logs` | `AdminUser` | `schema_list_audit_logs` | Paginated schema audit logs (`limit` 1..=100 default 50, `offset` >= 0) |

#### Transaction-Enforced Invariants & Concurrency Safety
- Every option/field mutation locks the parent `ticket_field_definitions` row (`SELECT ... FOR UPDATE`) before validating invariants or mutating rows, preventing concurrent races that could leave zero active closed statuses or duplicate `is_initial` flags.
- **Status workflow invariants** (checked on option create, update, deactivate, and delete):
  - Reject setting `is_closed`, `is_initial`, or `is_reopen_target` on non-`status` fields (`400`).
  - When setting `is_initial = true` on a status option: must be active and `is_closed = false`; atomically sets `is_initial = false` on the previous initial option for that field before updating/inserting.
  - When setting `is_reopen_target = true` on a status option: must be active and `is_closed = false`; atomically sets `is_reopen_target = false` on the previous reopen target for that field before updating/inserting.
  - Reject unsetting `is_initial = false` or `is_reopen_target = false` directly without designating a replacement (`400`).
  - *(Design call)* Reject changing `is_closed` (`409 Conflict`) if any existing or archived ticket currently has that `ticket_type` and `status`, preventing archived tickets from being stranded or open tickets from losing `closed_at` consistency (advising admins to add a new status and deactivate the old one instead).
  - Reject deactivating, deleting, or changing `is_closed` on an option if doing so would leave the ticket type with `0` active open statuses, `0` active closed statuses, no active `is_initial`, or no active `is_reopen_target` (`400`).
- **Priority invariants**:
  - Cannot deactivate or delete the `priority` field definition (`400`).
  - Cannot deactivate or delete the last active priority option (`400`).
  - If the option currently referenced by `field.default_value` is deactivated/deleted, automatically clear `default_value` (or for `priority`, update `default_value` to the first remaining active priority option) and record the change in the audit log diff.
- **Safe deletion usage checks** (checked across ALL tickets, including `is_archived = TRUE`):
  - Detail field delete: `SELECT EXISTS (SELECT 1 FROM tickets WHERE details ? $1 AND ($2 = 'global' OR ticket_type = $2))`. If `true`, return `409 Conflict` with `"Field '<key>' is used by existing tickets and cannot be deleted; deactivate it instead."`
  - Status option delete: `SELECT EXISTS (SELECT 1 FROM tickets WHERE ticket_type = $1 AND status = $2)`.
  - Priority option delete: `SELECT EXISTS (SELECT 1 FROM tickets WHERE priority = $1)`.
  - `select` detail option delete: `SELECT EXISTS (SELECT 1 FROM tickets WHERE ($1 = 'global' OR ticket_type = $1) AND details ->> $2 = $3)`.
  - `multi_select` detail option delete: `SELECT EXISTS (SELECT 1 FROM tickets WHERE ($1 = 'global' OR ticket_type = $1) AND jsonb_typeof(details -> $2) = 'array' AND (details -> $2) ? $3)`.
  - If any option usage check returns `true`, return `409 Conflict` with `"Option '<key>' is used by existing tickets and cannot be deleted; deactivate it instead."`
- **Field deactivation / `default_value` consistency**:
  - `POST /api/v1/schema/fields` validates `default_value` against `field_kind` and initial active options.
  - `PATCH /api/v1/schema/fields/{id}` rejects `is_active = false` when `is_system = true` (`400`).
  - `POST .../reorder` requires `field_ids` / `option_ids` to contain the exact set of existing IDs for that scope/field (no missing, duplicate, or foreign IDs) and updates `display_order = 0, 1, 2, ...` atomically.

### 5.4 OpenAPI & Generated TypeScript Client
- Register all schema routes and request/response DTOs in `crates/kinet-api/src/openapi.rs` under tag `"schema"`.
- Update `crates/kinet-api/src/openapi.rs` unit test expected paths list.
- Run `cargo run --bin export_openapi` to update `crates/kinet-api/openapi.json` and `npm run generate:api` in `web/` to update `web/src/generated/api/`.

## 6. Frontend Architecture (`web/`)

### 6.1 Shared Schema Layer (`web/src/shared/ticketSchema.ts` & `web/src/shared/types.ts`)
- Strictly **zero** PowerSync or WASM imports (safe for both `/ops/*` and `/portal/*`).
- Update `web/src/shared/types.ts`:
  - Widen `Priority` to `string` (keep `PRIORITIES = ['urgent', 'high', 'medium', 'low'] as const` as built-in seed constants).
  - Widen `TicketStatus` to `string` and `TicketDetails` to `Record<string, unknown>` (keeping `TicketDetailsByType` compatible for existing typed accessors while allowing arbitrary custom detail keys).
  - Add `FieldScope`, `FieldKind`, `StorageKind`, `TicketFieldOption`, `TicketFieldDefinition`, `TicketSchemaBundle`, `SchemaAuditLogRecord`.
- Create `web/src/shared/ticketSchema.ts`:
  - `DEFAULT_TICKET_SCHEMA`: complete static fallback matching the seeded database defaults (ensures 0ms initial render before first sync and preserves existing unit tests that do not seed schema tables).
  - Pure query/formatting helpers:
    - `getPriorityOptions(schema, { includeInactive?, includeCurrentKey? })`
    - `getStatusOptions(schema, ticketType, { includeInactive?, includeCurrentKey? })`
    - `getAllStatusOptions(schema, { includeInactive? })`
    - `getDefaultPriority(schema)`
    - `getInitialStatus(schema, ticketType)`
    - `getReopenTargetStatus(schema, ticketType)`
    - `isClosedStatusFromSchema(schema, ticketType, status)`
    - `isInitialStatusFromSchema(schema, ticketType, status)`
    - `getDetailFields(schema, ticketType, { requesterOnly?, includeInactive?, existingDetails? })` (returns global + ticket-type detail fields ordered by `scope === 'global' ? 0 : 1`, `display_order`, `id`; includes inactive fields only if `includeInactive` or if `existingDetails` has a non-null value for that key).
    - `formatPriorityLabel(schema, key)`, `formatStatusLabel(schema, ticketType, key)`, `formatDetailOptionLabel(field, key)` (appends `" (Inactive)"` when rendering a deactivated option inside an edit select; falls back to `formatSnakeLabel` for unknown keys).
    - `buildDynamicDetailsDraft(fields, existingDetails, { applyDefaults })`
    - `buildDynamicDetailsPayload(fields, draft, { mode: 'create' | 'update', existingDetails })` supporting all 7 `field_kind` types (`text`, `textarea`, `select`, `multi_select`, `number`, `datetime`, `boolean`) and client-side validation for required fields, numbers, and ISO-8601 timestamps.

### 6.2 Operator Workbench PowerSync Integration (`web/src/ops/`)
- Add `ticket_field_definitions` and `ticket_field_options` tables to `web/src/ops/sync/schema.ts`.
  - Note: PowerSync stores PostgreSQL `BOOLEAN` as SQLite `INTEGER` (`0`/`1`) and `JSONB` as SQLite `TEXT`; map them cleanly in `useTicketSchema()`.
- Add `useTicketSchema()` in `web/src/ops/sync/queries.ts`:
  - Queries both synced tables with `useQuery` ordered by `display_order ASC, id ASC`.
  - When `ticket_field_definitions` has rows, builds `TicketSchemaBundle` from SQLite; when empty (pre-first-sync or unit test without schema rows), returns `DEFAULT_TICKET_SCHEMA`.
- Provide `TicketSchemaContext` (`useOpsTicketSchema()`) in `OpsWorkspaceShell` (defaulting to `DEFAULT_TICKET_SCHEMA` when a component is rendered standalone in unit tests).
- Update optimistic mutations in `web/src/ops/sync/mutations.ts`:
  - `createTicketOptimistic` and `updateTicketOptimistic` accept optional `schema?: TicketSchemaBundle` (defaulting to `DEFAULT_TICKET_SCHEMA`) to resolve default initial status, default priority, and `isClosedStatusFromSchema` for `closed_at`.

### 6.3 Dynamic Rendering in Operator Workbench Components
- `TicketDetailsFields`:
  - Renders `fields` resolved from `useOpsTicketSchema()` (or optional `fields` prop) instead of static `TICKET_DETAIL_FIELDS`.
  - Supports all 7 `field_kind` inputs:
    - `text`: `<input type="text">`
    - `textarea`: `<textarea rows={3}>`
    - `select`: `<select>` listing active options + historical deactivated value (if currently set) + inline `SuggestionChip` when a Decision API suggestion exists for that field key.
    - `multi_select`: accessible checkbox group (`<fieldset>` with checkboxes for active options + any currently selected deactivated option).
    - `number`: `<input type="number" step="any">`
    - `datetime`: `<input type="text">` with ISO-8601 hint and validation
    - `boolean`: *(Design call)* tri-state `<select>` (`Not set` / `Yes` / `No`, mapping to omitted/`null`, `true`, and `false`) so unset optional booleans do not write spurious `false` values into `tickets.details` (keeping audit diffs clean and unused-field hard-delete accurate) while allowing users to explicitly store `false` and making `is_required = true` unambiguously require `Yes` or `No`.
  - Marks inactive historical fields with a read-only/inactive badge and allows clearing them without allowing new values.
  - Marks `is_required` fields with visual/accessible required indication.
- `CreateTicketModal`:
  - Uses dynamic initial status, dynamic active statuses, dynamic active priorities (and default priority), and dynamic detail fields with default values applied on open and ticket-type switch.
- `TicketDetail`:
  - Uses dynamic status options (preserving current deactivated status if present), dynamic priority options (preserving current deactivated priority if present), dynamic `isClosedStatusFromSchema` and `getReopenTargetStatus`, dynamic detail fields, and dynamic Decision API suggestion labels.
  - Updates `useTicketSuggestions` / `TicketDetail` so custom `priority` and custom `select` detail suggestions render formatted labels from the schema.
- `TicketList` & `ArchiveSearchView`:
  - Status and Priority filter dropdowns read from `useOpsTicketSchema()` (including inactive options in `ArchiveSearchView` so archived tickets with retired statuses/priorities can be filtered).
  - Row status/priority badges display configured labels from the schema.
- `OpsWorkspaceShell`:
  - Uses dynamic status lists when resetting status filter on sidebar ticket-type switch.

### 6.4 Admin Field & Option Customization Screen (`web/src/ops/components/FieldCustomizationView.tsx`)
- Navigation:
  - Add a **Ticket Fields** navigation item under the `Administration` section in `TicketSidebar` (admin-only, alongside `Users`) and a `CommandPalette` command (`Open Ticket Fields & Options`).
- Layout & Capabilities (reusing existing `styles.css` panel, toolbar, table, modal, badge, and form tokens):
  - **Header**: title ("Ticket Fields & Options"), view tabs (`Fields & Options`, `Audit Log`), and "Back to Tickets" button.
  - **Scope selector**: `Global` (shows `priority` + global custom detail fields) and the 6 ticket types (`Incident`, `Change Request`, `Inquiry`, `Problem`, `Release`, `Request`, each showing its `status` field + type-specific detail fields).
  - **Fields pane**:
    - "+ Add Custom Field" button opening a create form/modal (`field_key`, `label`, `field_kind`, `is_required`, `requester_visible`, `placeholder`, `default_value`, and initial options list when `select`/`multi_select`).
    - Ordered list of fields in the selected scope showing label, key, kind badge, `System` / `Required` / `Portal` / `Inactive` badges, Move Up / Move Down reorder buttons, Edit action, Deactivate / Reactivate toggle (hidden/disabled for `is_system`), and Delete button (non-system fields; displays server conflict message if in use).
  - **Options pane** (for the selected `select` / `multi_select` field, auto-selecting `priority` in Global or `status` in a ticket type):
    - "+ Add Option" inline form/modal (`option_key`, `label`, `description`, plus `is_closed` / `is_initial` / `is_reopen_target` checkboxes when editing a `status` field).
    - Ordered list of options showing label, key, description preview, workflow badges (`Initial`, `Reopen Target`, `Closed`, `Inactive`), Move Up / Move Down reorder buttons, Edit action, Deactivate / Reactivate toggle, and Delete button (displays clear feedback if blocked by ticket usage or workflow invariant).
  - **Audit Log tab**:
    - Paginated table fetched from `GET /api/v1/schema/audit-logs` showing timestamp, actor, entity type, action, and formatted diff summary.
  - **Immediate consistency**:
    - Fetches fresh data from `GET /api/v1/schema` on mount and after every admin mutation so the Admin UI reflects changes immediately even while PowerSync replicates asynchronously to local SQLite.

### 6.5 Requester Portal Dynamic Rendering (`web/src/portal/`)
- `PortalApp`: fetches `GET /api/v1/portal/schema` on mount (with `AbortController`, gracefully falling back to `DEFAULT_TICKET_SCHEMA` if unavailable) and passes `schema` down to `PortalCreateTicket`, `PortalTicketDetail`, and `PortalTicketList`.
- `PortalCreateTicket`:
  - Renders active priority options from `schema` (defaulting to `getDefaultPriority(schema)`).
  - Dynamically renders active `requester_visible` detail fields for `global` + selected portal `ticketType` (`inquiry` or `request`) across all 7 `field_kind` types, enforcing required fields and formatting typed JSON values on submit.
- `PortalTicketDetail`:
  - Renders only `requester_visible` detail fields (active or inactive, when non-null on the ticket) using configured labels and formatted values (booleans as `Yes`/`No`, arrays joined by label, timestamps formatted via `formatPortalDate`).
  - Uses `isClosedStatusFromSchema` to lock replies on closed tickets and `isInitialStatusFromSchema` to show the `Cancel Ticket` action.
- `PortalTicketList`:
  - Displays status and priority labels from `schema`.

## 7. Verification & Testing Strategy

- **Backend unit tests (`cargo test --lib`)**:
  - Validation of all 7 `field_kind` types, required enforcement, default application, PATCH grandfathering for deactivated fields/options, status workflow invariants, Decision API dynamic question generation, and OpenAPI path/schema snapshot verification.
- **Backend integration tests (`cargo test`)**:
  - New `crates/kinet-api/tests/schema_api.rs` covering:
    - Admin RBAC enforcement (`403` for operator/requester).
    - Full CRUD + reorder + deactivate/reactivate + delete for fields and options.
    - Safe deletion (`409` when referenced by active OR archived tickets; `200`/`204` when unused).
    - Status workflow invariant rejection (cannot remove last closed, last open, initial, or reopen target; atomic reassignment of `is_initial` and `is_reopen_target`).
    - `schema_audit_logs` recording and retrieval.
    - End-to-end dynamic validation on `sync/upload` (`PUT` + `PATCH` grandfathering), `reopen` with custom reopen target, `portal` create/comment/cancel with custom fields & statuses, `search` with custom/deactivated priority, and `suggestions` with custom priorities & custom `select` fields.
- **Frontend tests (`web/` — `npm run build && npm test -- --run`)**:
  - Unit tests for `web/src/shared/ticketSchema.ts` covering all 7 field kinds, defaults, required validation, and historical deactivated values.
  - Component tests for `FieldCustomizationView` (scope switching, add/edit/reorder/deactivate/delete field & option, audit log tab, error handling).
  - Updated `operator-ui.test.tsx`, `workbench.test.tsx`, `ticket-suggestions.test.tsx`, and `portal-ui.test.tsx` verifying dynamic rendering of custom fields and options in both workspaces.
  - `bundle-isolation.test.ts` verifying `PortalApp` and entry chunks remain completely free of `OpsApp`, `@powersync`, and `wa-sqlite`.
- **Static checks**:
  - `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `npx tsc --noEmit`, `npm run build`.

## 8. Left to the Builder

- Exact deterministic UUID literals chosen for seeded definitions/options in `0005_custom_ticket_fields.sql`.
- Exact CSS class names and layout polish inside `web/src/styles.css` (reusing existing tokens and component patterns).
- Internal helper decomposition within `crates/kinet-api/src/schema/` and `web/src/ops/components/FieldCustomizationView.tsx`.
