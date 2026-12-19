# Ticket Change History API, ID Resolution, and Viewing UI Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add `a2flow`-style paginated/filtered/sorted ticket audit log queries, `{ meta, data, error }` envelopes, batch user/ticket name-resolution endpoints, an upgraded readable **Audit History** UI across active and archived tickets, full tests, regenerated OpenAPI/TS bindings, and updated bilingual docs for Issue #22 (Items 1, 3, and 4).

**Architecture:** Introduce a per-request `RequestContext` middleware and `ApiResponse<T>` (`{ meta, data, error }` in `snake_case`) plus a reusable `RawQuery`-based list query parser (`limit`, `offset`, `s`, repeatable `q=field:op:value`, repeatable `field`) in `crates/kinet-api`. Apply them to `GET /api/v1/tickets/{id}/audit-logs` alongside two operator-accessible batch lookup endpoints (`POST /api/v1/users/resolve-names`, `POST /api/v1/tickets/resolve-names`), then extract an accessible `TicketAuditHistory` component in `web/src/ops/` backed by a `useResolvedNames` hook and schema-aware diff formatters.

**Tech Stack:** Rust (`Axum 0.8`, `SQLx 0.8`, `utoipa 5`, PostgreSQL 17), React 19, TypeScript, Tailwind CSS v4, shadcn/ui, Vitest, `@hey-api/openapi-ts`, Docusaurus (`en` & `ja`).

**Spec:** [2026-12-19-ticket-audit-history-design.md](../specs/2026-12-19-ticket-audit-history-design.md)

## Global Constraints

- Wire format uses `snake_case` everywhere (`meta: { request_id, received_at, responded_at }`, `data`, `error`).
- Apply `{ meta, data, error }` envelope ONLY to `GET /api/v1/tickets/{id}/audit-logs`, `POST /api/v1/users/resolve-names`, and `POST /api/v1/tickets/resolve-names` (do not alter existing unrelated endpoints).
- Automated archival audit entries (`archive_job.rs`) and `ticket_audit_logs.actor_id` schema changes are out of scope.
- All three endpoints require `OperatorUser` (operators and admins); requesters receive HTTP `403`.
- Opening a ticket must stay 0ms local-first (fetch audit logs strictly on demand when the **Audit History** tab is active).
- Never import `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite` into `web/src/shared/`, `web/src/portal/`, `web/src/auth/`, or `web/src/components/ui/`; `web/src/ops/__tests__/bundle-isolation.test.ts` must pass after `npm run build`.
- All documentation, code comments, and commit messages in English (except `website/i18n/ja/`); maintain `///` Rust doc comments and `/** ... */` JSDoc on every added/modified public/exported symbol.
- Keep `crates/kinet-api/openapi.json` and `web/src/generated/api/` regenerated and in sync; never hand-edit generated files.

## Review Focus

1. **Repeated query parameters & encoded colons in `q`:** `?q=created_at:gte:2026-12-01T10%3A00%3A00Z&q=action:in:created,status_changed&field=status&field=details.severity` must decode percent-encoding cleanly and split `field:op:value` on the first two colons only (`splitn(3, ':')`) so ISO-8601 timestamps containing `:` parse intact.
2. **Stale in-flight responses when switching tickets or changing filters:** Rapidly changing Action/Field filters, switching sort order, or switching tickets in `TicketDetail` / `ArchiveSearchView` must abort previous audit fetches and ignore out-of-order responses so old entries never append to the new list.
3. **Resolving deactivated users & archived linked tickets + silent omission of deleted/missing IDs:** `POST /api/v1/users/resolve-names` must resolve `is_active = FALSE` users, `POST /api/v1/tickets/resolve-names` must resolve `is_archived = TRUE` tickets, both must silently omit unknown UUIDs without erroring, and the UI must fall back to the raw UUID when an ID is unresolved or the batch call fails.
4. **Route precedence for `/api/v1/tickets/resolve-names`:** The literal route `/api/v1/tickets/resolve-names` must be registered alongside `/api/v1/tickets/search` so Axum does not confuse it with `/api/v1/tickets/{id}`, and `POST` must not conflict with `GET /api/v1/tickets/{id}`.
5. **Non-existent or hidden column names in `q` / `s` and `> 1000` IDs in `resolve-names`:** Passing `q=ticket_id:eq:...` (not exposed for arbitrary cross-ticket probing) or `q=unknown:eq:x` or `s=nonexistent` or `ids.len() > 1000` must deterministically return HTTP `400` in the `{ meta, data: null, error }` envelope.

---

### Task 1: Request Context Middleware and `{ meta, data, error }` Response Envelope

**Files:**
- Create: `crates/kinet-api/src/response.rs`
- Modify: `crates/kinet-api/src/lib.rs:1-75`

**Interfaces:**
- Produces in `crate::response`:
  - `pub struct RequestContext { pub request_id: String, pub received_at: DateTime<Utc> }`
  - `pub async fn request_context_middleware(req: Request<Body>, next: Next) -> Response`
  - `pub struct ApiMeta { pub request_id: String, pub received_at: DateTime<Utc>, pub responded_at: DateTime<Utc> }`
  - `pub struct ApiEnvelopeError { pub code: String, pub message: String, pub details: Option<serde_json::Value> }`
  - `pub struct ApiResponse<T> { pub meta: ApiMeta, pub data: Option<T>, pub error: Option<ApiEnvelopeError> }`
  - `pub fn enveloped_ok<T: Serialize>(ctx: &RequestContext, status: StatusCode, data: T) -> Response`
  - `pub fn enveloped_result<T: Serialize>(ctx: &RequestContext, status: StatusCode, result: Result<T, ApiError>) -> Response`

- [ ] **Step 1: Write unit tests in `crates/kinet-api/src/response.rs`**

Add `#[cfg(test)] mod tests` asserting:
- `enveloped_ok` returns HTTP 200 with JSON keys `meta.request_id`, `meta.received_at`, `meta.responded_at` (`received_at <= responded_at`), `data` equal to payload, and `error: null`.
- `enveloped_result` with `Err(ApiError::Validation("bad query".into()))` returns HTTP 400 with `data: null`, `error.code == "validation_error"`, `error.message == "bad query"`, and populated `meta`.
- `enveloped_result` with `Err(ApiError::NotFound)` returns HTTP 404 with `error.code == "not_found"`.
- `request_context_middleware` echoes a valid inbound `x-request-id` header onto the response `x-request-id` header and populates `RequestContext` in extensions, and generates a valid UUIDv4 when no header is supplied.

- [ ] **Step 2: Run unit test to verify it fails before implementation**

Run: `cd crates/kinet-api && cargo test --lib response`
Expected: FAIL (module/functions not yet implemented).

- [ ] **Step 3: Implement `crates/kinet-api/src/response.rs` and wire middleware in `crates/kinet-api/src/lib.rs`**

Implement `RequestContext`, `request_context_middleware` (reusing a trimmed non-empty ASCII `x-request-id` up to 128 chars or issuing `Uuid::new_v4().to_string()`), `ApiMeta`, `ApiEnvelopeError`, `ApiResponse<T>` (with `#[derive(ToSchema)]`), `enveloped_ok`, and `enveloped_result` (mapping every `ApiError` variant to its status code and `code`/`message`/`details`). Expose `pub mod response;` in `crates/kinet-api/src/lib.rs` and add `.layer(axum::middleware::from_fn(response::request_context_middleware))` inside `build_router`.

- [ ] **Step 4: Run unit tests and clippy**

Run: `cd crates/kinet-api && cargo test --lib response && cargo clippy --all-targets -- -D warnings`
Expected: PASS with zero warnings.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/response.rs crates/kinet-api/src/lib.rs
git commit -m "feat(api): add request context middleware and meta/data/error response envelope"
```

---

### Task 2: Reusable Collection List Query Parser (`limit`, `offset`, `s`, `q`, `field`)

**Files:**
- Create: `crates/kinet-api/src/query.rs`
- Modify: `crates/kinet-api/src/lib.rs:1-20`

**Interfaces:**
- Produces in `crate::query`:
  - `pub const DEFAULT_LIST_LIMIT: i64 = 20;`
  - `pub const MAX_LIST_LIMIT: i64 = 1000;`
  - `pub const MAX_FIELD_FILTERS: usize = 20;`
  - `pub enum FilterOp { Eq, Ne, Lt, Lte, Gt, Gte, Like, In }`
  - `pub struct FilterSpec { pub field: String, pub op: FilterOp, pub value: String }`
  - `pub struct SortSpec { pub field: String, pub descending: bool }`
  - `pub struct ListQuery { pub limit: i64, pub offset: i64, pub sort: Vec<SortSpec>, pub filters: Vec<FilterSpec>, pub fields: Vec<String> }`
  - `pub fn parse_list_query(raw_query: Option<&str>) -> Result<ListQuery, ApiError>`

- [ ] **Step 1: Write unit tests in `crates/kinet-api/src/query.rs`**

Add `#[cfg(test)] mod tests` verifying:
- `parse_list_query(None)` returns `limit = 20`, `offset = 0`, empty `sort`/`filters`/`fields`.
- Valid `limit=50&offset=10&s=-created_at,action` parses `SortSpec { field: "created_at", descending: true }` and `SortSpec { field: "action", descending: false }`.
- Repeated `q` with percent-encoded ISO-8601 timestamp (`q=created_at:gte:2026-12-01T10%3A00%3A00Z&q=action:in:created,status_changed`) preserves colons inside `value` (`"2026-12-01T10:00:00Z"`) and parses both specs.
- Repeated `field` (`field=status&field=details.severity&field=status`) deduplicates while preserving order.
- Validation errors (`Err(ApiError::Validation(_))`): `limit=0`, `limit=1001`, `limit=abc`, `offset=-1`, malformed `q=action:eq`, unknown operator `q=action:regex:foo`, empty `q` field name, more than `MAX_FIELD_FILTERS` distinct `field` params, malformed percent-encoding `%ZZ`.

- [ ] **Step 2: Run unit tests to verify they fail**

Run: `cd crates/kinet-api && cargo test --lib query`
Expected: FAIL.

- [ ] **Step 3: Implement `crates/kinet-api/src/query.rs` and export `pub mod query;` in `src/lib.rs`**

Implement form-urlencoded key/value splitting (`+` → space, `%XX` → UTF-8 bytes) without adding external crate dependencies, plus strict parsing for `limit`, `offset`, `s`, repeatable `q` (`splitn(3, ':')`), and repeatable `field` (deduplicated, capped at `MAX_FIELD_FILTERS`). Reject unknown top-level query keys? Ignore unrecognized keys only if standard, or better: reject unknown query keys with `ApiError::Validation` so typos fail loudly.

- [ ] **Step 4: Run unit tests and clippy**

Run: `cd crates/kinet-api && cargo test --lib query && cargo clippy --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/query.rs crates/kinet-api/src/lib.rs
git commit -m "feat(api): add a2flow-style collection list query parser"
```

---

### Task 3: Upgrade `GET /api/v1/tickets/{id}/audit-logs` with List Query & Envelope

**Files:**
- Modify: `crates/kinet-api/src/tickets/search.rs:90-115,255-310`
- Modify: `crates/kinet-api/src/openapi.rs`
- Test: `crates/kinet-api/tests/archive_search_test.rs`

**Interfaces:**
- Consumes: `crate::response::{RequestContext, ApiResponse, ApiMeta, ApiEnvelopeError, enveloped_result}`, `crate::query::{parse_list_query, FilterOp, ListQuery}`.
- Produces:
  - `pub struct TicketAuditLogsQuery` (`#[derive(IntoParams)]` documenting `limit`, `offset`, `s`, `q`, `field`)
  - `pub struct AuditLogsEnvelope` (or `utoipa` schema alias `AuditLogsResponse = ApiResponse<Vec<AuditLogItem>>`)
  - Updated `pub async fn get_ticket_audit_logs(...) -> Response` returning `{ meta, data: Vec<AuditLogItem>, error: null }` (and enveloped errors on 400/404).

- [ ] **Step 1: Update & add integration tests in `crates/kinet-api/tests/archive_search_test.rs`**

Update existing `/audit-logs` assertions from `audit_body["items"]` to `audit_body["data"]` and assert `audit_body["meta"]["request_id"]`, `received_at`, `responded_at`, `error == null`, and `x-request-id` header.
Add a new integration test `ticket_audit_logs_supports_pagination_sort_filter_and_envelope` verifying:
- `limit=2&offset=0` and `limit=2&offset=2` paginate deterministically in default `-created_at` order.
- `s=created_at` reverses to oldest-first; `s=-action,created_at` sorts multi-column.
- `q=action:eq:status_changed`, `q=action:in:created,reopened`, `q=actor_display_name:like:...`, `q=created_at:gte:...` (with encoded `:`) filter accurately.
- `field=status` and repeated `field=status&field=is_archived` filter via JSONB key existence (`diffs ? $n`, conjunctive).
- Unknown field (`q=ticket_id:eq:...`, `s=unknown_col`), unknown operator (`q=action:contains:x`), invalid timestamp (`q=created_at:gte:not-a-date`), and invalid `limit=0` all return HTTP `400` with `{ meta, data: null, error: { code: "validation_error", message } }`.
- Missing ticket returns HTTP `404` with `{ meta, data: null, error: { code: "not_found", message } }`.
- Works for archived tickets; requester gets HTTP `403`.

- [ ] **Step 2: Run integration test to verify failure**

Run: `cd crates/kinet-api && cargo test --test archive_search_test ticket_audit_logs_supports_pagination_sort_filter_and_envelope`
Expected: FAIL.

- [ ] **Step 3: Implement query filtering, sorting, pagination, and envelope in `crates/kinet-api/src/tickets/search.rs`**

Map allowed readable columns strictly (`id` -> UUID, `actor_id` -> UUID, `actor_display_name` -> TEXT, `action` -> TEXT, `request_id` -> nullable TEXT, `created_at` -> `DateTime<Utc>`), accepting both `snake_case` and `camelCase` field aliases (`actorId`, `actorDisplayName`, `requestId`, `createdAt`). Apply `QueryBuilder` `WHERE` clauses (`eq`, `ne`, `lt`, `lte`, `gt`, `gte`, `like` with `escape_ilike_pattern` + `ESCAPE '\'`, `in` with comma-separated typed values) and `AND a.diffs ? <field>` for each `field` filter, `ORDER BY` (default `a.created_at DESC, a.id DESC`; always append `, a.id DESC` tie-breaker), `LIMIT` and `OFFSET`. Return via `enveloped_result(&ctx, StatusCode::OK, result)`.

- [ ] **Step 4: Run backend tests**

Run: `cd crates/kinet-api && cargo test --test archive_search_test`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/tickets/search.rs crates/kinet-api/tests/archive_search_test.rs
git commit -m "feat(api): add pagination, sorting, filtering, and envelope to ticket audit logs"
```

---

### Task 4: Batch Name-Resolution Endpoints (`POST /api/v1/users/resolve-names` and `POST /api/v1/tickets/resolve-names`)

**Files:**
- Modify: `crates/kinet-api/src/users/routes.rs:1-40` (and append handler + types)
- Modify: `crates/kinet-api/src/tickets/search.rs` (add handler + types)
- Modify: `crates/kinet-api/src/tickets/mod.rs:74-88`
- Modify: `crates/kinet-api/src/openapi.rs`
- Test: `crates/kinet-api/tests/archive_search_test.rs`

**Interfaces:**
- Produces:
  - `pub const MAX_RESOLVE_NAME_IDS: usize = 1000;`
  - `POST /api/v1/users/resolve-names` (`OperatorUser`): request `ResolveIdsRequest { ids: Vec<Uuid> }` -> `ApiResponse<Vec<ResolvedUserName>>` where `ResolvedUserName { id: Uuid, display_name: String }`.
  - `POST /api/v1/tickets/resolve-names` (`OperatorUser`): request `ResolveIdsRequest { ids: Vec<Uuid> }` -> `ApiResponse<Vec<ResolvedTicketName>>` where `ResolvedTicketName { id: Uuid, ticket_key: String, title: String }`.

- [ ] **Step 1: Write failing integration tests in `crates/kinet-api/tests/archive_search_test.rs`**

Add `resolve_user_and_ticket_names_batch_endpoints` verifying:
- `POST /api/v1/users/resolve-names` as operator resolves active users, deactivated (`is_active = FALSE`) users, deduplicates duplicate IDs, silently omits unknown UUIDs, handles empty `ids: []` returning `data: []`, rejects `1001` IDs with HTTP `400` envelope, and returns `403` for a requester.
- `POST /api/v1/tickets/resolve-names` as operator resolves active tickets and archived (`is_archived = TRUE`) tickets with `ticket_key` and `title`, deduplicates IDs, silently omits unknown UUIDs, handles `ids: []`, rejects `1001` IDs with HTTP `400` envelope, and returns `403` for a requester.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd crates/kinet-api && cargo test --test archive_search_test resolve_user_and_ticket_names_batch_endpoints`
Expected: FAIL (404).

- [ ] **Step 3: Implement both endpoints and register routes + OpenAPI**

- In `crates/kinet-api/src/users/routes.rs`: add `.route("/api/v1/users/resolve-names", post(resolve_user_names))` (gated by `OperatorUser`, NOT `AdminUser`!) querying `SELECT id, display_name FROM users WHERE id = ANY($1)`.
- In `crates/kinet-api/src/tickets/search.rs` & `src/tickets/mod.rs`: add `.route("/api/v1/tickets/resolve-names", post(search::resolve_ticket_names))` before `/{id}` querying `SELECT id, ticket_key, title FROM tickets WHERE id = ANY($1)`.
- Register both paths and all new response/request/envelope schemas (`ApiMeta`, `ApiEnvelopeError`, `ResolveIdsRequest`, `ResolvedUserName`, `ResolvedTicketName`, concrete `utoipa` response envelope schemas) in `crates/kinet-api/src/openapi.rs` and update `expected_paths` in `openapi.rs` tests.

- [ ] **Step 4: Run backend tests, fmt, and clippy**

Run: `cd crates/kinet-api && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`
Expected: All unit & integration tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/users/routes.rs crates/kinet-api/src/tickets/search.rs crates/kinet-api/src/tickets/mod.rs crates/kinet-api/src/openapi.rs crates/kinet-api/tests/archive_search_test.rs
git commit -m "feat(api): add batch user and ticket name resolution endpoints"
```

---

### Task 5: Regenerate OpenAPI Spec and Generated TypeScript API Bindings

**Files:**
- Modify: `crates/kinet-api/openapi.json` (generated)
- Modify: `web/src/generated/api/*` (generated)

**Interfaces:**
- Produces updated OpenAPI 3.1 contract and `@hey-api/openapi-ts` generated types/SDK.

- [ ] **Step 1: Export OpenAPI JSON from `crates/kinet-api`**

Run: `cd crates/kinet-api && cargo run --bin export_openapi -- --output openapi.json`
Expected: Writes updated `crates/kinet-api/openapi.json` containing `/api/v1/users/resolve-names`, `/api/v1/tickets/resolve-names`, and updated `/api/v1/tickets/{id}/audit-logs`.

- [ ] **Step 2: Regenerate TypeScript API bindings in `web/`**

Run: `cd web && npm run generate:api`
Expected: Regenerates `web/src/generated/api/` cleanly without errors.

- [ ] **Step 3: Verify TypeScript compilation**

Run: `cd web && npx tsc --noEmit`
Expected: Exit code 0.

- [ ] **Step 4: Commit**

```bash
git add crates/kinet-api/openapi.json web/src/generated/api
git commit -m "chore(api): regenerate OpenAPI spec and TypeScript API bindings"
```

---

### Task 6: Frontend Envelope Error Parsing, `useResolvedNames` Hook, and Audit Diff Formatters

**Files:**
- Modify: `web/src/shared/api.ts:111-131`
- Modify: `web/src/shared/types.ts:235-252`
- Create: `web/src/ops/hooks/useResolvedNames.ts`
- Create: `web/src/ops/auditHistoryMeta.ts`
- Test: `web/src/ops/__tests__/audit-history-meta.test.ts`

**Interfaces:**
- Produces in `web/src/shared/types.ts`:
  - `export interface ApiMeta { request_id: string; received_at: string; responded_at: string; }`
  - `export interface ApiEnvelopeError { code: string; message: string; details?: unknown; }`
  - `export interface ApiEnvelope<T> { meta: ApiMeta; data: T | null; error: ApiEnvelopeError | null; }`
  - `export interface ResolvedUserName { id: string; display_name: string; }`
  - `export interface ResolvedTicketName { id: string; ticket_key: string; title: string; }`
- Produces in `web/src/ops/hooks/useResolvedNames.ts`:
  - `export async function resolveUserNames(ids: Iterable<string>, signal?: AbortSignal): Promise<Map<string, string>>`
  - `export async function resolveTicketNames(ids: Iterable<string>, signal?: AbortSignal): Promise<Map<string, ResolvedTicketName>>`
  - `export function useResolvedUserNames(ids: Iterable<string | null | undefined>, knownUsersById?: Map<string, UserRecord>): Map<string, string>`
  - `export function useResolvedTicketNames(ids: Iterable<string | null | undefined>, knownTicketsById?: Map<string, TicketRecord>): Map<string, ResolvedTicketName>`
- Produces in `web/src/ops/auditHistoryMeta.ts`:
  - `export const AUDIT_ACTION_OPTIONS: readonly { value: string; label: string }[]`
  - `export function buildAuditLogsPath(ticketId: string, params: { limit: number; offset: number; sort?: string; action?: string; field?: string }): string`
  - `export function formatAuditActionLabel(action: string): string`
  - `export function formatAuditFieldLabel(field: string, ticketType: TicketType, schema: TicketSchemaSnapshot): string`
  - `export function formatAuditDiffValue(field: string, value: unknown, ctx: AuditDiffFormatContext): string`
  - `export function extractAuditReferenceIds(entries: readonly TicketAuditLogRecord[]): { userIds: string[]; ticketIds: string[] }`

- [ ] **Step 1: Write unit tests in `web/src/ops/__tests__/audit-history-meta.test.ts`**

Test:
- `buildAuditLogsPath` encodes `ticketId`, sets `limit`, `offset`, `s`, `q=action:eq:...`, and `field=...`.
- `formatAuditActionLabel` maps known actions (`created`, `updated`, `status_changed`, `reopened`, `comment_added`, `comment_edited`, `link_added`, `link_removed`) and falls back to `formatSnakeLabel`.
- `formatAuditFieldLabel` resolves core fields (`assignee_id` → `Assignee`, `target_ticket_id` → `Target Ticket`, `is_archived` → `Archived`) and `details.<key>` via `TicketSchemaSnapshot` (including custom fields).
- `formatAuditDiffValue` formats `assignee_id` / `requester_id` using resolved user names (falling back to raw UUID), `target_ticket_id` using `KEY — Title`, `status` / `priority` using schema labels, `link_type` / `visibility` / `ticket_type`, booleans, `null` → `—`, and objects as JSON.
- `extractAuditReferenceIds` extracts deduplicated user UUIDs (`assignee_id`, `requester_id`) and ticket UUIDs (`target_ticket_id`) from `before`/`after` diffs.
- `apiFetch` parses both legacy `{ error: "validation_error", message }` and `{ meta, data: null, error: { code: "validation_error", message } }` into `ApiClientError`.

- [ ] **Step 2: Run test to verify failure**

Run: `cd web && npm test -- --run src/ops/__tests__/audit-history-meta.test.ts`
Expected: FAIL.

- [ ] **Step 3: Implement `api.ts` error parsing update, `types.ts` additions, `useResolvedNames.ts`, and `auditHistoryMeta.ts`**

Ensure `useResolvedNames.ts` keys its effect on the sorted, deduplicated list of IDs not already present in local `knownUsersById` / `knownTicketsById` or the cache, aborts on unmount/change, and swallows errors so callers keep falling back to raw UUIDs.

- [ ] **Step 4: Run unit tests**

Run: `cd web && npm test -- --run src/ops/__tests__/audit-history-meta.test.ts`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/shared/api.ts web/src/shared/types.ts web/src/ops/hooks/useResolvedNames.ts web/src/ops/auditHistoryMeta.ts web/src/ops/__tests__/audit-history-meta.test.ts
git commit -m "feat(web): add audit history envelope helpers, name resolution hooks, and diff formatters"
```

---

### Task 7: `TicketAuditHistory` Component, `TicketDetail` Integration, and UI Tests

**Files:**
- Create: `web/src/ops/components/TicketAuditHistory.tsx`
- Modify: `web/src/ops/components/TicketDetail.tsx:225-232,295-305,413-448,1734-1824`
- Test: `web/src/ops/__tests__/operator-ui.test.tsx`

**Interfaces:**
- Consumes: `web/src/ops/hooks/useResolvedNames.ts`, `web/src/ops/auditHistoryMeta.ts`, `web/src/shared/api.ts`, `web/src/shared/types.ts`, `web/src/components/ui/*`, `web/src/shared/DesignPrimitives.tsx`.
- Produces: `export function TicketAuditHistory(props: TicketAuditHistoryProps)` rendered inside `TicketDetail`'s `auditPanelId` tabpanel.

- [ ] **Step 1: Update existing audit tests and add new component tests in `web/src/ops/__tests__/operator-ui.test.tsx`**

Update existing `/audit-logs` mocks in `operator-ui.test.tsx` to return `{ meta, data: [...], error: null }` and match query-string URLs (`url.startsWith(...)`).
Add tests verifying:
- Filter toolbar controls (`Action` select -> `q=action:eq:...`, `Field` input -> `field=...`, `Order` select -> `s=created_at`, `Refresh` button refetches, `Reset` clears active filters).
- Incremental pagination: when page 1 returns 20 items (`limit=20`), **Load more** appears; clicking it fetches `offset=20` and appends page 2; when page 2 returns `< 20` items, **Load more** disappears.
- Human-readable rendering: formatted action badges (`Status Changed`, `Link Added`), schema field labels (`Severity`), resolved `assignee_id` user name via `POST /api/v1/users/resolve-names`, resolved `target_ticket_id` (`INC-42 — Title`) via `POST /api/v1/tickets/resolve-names`, and raw UUID fallback when resolution fails or omits an ID.
- `ArchiveSearchView`: clicking an archived ticket row, switching to the **Audit History** tab, fetching `/api/v1/tickets/{archivedId}/audit-logs?...`, and displaying resolved history entries cleanly in read-only mode.
- Aborting stale requests when filters or selected `ticket.id` change so old results never leak into the active list.

- [ ] **Step 2: Run frontend tests to verify failure**

Run: `cd web && npm test -- --run src/ops/__tests__/operator-ui.test.tsx`
Expected: FAIL.

- [ ] **Step 3: Implement `web/src/ops/components/TicketAuditHistory.tsx` and wire it into `web/src/ops/components/TicketDetail.tsx`**

Build `TicketAuditHistory` with:
- Explicit `<Label htmlFor>` associations for Action, Field, and Order controls (`[@media(pointer:coarse)]:h-[var(--control-height)]` touch targets).
- `<ol role="list">` chronological entries (preserving Safari list semantics alongside flex layout), decorative icons with `aria-hidden="true"`, non-toggle action buttons without `aria-pressed`.
- Delayed 200ms `useDelayedPending` Skeleton (`role="status"`, never `<progress>`), error `Alert` with Retry, empty state distinguishing unfiltered vs. filtered empty results.
- Clickable resolved peer ticket key button when `onSelectTicket` is supplied (and plain formatted label when read-only without `onSelectTicket`).
- Remove duplicate inline audit-log fetch/render state from `TicketDetail.tsx` and pass `ticket`, `active={activeTab === 'audit'}`, `usersById`, `activeTickets`, `onSelectTicket` to `TicketAuditHistory`.

- [ ] **Step 4: Build and run full frontend test suite (including bundle isolation)**

Run: `cd web && npm run build && npm test -- --run`
Expected: Build succeeds and all tests (including `bundle-isolation.test.ts`) PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/ops/components/TicketAuditHistory.tsx web/src/ops/components/TicketDetail.tsx web/src/ops/__tests__/operator-ui.test.tsx
git commit -m "feat(web): upgrade TicketAuditHistory with filtering, pagination, and resolved diffs"
```

---

### Task 8: Update Bilingual User/Operator Manual (`en` & `ja`) and Run Full Verification

**Files:**
- Modify: `website/docs/guides/tickets.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/tickets.md`
- Modify: `website/docs/guides/archive-search.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/archive-search.md`

**Interfaces:**
- User-facing documentation describing the Audit History toolbar (action filter, field filter, sort order, refresh, load more), readable resolved diffs (user names, linked ticket keys, dynamic field labels), and inspecting audit history on archived tickets.

- [ ] **Step 1: Update English and Japanese manual pages in lockstep**

Update `## Inspecting audit history` in `website/docs/guides/tickets.md` and `## 監査履歴を確認する {#inspecting-audit-history}` in `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/tickets.md`, plus mention inspecting audit history in the preview pane of `archive-search.md` (both `en` and `ja`). Keep all internal implementation details (Rust module names, internal columns) out of the user manual.

- [ ] **Step 2: Build the bilingual Docusaurus manual**

Run: `cd website && npm run build`
Expected: Both `en` and `ja` locales build cleanly with zero broken links.

- [ ] **Step 3: Run full backend and frontend verification checks**

Run:
- `cd crates/kinet-api && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`
- `cd web && npm run build && npm test -- --run`
Expected: Every check and test suite passes.

- [ ] **Step 4: Commit**

```bash
git add website/docs/guides/tickets.md website/i18n/ja/docusaurus-plugin-content-docs/current/guides/tickets.md website/docs/guides/archive-search.md website/i18n/ja/docusaurus-plugin-content-docs/current/guides/archive-search.md
git commit -m "docs(manual): document audit history filtering, pagination, and resolved diffs"
```
