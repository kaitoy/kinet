# User Management Screen and Administration API Design (Issue #21)

## Intent and Why

`kinet` currently provisions users only through the `seed-operator` CLI subcommand and a single create-only endpoint (`POST /api/v1/admin/users`). Managing operators and requesters—listing accounts, editing profiles or roles, deactivating departed staff, and resetting passwords—requires manual database operations.

This design introduces a dedicated `admin` role alongside a complete User Management REST API (`/api/v1/users*`) and an Operator Workbench **Users** administration screen so privileged administrators can manage `kinet` accounts safely through the web UI without exposing account administration to regular ticket operators or requesters.

## Goals, Non-Goals, and Anti-Goals

### Goals

- Introduce a three-tier role model: `admin`, `operator`, and `requester`.
- Grant `admin` full Operator Workbench access (active tickets, PowerSync replication, archive search, ticket mutations, `/api-doc`) plus exclusive access to User Management API endpoints and UI.
- Provide complete CRUD and credential administration endpoints under `/api/v1/users`:
  - `GET /api/v1/users` — list, search, filter, and paginate users.
  - `POST /api/v1/users` — create local users with Argon2id-hashed passwords and shadow-ticket linking.
  - `PATCH /api/v1/users/{id}` — update display name, email, role, and active status.
  - `POST /api/v1/users/{id}/reset-password` — set/reset a local user's password.
- Enforce server-side, race-safe self-lockout protection so the last active `admin` cannot be deactivated or demoted.
- Immediately revoke active `refresh_tokens` whenever a user is deactivated, has their role downgraded, or has their password reset.
- Propagate `users` changes automatically to connected Operator Workbench sessions via existing PowerSync WAL replication.
- Add an accessible **Users** screen under `web/src/ops/` reachable from the workbench sidebar (and Command Palette) for `admin` users only.
- Keep `crates/kinet-api/openapi.json` and generated TypeScript bindings (`web/src/generated/api/`) synchronized with the API.
- Add a `seed-admin` CLI subcommand to bootstrap initial admin accounts alongside `seed-operator`.

### Non-Goals

- External OIDC/SAML identity administration UI or editing `user_identities`.
- Self-service forgot-password / email verification flows.
- Hard-deleting user rows (deactivation via `is_active = false` preserves foreign-key integrity across tickets, comments, links, and audit logs).
- Immediate revocation of stateless RS256 access tokens before their short TTL (existing architecture uses <=15-minute stateless JWTs paired with immediate `refresh_tokens` revocation).
- Introducing a separate user-administration audit log table.

### Anti-Goals

- Never import `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite` into `web/src/portal/`, `web/src/auth/`, or `web/src/shared/` (strict bundle isolation must remain green).
- Never expose `password_hash` or refresh token secrets in any API response or PowerSync bucket.
- Never permit `operator` or `requester` users to access `/api/v1/users*` (must return `403 Forbidden`) or view User Management navigation.
- Never allow concurrent `PATCH /api/v1/users/{id}` requests to race past the last-active-admin safeguard.

## Constraints

- **Language**: All code, comments, documentation, and UI copy are in English.
- **Database**: PostgreSQL 17 with `sqlx::migrate!` migrations under `crates/kinet-api/migrations/`.
- **Single-Origin SPA**: React 19 + TypeScript + Vite under `web/`; CSS follows existing tokens and `@layer reset, base, components` in `web/src/styles.css`.
- **OpenAPI Contract**: All routes must be annotated with `utoipa::path`, exported to `crates/kinet-api/openapi.json`, and reflected in `web/src/generated/api/` via `npm run generate:api`.
- **Backwards Compatibility**: Existing `seed-operator` CLI remains functional for non-admin operator seeding. Existing `POST /api/v1/admin/users` remains mounted as a deprecated `AdminUser`-gated alias delegating to the same creation handler so existing scripts do not break unexpectedly.

## Approaches

### Option A: Reuse the existing `operator` role for user administration
- **Trade-offs**: Minimal schema and PowerSync diff (no role constraint migration, no PowerSync rule update), but any ticket operator could create, demote, or reset passwords for any other operator.

### Option B (Selected): Introduce a dedicated `admin` role
- **Trade-offs**: Touches database `CHECK` constraint, `Role` enum, Axum extractors, PowerSync sync rules, frontend role guards, seed CLI, and tests. In exchange, it enforces least privilege between ticket operators and account administrators and establishes a clean foundation for future admin-only settings screens (such as Issue #20 custom fields).
- **Decision**: Selected by the user.

## Architecture and Decisions

### 1. Database Migration (`crates/kinet-api/migrations/0004_admin_role.sql`)

- Drop the existing role check constraint and replace it with `admin`, `operator`, and `requester`:
  ```sql
  ALTER TABLE users DROP CONSTRAINT IF EXISTS users_role_check;
  ALTER TABLE users
      ADD CONSTRAINT users_role_check CHECK (role IN ('admin', 'operator', 'requester'));

  CREATE INDEX IF NOT EXISTS idx_users_role_is_active ON users (role, is_active);
  CREATE INDEX IF NOT EXISTS idx_users_created_at ON users (created_at DESC, id DESC);
  ```
- No publication change is needed: `0002_tickets_core.sql` already adds `users` to the `powersync` publication, so all `INSERT` and `UPDATE` statements on `users` stream to connected workbench clients automatically.

### 2. PowerSync Sync Rules (`infra/powersync/sync-rules.yaml`)

- Update the `operator_active` bucket parameter query so both `operator` and `admin` roles receive the synced tickets and `users` directory:
  ```yaml
  bucket_definitions:
    operator_active:
      parameters: |
        SELECT WHERE request.jwt() ->> 'kinet_role' IN ('operator', 'admin')
  ```
  *(Builder note: if PowerSync's sync-rule parser rejects `IN` in a `SELECT WHERE` parameter query, use the PowerSync-supported equivalent such as a two-element `parameters` list or `OR` condition and verify against the PowerSync container.)*
- Keep the `users` table sync columns unchanged (`id, display_name, email, role, is_active, updated_at`).

### 3. Role Model, Extractors, and CLI Seeding (`crates/kinet-api`)

- **`Role` enum (`src/auth/mod.rs`)**:
  - Add `Role::Admin` (`"admin"`).
  - Add `Role::is_workbench_role(&self) -> bool` returning `true` for `Admin | Operator`.
  - Add `Role::privilege_rank(&self) -> u8` (`Requester => 0`, `Operator => 1`, `Admin => 2`) to classify role downgrades unambiguously (`next_role.privilege_rank() < current_role.privilege_rank()`).
- **Axum Extractors (`src/auth/middleware.rs` and `src/api_doc.rs`)**:
  - `AdminUser(pub AuthUser)`: allows only `Role::Admin`; returns `403 Forbidden` for `Role::Operator` and `Role::Requester`, `401 Unauthorized` when unauthenticated.
  - `OperatorUser(pub AuthUser)`: allows `Role::Admin | Role::Operator` (workbench operations: sync upload, archive search, ticket detail/audit/reopen). Returns `403 Forbidden` for `Role::Requester`.
  - `RequesterUser(pub AuthUser)`: allows only `Role::Requester`.
  - `OperatorDocAuth` (`src/api_doc.rs`): allows `Role::Admin | Role::Operator` for both Bearer JWT and refresh cookie authentication.
- **Error Envelope (`src/error.rs`)**:
  - Add `ApiError::BusinessConflict(String)` returning HTTP `409 Conflict` with the standard `ErrorResponse` body (`{ "error": "conflict", "message": "<reason>" }`) for domain-rule conflicts such as last-admin lockout protection, while preserving `ApiError::Conflict { fields }` for field-level conflicts (duplicate email, optimistic locking).
- **CLI & Seeding (`src/auth/mod.rs`, `src/main.rs`)**:
  - Extract shared `seed_user_with_role(pool, email, display_name, password_plain, role)` and expose both `seed_admin(...)` and `seed_operator(...)`.
  - Support `kinet-api seed-admin --email <E> --name <N> --password <P>` alongside `seed-operator`.
  - Update `README.md` and `scripts/e2e-verify.mjs` where initial admin seeding or `/api/v1/admin/users` is used so full-stack workflows align with the `admin` role.

### 4. Backend User Management REST API (`crates/kinet-api/src/users/`)

Mount a dedicated `users::router()` in `build_router` (`src/lib.rs`) and register all paths/schemas in `src/openapi.rs` under the `users` tag. All endpoints require `AdminUser`.

#### Shared Response DTO (`ManagedUserResponse`)

```json
{
  "id": "01950000-0000-7000-8000-000000000001",
  "display_name": "Ada Lovelace",
  "email": "ada@example.com",
  "role": "admin",
  "is_active": true,
  "created_at": "2026-12-06T10:00:00Z",
  "updated_at": "2026-12-06T10:05:00Z"
}
```

#### `GET /api/v1/users` (`operation_id = "users_list"`)

- **Query parameters**:
  - `q`: optional substring filter matched case-insensitively (`ILIKE`) against both `display_name` and `email` (escaping `%`, `_`, and `\`). Empty/whitespace-only values are treated as omitted.
  - `role`: optional exact role filter (`admin`, `operator`, or `requester`). Invalid values return `400 Bad Request`.
  - `is_active`: optional boolean filter (`true` or `false`).
  - `limit`: optional integer, default `25`, valid range `1..=100` (out-of-range returns `400 Bad Request`).
  - `offset`: optional integer, default `0`, valid range `>= 0` (negative returns `400 Bad Request`).
- **Sorting**: `ORDER BY created_at DESC, id DESC`.
- **Response (`200 OK`)**: `{ "items": ManagedUserResponse[], "total": i64, "limit": i64, "offset": i64 }`.

#### `POST /api/v1/users` (`operation_id = "users_create"`)

- **Request body (`CreateManagedUserRequest`)**: `{ "display_name": string, "email": string, "role": string, "password": string }`.
- **Validation**:
  - `email`: normalized via `normalize_email`; must be non-empty, contain `@`, have non-empty local and domain parts, and contain no whitespace (`400 Bad Request` on violation).
  - `display_name`: trimmed, non-empty, <= 200 characters (`400 Bad Request` on violation).
  - `role`: parsed via `Role::parse` (`400 Bad Request` on violation).
  - `password`: validated via a new `password::validate_new_password` helper enforcing `8..=1024` bytes (UTF-8 non-empty, minimum 8 characters, maximum 1024 bytes; `400 Bad Request` on violation). *(Designer call: `verify_password` and existing CLI seed commands retain `1..=1024` byte bounds so existing accounts/tests are unaffected, while User Management create/reset enforces an 8-character minimum consistently on backend and frontend.)*
- **Transaction**:
  - Hash password via `password::hash_password_async` before starting the DB transaction.
  - Enforce case-insensitive email uniqueness (`lower(trim(email)) = $1` + PostgreSQL `23505` handling) -> `409 Conflict` (`ConflictErrorResponse` with `field: "email"`).
  - Insert `users` (`is_active = TRUE`) and `user_credentials`.
  - Run `link_shadow_tickets_tx` to link any shadow-requester tickets matching the new user's email.
- **Response (`201 Created`)**: `ManagedUserResponse`.
- **Deprecated alias**: `POST /api/v1/admin/users` requires `AdminUser` and delegates to the same creation logic (returning `UserProfileResponse` to preserve its existing response shape).

#### `PATCH /api/v1/users/{id}` (`operation_id = "users_update"`)

- **Request body (`UpdateUserRequest`)**:
  ```json
  {
    "display_name": "optional string",
    "email": "optional string",
    "role": "optional admin|operator|requester",
    "is_active": "optional boolean"
  }
  ```
- **Validation**:
  - At least one field must be present (`400 Bad Request` if all are `None`).
  - Validate any supplied `display_name`, `email`, and `role` with the same rules as user creation.
- **Transaction**:
  1. **Deadlock-free admin serialization**: Whenever the patch specifies `role` or `is_active`, acquire a transaction-scoped advisory lock (`SELECT pg_advisory_xact_lock(hashtext('kinet_admin_role_guard'))`) *before* taking row locks so concurrent admin demotions/deactivations serialize cleanly without row-lock deadlocks.
  2. Lock target user row (`SELECT ... FROM users WHERE id = $1 FOR UPDATE`). Return `404 Not Found` if missing.
  3. Compute `next_display_name`, `next_email`, `next_role`, `next_is_active`.
  4. **Self-lockout check**: If `current.role == Admin && current.is_active` and (`next_role != Admin || !next_is_active`):
     - Count active admins (`SELECT COUNT(*) FROM users WHERE role = 'admin' AND is_active = TRUE`).
     - If the count is `<= 1`, abort with `409 Conflict` (`ApiError::BusinessConflict("Cannot deactivate or demote the last active admin user")`).
  5. **Email uniqueness**: If `next_email != current_email`, verify no other user owns `lower(trim(email)) = $1` and handle `23505` -> `409 Conflict` (`field: "email"`).
  6. **Update `users`**: Set updated fields and `updated_at = NOW()`.
  7. **Shadow ticket linking**: If `next_email != current_email`, run `link_shadow_tickets_tx`.
  8. **Session revocation**: If `(current.is_active && !next_is_active)` OR `next_role.privilege_rank() < current_role.privilege_rank()`, revoke all active `refresh_tokens` for `id` (`UPDATE refresh_tokens SET revoked_at = NOW() WHERE user_id = $1 AND revoked_at IS NULL`).
- **Response (`200 OK`)**: `ManagedUserResponse`.

#### `POST /api/v1/users/{id}/reset-password` (`operation_id = "users_reset_password"`)

- **Request body (`ResetUserPasswordRequest`)**: `{ "password": string }`.
- **Validation**: Validate `password` via `password::validate_new_password` (minimum 8 characters, maximum 1024 bytes; `400 Bad Request` on failure).
- **Transaction**:
  - Hash password via `password::hash_password_async` before starting the DB transaction.
  - Lock target user row (`SELECT id FROM users WHERE id = $1 FOR UPDATE`); return `404 Not Found` if missing.
  - Upsert `user_credentials` (`INSERT ... ON CONFLICT (user_id) DO UPDATE SET password_hash = EXCLUDED.password_hash, updated_at = NOW()`).
  - Touch `users.updated_at = NOW()`.
  - Revoke all active `refresh_tokens` for `id`.
- **Response (`204 No Content`)**.

### 5. Frontend Architecture and UI (`web/`)

#### Shared Types & Routing (`web/src/shared/types.ts`, `web/src/App.tsx`, `web/src/ops/OpsApp.tsx`)

- Expand `UserRole` to `'admin' | 'operator' | 'requester'` and export `USER_ROLES`, `USER_ROLE_LABELS`, and `isWorkbenchRole(role)`.
- Update `homeRouteForRole(role)`: `'admin'` and `'operator'` route to `/ops`; `'requester'` routes to `/portal`.
- Update `RequireRole` in `web/src/App.tsx` to accept `allowedRoles: readonly UserRole[]` (`/ops/*` permits `['admin', 'operator']`; `/portal/*` permits `['requester']`).
- Update `OpsApp` PowerSync session effect to connect whenever `user && isWorkbenchRole(user.role)`.
- Update `useUsersDirectory` in `web/src/ops/sync/queries.ts` so `operators` (assignable agents in ticket filters, create modal, and detail view) includes active users where `isWorkbenchRole(user.role)` (`admin` and `operator`).
- Zero imports from `ops/` or PowerSync in `shared/`, `auth/`, or `portal/`.

#### Workbench Navigation (`web/src/ops/components/TicketSidebar.tsx`, `OpsApp.tsx`, `CommandPalette.tsx`)

- Replace the binary `archiveOpen: boolean` view toggle in `OpsWorkspaceShell` with an explicit `activeView: 'tickets' | 'archive' | 'users'` state (preserving open ticket detail tabs across view switches).
- Render an **Administration** section in `TicketSidebar` **only** when `user?.role === 'admin'`, containing a **Users** button (`USR · Users`) with `aria-current="page"` when active.
- Add an **Open User Management** command in `CommandPalette` only when `user?.role === 'admin'`.
- Disable single-key ticket shortcuts (`c`, `/`, `Alt+W`) when `activeView !== 'tickets'`.

#### User Management Screen (`web/src/ops/components/UserManagementView.tsx`)

- **Header**: Heading `User Management`, total count summary, `Back to Tickets` button, and primary `New User` button.
- **Search & Filters**: Accessible `<form role="search">` containing:
  - Search input (`Search by name or email`),
  - Role filter `<select>` (`All roles`, `Admin`, `Operator`, `Requester`),
  - Status filter `<select>` (`All statuses`, `Active`, `Inactive`),
  - `Search` submit button and `Reset` button when filters are active.
  - Abort stale in-flight fetches via `AbortController` and a request sequence counter (matching `ArchiveSearchView.tsx`).
- **Feedback**:
  - Non-blocking dismissible confirmation banner (`role="status"` / `aria-live="polite"`) after create, edit, activate/deactivate, or password reset.
  - Inline error alert (`role="alert"`) for fetch failures.
- **Users Table**:
  - Columns: Display Name (with `(You)` tag for current user), Email, Role (badge), Status (`Active` / `Inactive` text badge), Created, Updated, Actions (`Edit`, `Reset Password`, `Deactivate` / `Activate`).
  - Pagination footer showing range (`Showing X-Y of Z`) with `Previous` / `Next` buttons (page size 25).
- **Accessible Dialogs** (native `<dialog>` with `syncModalDialogOpen` + Escape fallback):
  - **Create User**: Display Name, Email, Role (`admin`, `operator`, `requester`; default `operator`), Initial Password (minimum 8 characters, with show/hide toggle), client validation + inline server validation/`409` errors.
  - **Edit User**: Display Name, Email, Role; displays a note when downgrading role that active sessions will be revoked; displays server errors (duplicate email, last-admin conflict) inline inside the dialog.
  - **Activate / Deactivate Confirmation**: Explicitly states the user's name/email and that deactivation blocks sign-in and immediately revokes active sessions; displays server errors (e.g., last-admin conflict) inline.
  - **Reset Password**: New Password + Confirm Password fields (client-side match check and minimum 8-character check) noting active sessions will be revoked immediately.
- **Self-revocation handling**: If the signed-in admin demotes themselves (to `operator`/`requester`), deactivates themselves, or resets their own password (only possible when another active admin exists), the backend revokes their refresh tokens; the UI immediately triggers sign-out via `onSignOut` (clearing OPFS SQLite and session state) so they cleanly re-authenticate with updated credentials/role.

### 6. What Is Left to the Builder

- Exact CSS class names and visual spacing details inside `web/src/styles.css` (consistent with existing `ops-*`, `btn`, `field-*`, and `dialog` styles).
- Exact breakdown of sub-components/files inside `web/src/ops/components/` (e.g., whether dialogs live alongside `UserManagementView.tsx` or in dedicated helper files).
- Exact formatting of created/updated timestamps in the user table (e.g., short locale date-time with ISO tooltip).
- Updating existing test fixtures where `operator` was previously used to call `POST /api/v1/admin/users`.
