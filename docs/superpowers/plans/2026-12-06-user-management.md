# User Management Screen and Administration API Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Introduce a dedicated `admin` role and build the full-stack User Management REST API (`/api/v1/users*`), OpenAPI/TypeScript bindings, PowerSync directory propagation, and Operator Workbench **Users** administration screen (Issue #21).

**Architecture:** Extend `kinet`'s role model from two roles (`operator`, `requester`) to three (`admin`, `operator`, `requester`) via migration `0004_admin_role.sql`, PowerSync sync-rule updates, and Axum role extractors (`AdminUser` for `/api/v1/users*`; `OperatorUser` and `OperatorDocAuth` accepting both `admin` and `operator`). Mount a dedicated `crates/kinet-api/src/users/` REST module with advisory-locked last-admin protection and immediate `refresh_tokens` revocation, regenerate OpenAPI 3.1 + TypeScript client bindings, and add an admin-only **Users** view and accessible dialogs under `web/src/ops/` while preserving strict portal bundle isolation.

**Tech Stack:** Rust (`Axum`, `SQLx`, `Argon2`, `utoipa`), PostgreSQL 17, PowerSync, React 19, TypeScript 5.8, Vite 6, Vitest + React Testing Library, `@hey-api/openapi-ts`.

**Spec:** `docs/superpowers/specs/2026-12-06-user-management-design.md`

## Global Constraints

- All code, comments, documentation, commit messages, and UI copy must be written in English.
- Public/exported symbols must have Rust `///`/`//!` doc comments and TypeScript JSDoc (`/** ... */`) in the same change.
- Strict UI bundle boundary: never import `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite` into `web/src/portal/`, `web/src/auth/`, or `web/src/shared/` (`bundle-isolation.test.ts` must pass after `npm run build`).
- Never expose `password_hash` or refresh token secrets in any API response or PowerSync bucket.
- Never hand-edit generated files in `crates/kinet-api/openapi.json` or `web/src/generated/api/`; always export and regenerate them via tooling.
- `POST /api/v1/users` and `POST /api/v1/users/{id}/reset-password` enforce an 8-character minimum and 1024-byte maximum password bound consistently on backend and frontend; `verify_password` and CLI seed commands keep `1..=1024`-byte bounds for compatibility.
- Existing `seed-operator` CLI remains supported alongside `seed-admin`; existing `POST /api/v1/admin/users` remains mounted as a deprecated `AdminUser`-gated alias.
- CSS must use existing design tokens and `@layer reset, base, components` in `web/src/styles.css` with no one-off inline styles.

## Review Focus

- **Search wildcard injection (`q` with `%`, `_`, `\`)**: `GET /api/v1/users?q=100%` or `q=ops_1` must escape SQL `ILIKE` metacharacters (`\`, `%`, `_`) so wildcards match literally instead of returning unrelated users. *(Tested in Task 2)*
- **Inactive admin does not satisfy last-admin guard**: When one active `admin` and one inactive `admin` exist, deactivating or demoting the active `admin` must still be rejected with `409 Conflict`. *(Tested in Task 2)*
- **Case-insensitive email update without self-collision**: `PATCH /api/v1/users/{id}` updating `display_name` with the user's own email (different casing/whitespace) must succeed, while changing to another user's email (different casing/whitespace) must return `409 Conflict`. *(Tested in Task 2)*
- **Password reset for credential-less user**: `POST /api/v1/users/{id}/reset-password` for a user row without a `user_credentials` entry must upsert credentials cleanly and allow login. *(Tested in Task 2)*
- **Out-of-order search responses in UI**: Rapidly changing filters in `UserManagementView` must abort/ignore stale in-flight responses so an earlier slow response never overwrites the latest table state. *(Tested in Task 5)*

---

## File Structure

- **Create:**
  - `crates/kinet-api/migrations/0004_admin_role.sql` — Expand `users_role_check` to include `'admin'` and add user listing/guard indexes.
  - `crates/kinet-api/src/users/mod.rs` — Module root re-exporting `router`.
  - `crates/kinet-api/src/users/routes.rs` — `GET /api/v1/users`, `POST /api/v1/users`, `PATCH /api/v1/users/{id}`, `POST /api/v1/users/{id}/reset-password`, shared user creation helper, DTOs, and validation.
  - `crates/kinet-api/tests/users_test.rs` — Integration tests for user CRUD, RBAC matrix, lockout guard, session revocation, and edge cases.
  - `web/src/ops/components/UserManagementView.tsx` — Admin **Users** view with search/filter/pagination table, feedback banners, and self-revocation sign-out handling.
  - `web/src/ops/components/UserManagementDialogs.tsx` — Accessible `<dialog>` modals for Create User, Edit User, Activate/Deactivate Confirmation, and Reset Password.
  - `web/src/ops/__tests__/user-management.test.tsx` — Component tests for sidebar visibility, listing/filtering/pagination, dialogs, validation, and error handling.
- **Modify:**
  - `crates/kinet-api/src/auth/mod.rs` — `Role::Admin`, `is_workbench_role`, `privilege_rank`, `seed_admin`.
  - `crates/kinet-api/src/auth/middleware.rs` — `AdminUser` extractor; `OperatorUser` accepts `Admin | Operator`.
  - `crates/kinet-api/src/auth/password.rs` — `validate_new_password` (min 8 chars, max 1024 bytes).
  - `crates/kinet-api/src/auth/routes.rs` — Gate `POST /api/v1/admin/users` with `AdminUser` and expose `revoke_all_active_tokens` as `pub(crate)`.
  - `crates/kinet-api/src/api_doc.rs` — Allow `Role::Admin | Role::Operator` in `OperatorDocAuth`.
  - `crates/kinet-api/src/error.rs` — Add `ApiError::BusinessConflict(String)`.
  - `crates/kinet-api/src/main.rs` — Add `seed-admin` CLI subcommand.
  - `crates/kinet-api/src/lib.rs` — Export `pub mod users;` and merge `users::router()`.
  - `crates/kinet-api/src/openapi.rs` — Register `/api/v1/users*` paths, `users` tag, and DTO schemas.
  - `crates/kinet-api/openapi.json` — Exported OpenAPI 3.1 spec (generated).
  - `crates/kinet-api/tests/auth_test.rs` — Update `/api/v1/admin/users` test for `AdminUser` and verify `operator` gets `403`.
  - `infra/powersync/sync-rules.yaml` — Allow both `'operator'` and `'admin'` in `operator_active`.
  - `web/src/generated/api/*` — Regenerated TypeScript API bindings (generated).
  - `web/src/shared/types.ts` — Add `'admin'` to `UserRole`, `USER_ROLES`, `USER_ROLE_LABELS`, `isWorkbenchRole`, `ManagedUserRecord`, `UserListResponse`.
  - `web/src/App.tsx` — Allow `['admin', 'operator']` on `/ops/*` and route `'admin'` to `/ops`.
  - `web/src/ops/OpsApp.tsx` — Switch `archiveOpen` to `activeView: 'tickets' | 'archive' | 'users'`, connect PowerSync for `isWorkbenchRole`, wire `UserManagementView`.
  - `web/src/ops/sync/queries.ts` — Include active `'admin'` users in `useUsersDirectory().operators`.
  - `web/src/ops/components/TicketSidebar.tsx` — Add admin-only `Administration` -> `Users` nav item.
  - `web/src/ops/components/CommandPalette.tsx` — Add optional `onOpenUsers` command for admins.
  - `web/src/styles.css` — Add User Management table, badge, filter bar, and dialog styles.
  - `web/src/auth/__tests__/auth-routing.test.tsx` — Cover `admin` routing to `/ops`.
  - `web/src/ops/__tests__/operator-ui.test.tsx` & `web/src/ops/__tests__/workbench.test.tsx` — Update `TicketSidebar` props if needed and verify active `admin` appears in assignable operators.
  - `README.md` & `scripts/e2e-verify.mjs` — Document `seed-admin` and align E2E script with `admin` user provisioning.

---

### Task 1: Admin Role Schema, Rust Extractors, Password Policy, CLI Seeding & PowerSync Rules

**Files:**
- Create: `crates/kinet-api/migrations/0004_admin_role.sql`
- Modify: `crates/kinet-api/src/auth/mod.rs`, `crates/kinet-api/src/auth/middleware.rs`, `crates/kinet-api/src/auth/password.rs`, `crates/kinet-api/src/auth/routes.rs`, `crates/kinet-api/src/api_doc.rs`, `crates/kinet-api/src/error.rs`, `crates/kinet-api/src/main.rs`, `infra/powersync/sync-rules.yaml`
- Test: `crates/kinet-api/src/auth/middleware.rs`, `crates/kinet-api/src/auth/password.rs`, `crates/kinet-api/src/api_doc.rs`, `crates/kinet-api/src/main.rs`, `crates/kinet-api/tests/auth_test.rs`

**Interfaces:**
- Consumes: existing `AppState`, `JwtService`, `Role`, `ApiError`, `sqlx::PgPool`.
- Produces:
  - `Role::Admin`, `Role::is_workbench_role(&self) -> bool`, `Role::privilege_rank(&self) -> u8`
  - `AdminUser(pub AuthUser)` in `kinet_api::auth`
  - `OperatorUser(pub AuthUser)` accepting `Role::Admin | Role::Operator`
  - `OperatorDocAuth(pub AuthUser)` accepting `Role::Admin | Role::Operator`
  - `ApiError::BusinessConflict(String)` returning `409 Conflict` with `{ "error": "conflict", "message": "<msg>" }`
  - `password::validate_new_password(password: &str) -> Result<(), ApiError>` (`>= 8` chars, `<= 1024` bytes)
  - `password::hash_new_password_async(password: String) -> Result<String, ApiError>`
  - `auth::seed_admin(pool: &PgPool, email: &str, display_name: &str, password_plain: &str) -> anyhow::Result<Uuid>`
  - `pub(crate) async fn revoke_all_active_tokens(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, user_id: Uuid) -> Result<(), sqlx::Error>` in `auth::routes`
  - CLI command `kinet-api seed-admin --email <E> --name <N> --password <P>`

- [ ] **Step 1: Write failing unit tests for `Role::Admin`, `AdminUser`, `OperatorUser`, `OperatorDocAuth`, `validate_new_password`, and `seed-admin` CLI parsing**

  Add unit test assertions in:
  - `crates/kinet-api/src/auth/middleware.rs`: `extractors_enforce_authentication_and_roles` checks `/admin` (`AdminUser`: `Admin -> 200`, `Operator -> 403`, `Requester -> 403`), `/ops` (`OperatorUser`: `Admin -> 200`, `Operator -> 200`, `Requester -> 403`), `/req` (`RequesterUser`: `Admin -> 403`, `Operator -> 403`, `Requester -> 200`).
  - `crates/kinet-api/src/auth/password.rs`: `validate_new_password_enforces_min_and_max_bounds` asserts `""` and `"1234567"` fail with `ApiError::Validation`, `"12345678"` and `"あいうえおかきく"` (8 Unicode chars) succeed, and `"a".repeat(1025)` fails.
  - `crates/kinet-api/src/api_doc.rs`: extend `api_doc_endpoints_enforce_operator_only_access_control` to assert `Role::Admin` receives `200 OK` on `/openapi.json`, `/api-doc`, and `/api-doc/scalar.js`.
  - `crates/kinet-api/src/main.rs`: extend `parses_serve_and_seed_operator_cli_args` to parse `seed-admin --email admin@example.com --name "Admin" --password=secret`.

- [ ] **Step 2: Run unit tests to verify they fail**

  Run: `cd crates/kinet-api; cargo test --lib`
  Expected: FAIL (compile error — `Role::Admin`, `AdminUser`, `validate_new_password`, `CliCommand::SeedAdmin` do not exist yet).

- [ ] **Step 3: Create migration `crates/kinet-api/migrations/0004_admin_role.sql`**

  Drop `users_role_check`, re-add `CHECK (role IN ('admin', 'operator', 'requester'))`, and create `idx_users_role_is_active` and `idx_users_created_at`.

- [ ] **Step 4: Implement `Role::Admin`, `AdminUser`, `OperatorUser`, `OperatorDocAuth`, `ApiError::BusinessConflict`, `validate_new_password`, `seed_admin`, and PowerSync rule update**

  - `crates/kinet-api/src/auth/mod.rs`: Add `Role::Admin`, `is_workbench_role()`, `privilege_rank()`, re-export `AdminUser`, extract shared `seed_user_with_role` helper, and implement `seed_admin` alongside `seed_operator`.
  - `crates/kinet-api/src/auth/middleware.rs`: Add `AdminUser`; update `OperatorUser` to allow `user.role.is_workbench_role()`.
  - `crates/kinet-api/src/api_doc.rs`: Update `OperatorDocAuth` to allow `role.is_workbench_role()` on both JWT and refresh cookie paths.
  - `crates/kinet-api/src/error.rs`: Add `ApiError::BusinessConflict(String)` converting to `(StatusCode::CONFLICT, Json({ "error": "conflict", "message": message }))`.
  - `crates/kinet-api/src/auth/password.rs`: Add `MIN_NEW_PASSWORD_CHARS = 8`, `validate_new_password(&str)`, and `hash_new_password_async(String)`.
  - `crates/kinet-api/src/auth/routes.rs`: Change `admin_create_user` extractor to `_admin: AdminUser`, update OpenAPI response description (`Admin role required`) and make `revoke_all_active_tokens`, `duplicate_email_conflict`, and `is_unique_violation` `pub(crate)`.
  - `crates/kinet-api/src/main.rs`: Add `CliCommand::SeedAdmin` and wire `seed-admin` subcommand.
  - `infra/powersync/sync-rules.yaml`: Update `operator_active.parameters` to `SELECT WHERE request.jwt() ->> 'kinet_role' IN ('operator', 'admin')`.
  - `crates/kinet-api/tests/auth_test.rs`: Update the `POST /api/v1/admin/users` integration test so `operator` receives `403 Forbidden` and `admin` receives `201 Created`, and add a `seed_admin` idempotency check.

- [ ] **Step 5: Run Rust unit tests (and `cargo test` if PostgreSQL is running)**

  Run: `cd crates/kinet-api; cargo test --lib` (and `cargo test --test auth_test` with `DATABASE_URL`).
  Expected: PASS.

- [ ] **Step 6: Commit**

  ```bash
  git add crates/kinet-api/migrations/0004_admin_role.sql crates/kinet-api/src/ infra/powersync/sync-rules.yaml crates/kinet-api/tests/auth_test.rs
  git commit -m "feat(auth): introduce admin role, AdminUser extractor, and seed-admin CLI"
  ```

---

### Task 2: Backend User Management REST API (`/api/v1/users*`) & Integration Tests

**Files:**
- Create: `crates/kinet-api/src/users/mod.rs`, `crates/kinet-api/src/users/routes.rs`, `crates/kinet-api/tests/users_test.rs`
- Modify: `crates/kinet-api/src/lib.rs`, `crates/kinet-api/src/auth/routes.rs`

**Interfaces:**
- Consumes: `AdminUser`, `Role`, `normalize_email`, `link_shadow_tickets_tx`, `password::validate_new_password`, `password::hash_new_password_async`, `auth::routes::{revoke_all_active_tokens, duplicate_email_conflict, is_unique_violation}`, `ApiError`.
- Produces:
  - `kinet_api::users::router() -> Router<AppState>` mounted at `/api/v1/users`, `/api/v1/users/{id}`, `/api/v1/users/{id}/reset-password`
  - Public `utoipa::ToSchema` structs in `kinet_api::users::routes`:
    - `ManagedUserResponse { id, display_name, email, role, is_active, created_at, updated_at }`
    - `ListUsersQuery { q, role, is_active, limit, offset }`
    - `ListUsersResponse { items, total, limit, offset }`
    - `CreateManagedUserRequest { display_name, email, role, password }`
    - `UpdateUserRequest { display_name, email, role, is_active }`
    - `ResetUserPasswordRequest { password }`
  - `utoipa::path` handlers: `list_users`, `create_user`, `update_user`, `reset_user_password`.

- [ ] **Step 1: Write failing integration tests in `crates/kinet-api/tests/users_test.rs`**

  Cover all acceptance criteria and Review Focus items:
  1. `users_endpoints_enforce_admin_only_authorization`: unauthenticated -> `401`, `requester` -> `403`, `operator` -> `403`, `admin` -> succeeds across `GET /api/v1/users`, `POST /api/v1/users`, `PATCH /api/v1/users/{id}`, `POST /api/v1/users/{id}/reset-password`; also verify `admin` can call `GET /api/v1/tickets/search` and `POST /api/v1/sync/upload` (`200`).
  2. `list_users_supports_search_filters_pagination_and_wildcard_escaping`: search by display name and email, escape literal `%` and `_` in `q` (e.g. `"100%"` matches only `"Ops 100%"`), filter by `role` and `is_active`, paginate with `limit`/`offset`/`total`, reject invalid `role`, `limit=0`, `limit=101`, `offset=-1` with `400`.
  3. `create_user_hashes_password_links_shadow_tickets_and_enforces_validation`: creates `admin`, `operator`, `requester`; new user can log in; links shadow ticket; rejects `< 8`-char password (`400`), invalid email (`400`), empty display name (`400`), duplicate case-insensitive email (`409`).
  4. `update_user_handles_metadata_case_insensitive_email_and_not_found`: updates `display_name`/`email`/`role`/`is_active`; allows keeping own email with different casing/whitespace; rejects colliding email (`409`); rejects empty `{}` patch (`400`); returns `404` for unknown UUID; links shadow tickets on email change.
  5. `self_lockout_prevents_deactivating_or_demoting_last_active_admin`: sole active admin + an inactive admin -> cannot deactivate active admin (`409`), cannot demote active admin to `operator` or `requester` (`409`); after creating a second active admin -> can demote or deactivate the first admin (`200`).
  6. `deactivation_role_downgrade_and_password_reset_revoke_refresh_tokens`:
     - Deactivating user revokes active `refresh_tokens`, causes `/api/v1/auth/refresh` -> `401` and `/api/v1/auth/login` -> `403`; re-activating allows login again.
     - Downgrading `admin -> operator` and `operator -> requester` revokes active `refresh_tokens` (`/api/v1/auth/refresh` -> `401`); upgrading `requester -> operator` keeps existing refresh token valid.
     - Resetting password revokes active `refresh_tokens`, rejects old password (`401`), accepts new password (`200`), rejects `< 8`-char password (`400`), returns `404` for unknown UUID, and succeeds for a user row with no prior `user_credentials` row.

- [ ] **Step 2: Run the test file to verify it fails**

  Run: `cd crates/kinet-api; cargo test --test users_test`
  Expected: FAIL (endpoints return `404` or module missing).

- [ ] **Step 3: Implement `crates/kinet-api/src/users/mod.rs`, `crates/kinet-api/src/users/routes.rs`, and wire into `src/lib.rs`**

  - Validate email (normalized, contains `@` with non-empty local and domain parts, no whitespace), `display_name` (trimmed, `1..=200` chars), `role` (`Role::parse`), and passwords (`validate_new_password`).
  - Escape `q` for `ILIKE` using `ESCAPE '\'` (`\` -> `\\`, `%` -> `\%`, `_` -> `\_`).
  - In `update_user`: acquire `SELECT pg_advisory_xact_lock(hashtext('kinet_admin_role_guard'))` whenever `req.role.is_some() || req.is_active.is_some()` *before* `SELECT ... FROM users WHERE id = $1 FOR UPDATE`, then enforce active-admin count `> 1` before allowing demotion/deactivation of an active admin; revoke `refresh_tokens` on deactivation or `next_role.privilege_rank() < current_role.privilege_rank()`.
  - In `reset_user_password`: hash password before opening tx, lock user row, upsert `user_credentials`, touch `users.updated_at = NOW()`, revoke active `refresh_tokens`, return `204 No Content`.
  - Refactor `admin_create_user` in `auth/routes.rs` (or share a helper) so both routes stay DRY while preserving `/api/v1/admin/users` `UserProfileResponse` shape.
  - Mount `users::router()` in `build_router` (`crates/kinet-api/src/lib.rs`).

- [ ] **Step 4: Run integration tests to verify they pass**

  Run: `cd crates/kinet-api; cargo test --test users_test; cargo test`
  Expected: All unit and integration tests PASS.

- [ ] **Step 5: Commit**

  ```bash
  git add crates/kinet-api/src/users/ crates/kinet-api/src/lib.rs crates/kinet-api/src/auth/routes.rs crates/kinet-api/tests/users_test.rs
  git commit -m "feat(users): add admin user management REST API with lockout guard and session revocation"
  ```

---

### Task 3: OpenAPI 3.1 Spec Export, Generated TS Bindings & Shared Frontend Types

**Files:**
- Modify: `crates/kinet-api/src/openapi.rs`, `crates/kinet-api/openapi.json` (generated), `web/src/generated/api/*` (generated), `web/src/shared/types.ts`
- Test: `crates/kinet-api/src/openapi.rs`

**Interfaces:**
- Consumes: `utoipa` handlers and schemas from Task 2 (`users::routes::*`).
- Produces:
  - Updated `crates/kinet-api/openapi.json` including `/api/v1/users`, `/api/v1/users/{id}`, `/api/v1/users/{id}/reset-password` and `Role` containing `'admin'`.
  - Regenerated `web/src/generated/api/types.gen.ts` & `sdk.gen.ts`.
  - `web/src/shared/types.ts`:
    - `UserRole = 'admin' | 'operator' | 'requester'`
    - `USER_ROLES = ['admin', 'operator', 'requester'] as const`
    - `USER_ROLE_LABELS: Record<UserRole, string>`
    - `isWorkbenchRole(role: UserRole): boolean`
    - `ManagedUserRecord { id, display_name, email, role, is_active, created_at, updated_at }`
    - `UserListResponse { items: ManagedUserRecord[], total: number, limit: number, offset: number }`

- [ ] **Step 1: Update OpenAPI unit test in `crates/kinet-api/src/openapi.rs` to expect the new paths**

  Add `"/api/v1/users"`, `"/api/v1/users/{id}"`, and `"/api/v1/users/{id}/reset-password"` to `expected_paths` in `generates_valid_openapi_3_1_with_all_expected_paths_and_security`.

- [ ] **Step 2: Run OpenAPI unit test to verify it fails**

  Run: `cd crates/kinet-api; cargo test --lib openapi::tests`
  Expected: FAIL (missing expected paths).

- [ ] **Step 3: Register `users` tag, paths, and schemas in `crates/kinet-api/src/openapi.rs` and export `openapi.json`**

  Register `list_users`, `create_user`, `update_user`, `reset_user_password` and their DTO schemas in `ApiDoc`.
  Export spec: `cd crates/kinet-api; cargo run --bin export_openapi -- --output openapi.json`.

- [ ] **Step 4: Regenerate TypeScript API bindings and update `web/src/shared/types.ts`**

  Run: `cd web; npm run generate:api`
  Update `web/src/shared/types.ts` with `UserRole`, `USER_ROLES`, `USER_ROLE_LABELS`, `isWorkbenchRole`, `ManagedUserRecord`, and `UserListResponse` (with JSDoc comments).

- [ ] **Step 5: Verify OpenAPI test and TypeScript check**

  Run: `cd crates/kinet-api; cargo test --lib openapi::tests` and `cd web; npx tsc --noEmit`
  Expected: OpenAPI test PASS; TypeScript check succeeds (or flags only downstream files updated in Task 4).

- [ ] **Step 6: Commit**

  ```bash
  git add crates/kinet-api/src/openapi.rs crates/kinet-api/openapi.json web/src/generated/api/ web/src/shared/types.ts
  git commit -m "feat(openapi): export user management endpoints and regenerate TS API bindings"
  ```

---

### Task 4: Frontend Role Guards, Directory Sync & Workbench Navigation for `admin`

**Files:**
- Modify: `web/src/App.tsx`, `web/src/ops/OpsApp.tsx`, `web/src/ops/sync/queries.ts`, `web/src/ops/components/TicketSidebar.tsx`, `web/src/ops/components/CommandPalette.tsx`
- Test: `web/src/auth/__tests__/auth-routing.test.tsx`, `web/src/ops/__tests__/operator-ui.test.tsx`, `web/src/ops/__tests__/workbench.test.tsx`

**Interfaces:**
- Consumes: `isWorkbenchRole`, `UserRole` from `web/src/shared/types.ts`.
- Produces:
  - `RequireRole` accepting `allowedRoles: readonly UserRole[]` (`/ops/*` allows `['admin', 'operator']`, `/portal/*` allows `['requester']`).
  - `TicketSidebarProps` with optional `usersOpen?: boolean`, `showUsersNav?: boolean`, `onOpenUsers?: () => void`.
  - `CommandPaletteProps` with optional `onOpenUsers?: () => void`.
  - `useUsersDirectory()` including active `'admin'` users in `operators`.
  - `OpsWorkspaceShell` managing `activeView: 'tickets' | 'archive' | 'users'` (preserving open ticket tabs across switches).

- [ ] **Step 1: Write failing tests for `admin` routing, sidebar visibility, and assignable `admin` users**

  - `web/src/auth/__tests__/auth-routing.test.tsx`: add test verifying an `admin` visiting `/portal` redirects to `/ops` and loads `OpsApp`.
  - `web/src/ops/__tests__/operator-ui.test.tsx`: add test verifying `TicketSidebar` renders `Users` button when `showUsersNav={true}` and omits it when `showUsersNav={false}` or omitted.
  - `web/src/ops/__tests__/workbench.test.tsx`: verify `OpsWorkspaceShell` with an `admin` user shows the `Users` sidebar button, while an `operator` user does not; verify `useUsersDirectory` includes active `admin` users in `operators`.

- [ ] **Step 2: Run targeted frontend tests to verify they fail**

  Run: `cd web; npm test -- --run src/auth/__tests__/auth-routing.test.tsx src/ops/__tests__/operator-ui.test.tsx src/ops/__tests__/workbench.test.tsx`
  Expected: FAIL.

- [ ] **Step 3: Implement role guards, directory sync update, and sidebar/command-palette navigation**

  - `web/src/App.tsx`: update `homeRouteForRole` using `isWorkbenchRole`; update `RequireRole` to take `allowedRoles: readonly UserRole[]`.
  - `web/src/ops/sync/queries.ts`: update `useUsersDirectory` filter from `user.role === 'operator'` to `isWorkbenchRole(user.role)`.
  - `web/src/ops/components/TicketSidebar.tsx`: accept optional `usersOpen`, `showUsersNav`, `onOpenUsers`; render the `Administration` section (`USR` / `Users`) only when `showUsersNav && onOpenUsers`. Ensure queue active state checks `!archiveOpen && !usersOpen`.
  - `web/src/ops/components/CommandPalette.tsx`: when `onOpenUsers` is provided, include an `Open User Management` action item.
  - `web/src/ops/OpsApp.tsx`:
    - Connect PowerSync when `user && isWorkbenchRole(user.role)`.
    - Replace `archiveOpen` boolean with `activeView: 'tickets' | 'archive' | 'users'` (`isAdmin = user?.role === 'admin'`).
    - Disable single-key ticket shortcuts (`c`, `/`, `Alt+W`) when `activeView !== 'tickets'`.
    - Wire `TicketSidebar` and `CommandPalette` to open `'users'` view when `isAdmin`, rendering `<section className="ops-users-view" aria-label="User Management"><h2>User Management</h2></section>` when `activeView === 'users' && isAdmin` (replaced by `<UserManagementView />` in Task 5).

- [ ] **Step 4: Run frontend build & tests to verify they pass**

  Run: `cd web; npm run build; npm test -- --run`
  Expected: PASS (including `bundle-isolation.test.ts`).

- [ ] **Step 5: Commit**

  ```bash
  git add web/src/App.tsx web/src/ops/OpsApp.tsx web/src/ops/sync/queries.ts web/src/ops/components/TicketSidebar.tsx web/src/ops/components/CommandPalette.tsx web/src/auth/__tests__/auth-routing.test.tsx web/src/ops/__tests__/
  git commit -m "feat(ops): add admin role routing, directory support, and sidebar navigation"
  ```

---

### Task 5: Frontend User Management Screen, Accessible Dialogs, Styles & Component Tests

**Files:**
- Create: `web/src/ops/components/UserManagementView.tsx`, `web/src/ops/components/UserManagementDialogs.tsx`, `web/src/ops/__tests__/user-management.test.tsx`
- Modify: `web/src/ops/OpsApp.tsx`, `web/src/styles.css`

**Interfaces:**
- Consumes: `apiFetch`, `ApiClientError` from `web/src/shared/api.ts`; `ManagedUserRecord`, `UserListResponse`, `USER_ROLES`, `USER_ROLE_LABELS`, `UserRole` from `web/src/shared/types.ts`; `syncModalDialogOpen` from `web/src/ops/ticketFieldMeta.ts`.
- Produces:
  - `UserManagementView({ currentUserId, onBackToActive, onSelfSessionRevoked }: UserManagementViewProps)`
  - `CreateUserDialog`, `EditUserDialog`, `ToggleUserActiveDialog`, `ResetPasswordDialog` in `UserManagementDialogs.tsx`.

- [ ] **Step 1: Write failing component tests in `web/src/ops/__tests__/user-management.test.tsx`**

  Cover all UI acceptance criteria and Review Focus:
  1. Loads and renders users table (`GET /api/v1/users?limit=25&offset=0`) showing display name (with `(You)` marker on current admin), email, role badge, Active/Inactive badge, and created/updated timestamps.
  2. Search (`q`), role filter (`role`), status filter (`is_active`), reset filters, and pagination (`Next` / `Previous`) issue the exact expected query parameters; out-of-order responses from an earlier slow request are ignored when a newer request resolves first.
  3. Create User dialog validates required fields and minimum 8-character password client-side, submits `POST /api/v1/users`, refreshes list, and shows non-blocking `role="status"` confirmation banner; displays server `409` duplicate email error inline inside dialog.
  4. Edit User dialog updates profile and role (`PATCH /api/v1/users/{id}`), displays session-revocation hint when downgrading role, shows server `409` last-admin lockout error inline, and invokes `onSelfSessionRevoked` if the signed-in admin demotes themselves.
  5. Activate / Deactivate confirmation dialog submits `PATCH /api/v1/users/{id}` with `{ is_active: false/true }`, displays confirmation banner, surfaces `409` last-admin conflict inline, and invokes `onSelfSessionRevoked` when deactivating self.
  6. Reset Password dialog checks matching passwords and minimum 8 characters client-side, submits `POST /api/v1/users/{id}/reset-password`, displays confirmation banner, and invokes `onSelfSessionRevoked` when resetting own password.

- [ ] **Step 2: Run component test to verify it fails**

  Run: `cd web; npm test -- --run src/ops/__tests__/user-management.test.tsx`
  Expected: FAIL.

- [ ] **Step 3: Implement `UserManagementDialogs.tsx`, `UserManagementView.tsx`, wire into `OpsApp.tsx`, and add CSS styles in `web/src/styles.css`**

  - Follow existing `CreateTicketModal.tsx` `<dialog>` + `syncModalDialogOpen` + jsdom Escape fallback patterns and `ArchiveSearchView.tsx` `AbortController` + request sequence pattern.
  - Add accessible styles in `web/src/styles.css` under `@layer components` using existing CSS variables (`--color-*`, `--radius-*`, `--font-mono`) for `.ops-users-view`, `.ops-users-table`, `.ops-role-badge-*`, `.ops-status-badge-*`, `.ops-status-banner`, `.ops-users-actions`, and `.ops-users-pagination`.
  - Mount `<UserManagementView currentUserId={user?.id ?? ''} onBackToActive={() => setActiveView('tickets')} onSelfSessionRevoked={() => void onSignOut()} />` inside `OpsWorkspaceShell` when `activeView === 'users' && isAdmin`.

- [ ] **Step 4: Run full frontend build and test suite**

  Run: `cd web; npx tsc --noEmit; npm run build; npm test -- --run`
  Expected: All TypeScript checks, Vite build, component tests, and `bundle-isolation.test.ts` PASS.

- [ ] **Step 5: Commit**

  ```bash
  git add web/src/ops/components/UserManagementView.tsx web/src/ops/components/UserManagementDialogs.tsx web/src/ops/OpsApp.tsx web/src/styles.css web/src/ops/__tests__/user-management.test.tsx
  git commit -m "feat(ops): add accessible User Management screen and dialogs"
  ```

---

### Task 6: Documentation, E2E Script Alignment & Full-Stack Static/Test Verification

**Files:**
- Modify: `README.md`, `scripts/e2e-verify.mjs`

**Interfaces:**
- Consumes: `kinet-api seed-admin`, `/api/v1/users` endpoints.
- Produces: Up-to-date Quick Start instructions and E2E script aligned with the `admin` role.

- [ ] **Step 1: Update `README.md` and `scripts/e2e-verify.mjs`**

  - `README.md`: Update Quick Start to show `kinet-api seed-admin` for creating the initial administrator account (mentioning `seed-operator` for non-admin operators) and referencing the **Users** screen and `/api/v1/users` API.
  - `scripts/e2e-verify.mjs`: Support `KINET_ADMIN_EMAIL` / `KINET_ADMIN_PASSWORD` (or seed/authenticate as admin for user creation via `POST /api/v1/users`), verifying `operator` gets `403` on `/api/v1/users` and `admin` creates users whose updates replicate via PowerSync.

- [ ] **Step 2: Run all repository static checks and test suites**

  - Backend:
    - `cd crates/kinet-api; cargo fmt --check`
    - `cd crates/kinet-api; cargo clippy --all-targets -- -D warnings`
    - `cd crates/kinet-api; cargo test`
  - Frontend:
    - `cd web; npx tsc --noEmit`
    - `cd web; npm run build`
    - `cd web; npm test -- --run`
  - Verify `git status` is clean of untracked junk and OpenAPI/TS generated files are synchronized.

- [ ] **Step 3: Commit**

  ```bash
  git add README.md scripts/e2e-verify.mjs
  git commit -m "docs: update quick start and E2E script for admin role and user management API"
  ```
