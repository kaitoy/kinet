# User Seed Avatars Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a zero-dependency deterministic SVG seed avatar module (`emblem` default and `critter` option) persisted per user in PostgreSQL (`users.avatar_style`), synced via PowerSync and REST payloads, switchable by every signed-in user from the app header and by admins in User Management, and rendered across headers, ticket assignees/requesters, comments, audit timelines, and user views.

**Architecture:** Add `users.avatar_style` (`'emblem' | 'critter'`) via SQLx migration `0013_user_avatar_style.sql`, expose self-service `PATCH /api/v1/auth/me` alongside enriched auth/user/comment/audit DTOs, replicate `avatar_style` through PowerSync `users`, and regenerate OpenAPI + TypeScript bindings. Implement pure deterministic geometry (`web/src/shared/avatarGenerator.ts`), a `<clipPath>`-free inline SVG `<UserAvatar>` component (`web/src/shared/UserAvatar.tsx`) backed by 8 sRGB-safe Light/Dark CSS custom-property palettes in `web/src/styles.css`, and a shared `<UserProfileMenu>` header switcher (`web/src/shared/UserProfileMenu.tsx`) preserving `/portal/*` zero-WASM bundle isolation.

**Tech Stack:** Rust (`Axum`, `SQLx`, `utoipa`, PostgreSQL 17), PowerSync (`sync-rules.yaml`, `@powersync/web`), React 19 + TypeScript + Tailwind CSS v4 + shadcn/ui (Radix `DropdownMenu`, `Select`), `@hey-api/openapi-ts`, Vitest + Testing Library, Docusaurus (`en` + `ja`).

**Spec:** `docs/superpowers/specs/2026-12-22-user-seed-avatars-design.md`

## Global Constraints

- All code comments, documentation (except `website/i18n/ja/`), commit messages, and spec/plan text must be written in English.
- Every public/exported Rust symbol (`///` / `//!`) and TypeScript symbol (`/** ... */`) added or modified must include documentation comments.
- Zero new npm or Cargo dependencies.
- `web/src/shared/`, `web/src/components/ui/`, `web/src/lib/`, `web/src/auth/`, and `web/src/portal/` must never import `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite` (enforced by `web/src/ops/__tests__/bundle-isolation.test.ts`).
- Avatars use 100% opaque flat fills, `rx="14"` squircle geometry on a `64×64` `viewBox` without `<clipPath id="...">`, zero gradients, and 8 CSS-variable palettes in `web/src/styles.css` excluding alarm crimson/orange hues (`H ∈ [15, 65]`).
- Palette index (`0..7`) is derived from `seed` alone (`hashAvatarSeed(seed) % 8`), while motif geometry is derived from `${seed}:${variant}` so toggling between `emblem` and `critter` keeps the user's signature hue.
- Updating `avatar_style` (via `PATCH /api/v1/auth/me` or `PATCH /api/v1/users/{id}`) must never revoke active refresh tokens, and `/portal/*` comment responses must expose only `author_avatar_style` alongside existing `author_id` and `author_display_name` (never emails, roles, or user directories).
- Static checks and suites (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `npm run build`, `npm test -- --run`, `cd website && npm run build`) must all pass.

## Review Focus

1. **Deactivated user calling `PATCH /api/v1/auth/me` with an unexpired JWT (`crates/kinet-api/src/auth/routes.rs`):** A user deactivated after JWT issuance must receive `403 Forbidden` (not `200 OK` or `401`) on `PATCH /api/v1/auth/me`, while an active user changing `avatar_style` keeps their refresh session valid for subsequent `POST /api/v1/auth/refresh`. *(Pinned in Task 2)*
2. **Admin `PATCH /api/v1/users/{id}` with `avatar_style`-only vs. empty `{}` payload (`crates/kinet-api/src/users/routes.rs`):** Sending `{ "avatar_style": "critter" }` alone must succeed (`200 OK`) without revoking the user's refresh tokens, whereas `{}` with all optional fields omitted must still be rejected with `400 Bad Request`. *(Pinned in Task 2)*
3. **Empty, whitespace-only, CJK, and surrogate-pair seeds (`web/src/shared/avatarGenerator.ts`):** Inputs `""`, `"   "`, `"山田 太郎"`, and `"🚀"` must normalize cleanly without `NaN`, out-of-range palette indices, empty paths, or `critter` eye cells lacking surrounding primary body cells. *(Pinned in Task 3)*
4. **In-flight `updateAvatarStyle` racing sign-out or account switch (`web/src/shared/api.ts` & `web/src/auth/AuthContext.tsx`):** If `PATCH /api/v1/auth/me` resolves after `clearAuthSession()` or a new `applyAuthSession()` advances `sessionEpoch`, the stale response must not overwrite `getCurrentUser()`. *(Pinned in Task 4)*
5. **External requester seed normalization & empty-slot suppression (`web/src/ops/components/ticketColumns.tsx` & `TicketDetail.tsx`):** Unregistered external tickets with `requester_id: null` and `requester_email: "  Partner@Vendor.IO "` must produce the identical `"partner@vendor.io"` seed in both table rows and detail metadata, while `Unassigned` assignees and `"—"` empty requesters render zero avatar `<svg>` nodes. *(Pinned in Task 5)*

---

## File Structure

### Backend & Sync (`crates/kinet-api/`, `infra/powersync/`)
- Create `crates/kinet-api/migrations/0013_user_avatar_style.sql` — add `users.avatar_style TEXT NOT NULL DEFAULT 'emblem' CHECK (avatar_style IN ('emblem', 'critter'))`.
- Modify `infra/powersync/sync-rules.yaml` — include `avatar_style` in `SELECT ... FROM users` under `operator_active`.
- Modify `crates/kinet-api/src/auth/mod.rs` — add `AvatarStyle` enum (`Emblem`, `Critter`, `Default`, `as_str`, `parse`, `Display`, `FromStr`, `ToSchema`).
- Modify `crates/kinet-api/src/auth/routes.rs` — add `avatar_style` to `AuthUserSummary` and `UserProfileResponse`; add `UpdateMyProfileRequest` and `PATCH /api/v1/auth/me` (`update_me`).
- Modify `crates/kinet-api/src/users/routes.rs` — add `avatar_style` to `USER_COLUMNS`, `ManagedUserResponse`, `CreateManagedUserRequest`, `UpdateUserRequest`, and `ResolvedUserName`.
- Modify `crates/kinet-api/src/tickets/search.rs` and `crates/kinet-api/src/portal/routes.rs` — add `author_avatar_style` to `TicketCommentItem` and `actor_avatar_style` to `AuditLogItem`.
- Modify `crates/kinet-api/src/openapi.rs` and regenerate `crates/kinet-api/openapi.json` + `web/src/generated/api/*`.
- Modify `crates/kinet-api/tests/migration_test.rs`, `auth_test.rs`, `users_test.rs`, `portal_test.rs`, and `archive_search_test.rs`.

### Shared Frontend & Portal (`web/src/shared/`, `web/src/auth/`, `web/src/portal/`)
- Modify `web/src/shared/types.ts` — add `AVATAR_STYLES`, `AvatarStyle`, `AVATAR_STYLE_LABELS`, and `avatar_style` / `author_avatar_style` / `actor_avatar_style` fields.
- Modify `web/src/styles.css` — define `--avatar-{0..7}-{bg,border,primary,secondary,eye}` in Light and Dark blocks plus `@media (forced-colors: active)` `.kinet-avatar-frame` rule.
- Create `web/src/shared/avatarGenerator.ts` — deterministic FNV-1a hash, Mulberry32 PRNG, `resolveAvatarPaletteIndex`, `normalizeAvatarStyle`, `resolveExternalRequesterSeed`, `generateEmblemSpec`, and `generateCritterSpec`.
- Create `web/src/shared/UserAvatar.tsx` — `<UserAvatar>` inline SVG component.
- Modify `web/src/shared/api.ts` and `web/src/auth/AuthContext.tsx` — epoch-guarded `updateCurrentUser` and `AuthContextValue.updateAvatarStyle`.
- Create `web/src/shared/UserProfileMenu.tsx` — header user button opening Radix `DropdownMenu` with live `emblem` and `critter` previews.
- Modify `web/src/portal/PortalApp.tsx` and `web/src/portal/PortalTicketDetail.tsx` — mount `<UserProfileMenu>` in Portal header and `<UserAvatar size={28}>` on public comments.
- Create `web/src/shared/__tests__/avatarGenerator.test.ts`, `web/src/shared/__tests__/userAvatar.test.tsx`, `web/src/shared/__tests__/userProfileMenu.test.tsx`; modify `web/src/portal/__tests__/portal-ui.test.tsx`.

### Operator Workbench (`web/src/ops/`)
- Modify `web/src/ops/sync/schema.ts` and `web/src/ops/sync/queries.ts` — add `avatar_style` to local `users` table and `mapUserRow`.
- Modify `web/src/ops/hooks/useResolvedNames.ts` — add `resolveUsers` / `useResolvedUsers` returning `Map<string, ResolvedUserName>` while keeping `resolveUserNames` / `useResolvedUserNames` intact.
- Modify `web/src/ops/OpsApp.tsx` — mount `<UserProfileMenu compact />` in Workbench header.
- Modify `web/src/ops/components/ticketColumns.tsx`, `TicketDetail.tsx`, and `TicketAuditHistory.tsx` — render avatars on Assignee/Requester cells, Assignee `SelectItem`s, Requester `<dd>`, comments, and audit log actors.
- Modify `web/src/ops/components/UserManagementView.tsx` and `UserManagementDialogs.tsx` — render `24px` table avatars, add `Avatar Style` `Select` + `36px` live preview to `CreateUserDialog` and `EditUserDialog`, and sync self-edits via `updateCurrentUser`.
- Modify `web/src/ops/__tests__/operator-ui.test.tsx` and `web/src/ops/__tests__/user-management.test.tsx`.

### Documentation (`DESIGN.md`, `website/`)
- Modify `DESIGN.md` — document `UserAvatar`, `UserProfileMenu`, and `--avatar-{0..7}-*` tokens.
- Modify `website/docs/guides/operator-workbench.md`, `website/docs/guides/requester-portal.md`, `website/docs/guides/administration.md`, and their Japanese counterparts under `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/`.

---

### Task 1: Database Migration, `AvatarStyle` Domain Enum, and PowerSync Sync Rule

**Files:**
- Create: `crates/kinet-api/migrations/0013_user_avatar_style.sql`
- Modify: `crates/kinet-api/src/auth/mod.rs`
- Modify: `infra/powersync/sync-rules.yaml`
- Test: unit tests in `crates/kinet-api/src/auth/mod.rs` and DB check in `crates/kinet-api/tests/migration_test.rs`

**Interfaces:**
- Consumes: `crate::error::ApiError`.
- Produces:
  - PostgreSQL column `users.avatar_style TEXT NOT NULL DEFAULT 'emblem' CHECK (avatar_style IN ('emblem', 'critter'))`
  - PowerSync `operator_active` bucket `users` query projecting `avatar_style`
  - `pub enum AvatarStyle { Emblem, Critter }` (`Default` = `Emblem`) in `crates/kinet-api/src/auth/mod.rs` with:
    - `pub const fn as_str(&self) -> &'static str`
    - `pub fn parse(s: &str) -> Result<Self, ApiError>` (trims + lowercases; rejects unknown values with `ApiError::Validation`)

- [ ] **Step 1: Write failing unit and migration tests for `AvatarStyle` and `users.avatar_style`**

Add unit tests at the bottom of `crates/kinet-api/src/auth/mod.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_style_parses_and_defaults_to_emblem() {
        assert_eq!(AvatarStyle::default(), AvatarStyle::Emblem);
        assert_eq!(AvatarStyle::parse("emblem").unwrap(), AvatarStyle::Emblem);
        assert_eq!(AvatarStyle::parse("  CRITTER ").unwrap(), AvatarStyle::Critter);
        assert_eq!(AvatarStyle::Emblem.as_str(), "emblem");
        assert_eq!(AvatarStyle::Critter.as_str(), "critter");
        assert!(matches!(
            AvatarStyle::parse("bauhaus"),
            Err(ApiError::Validation(_))
        ));
    }
}
```

In `crates/kinet-api/tests/migration_test.rs` inside `migrations_create_schema_sequences_and_constraints` (after inserting `user_id` into `users`), assert that `SELECT avatar_style FROM users WHERE id = $1` returns `"emblem"`, and that `UPDATE users SET avatar_style = 'invalid' WHERE id = $1` fails with a `CHECK` constraint error containing `"avatar_style"`.

- [ ] **Step 2: Run unit test to verify it fails**

Run: `cd crates/kinet-api && cargo test --lib auth::tests::avatar_style_parses_and_defaults_to_emblem`
Expected: FAIL (`AvatarStyle` not defined).

- [ ] **Step 3: Create migration `0013_user_avatar_style.sql`, implement `AvatarStyle`, and update `sync-rules.yaml`**

- Create `crates/kinet-api/migrations/0013_user_avatar_style.sql` with the exact `ALTER TABLE users ADD COLUMN avatar_style ...` DDL from Spec Section 6.1.
- Implement `pub enum AvatarStyle` (`#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)] #[serde(rename_all = "snake_case")]`) in `crates/kinet-api/src/auth/mod.rs` with `///` doc comments, `as_str`, `parse`, `fmt::Display`, and `FromStr`.
- Update `infra/powersync/sync-rules.yaml` line 26 to `SELECT id, display_name, email, role, is_active, avatar_style, updated_at FROM users`.

- [ ] **Step 4: Run unit and migration tests**

Run: `cd crates/kinet-api && cargo test --lib auth && cargo test --test migration_test`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/migrations/0013_user_avatar_style.sql crates/kinet-api/src/auth/mod.rs crates/kinet-api/tests/migration_test.rs infra/powersync/sync-rules.yaml
git commit -m "feat(api): add users.avatar_style migration, AvatarStyle enum, and sync rule"
```

---

### Task 2: Backend REST Endpoints (`PATCH /api/v1/auth/me`, Users, Comments, Audit Logs) & OpenAPI Bindings

**Files:**
- Modify: `crates/kinet-api/src/auth/routes.rs`
- Modify: `crates/kinet-api/src/users/routes.rs`
- Modify: `crates/kinet-api/src/tickets/search.rs`
- Modify: `crates/kinet-api/src/portal/routes.rs`
- Modify: `crates/kinet-api/src/openapi.rs`
- Regenerate: `crates/kinet-api/openapi.json` and `web/src/generated/api/*`
- Test: `crates/kinet-api/tests/auth_test.rs`, `crates/kinet-api/tests/users_test.rs`, `crates/kinet-api/tests/portal_test.rs`, `crates/kinet-api/tests/archive_search_test.rs`

**Interfaces:**
- Consumes: `crate::auth::AvatarStyle` from Task 1.
- Produces:
  - `AuthUserSummary` and `UserProfileResponse` with `pub avatar_style: &'static str`
  - `UpdateMyProfileRequest { pub avatar_style: String }` and `PATCH /api/v1/auth/me` (`operation_id = "auth_update_me"`, tag `"auth"`)
  - `ManagedUserResponse { ..., pub avatar_style: &'static str }`, `CreateManagedUserRequest { ..., pub avatar_style: Option<String> }`, `UpdateUserRequest { ..., pub avatar_style: Option<String> }`, `ResolvedUserName { pub id: Uuid, pub display_name: String, pub avatar_style: String }`
  - `TicketCommentItem { ..., pub author_avatar_style: String }` and `AuditLogItem { ..., pub actor_avatar_style: String }`
  - Updated `crates/kinet-api/openapi.json` and `web/src/generated/api/*`

- [ ] **Step 1: Write failing integration tests across auth, users, portal, and archive search**

1. In `crates/kinet-api/tests/auth_test.rs`, add test `patch_auth_me_updates_avatar_style_without_revoking_refresh_and_blocks_inactive`:
   - Sign in as a `requester` (verify `login` response `data.user.avatar_style == "emblem"` and `GET /api/v1/auth/me` `data.avatar_style == "emblem"`).
   - Call `PATCH /api/v1/auth/me` with `{ "avatar_style": "critter" }` -> `200 OK`, `data.avatar_style == "critter"`.
   - Call `POST /api/v1/auth/refresh` with the existing refresh cookie -> `200 OK`, `data.user.avatar_style == "critter"` (**Review Focus #1**: refresh token not revoked).
   - Call `PATCH /api/v1/auth/me` with `{ "avatar_style": "unknown" }` -> `400 Bad Request`.
   - Deactivate that user directly in SQL (`UPDATE users SET is_active = FALSE WHERE id = $1`) while holding their unexpired access token, then call `PATCH /api/v1/auth/me` with `{ "avatar_style": "emblem" }` -> `403 Forbidden` (**Review Focus #1**).
2. In `crates/kinet-api/tests/users_test.rs`, add test `admin_create_update_and_resolve_users_with_avatar_style`:
   - `POST /api/v1/users` with `avatar_style: "critter"` -> `201 Created`, `data.avatar_style == "critter"`.
   - Sign in as that new user to create an active refresh token, then as admin send `PATCH /api/v1/users/{id}` with `{ "avatar_style": "emblem" }` alone -> `200 OK`, `data.avatar_style == "emblem"`, and verify the user's refresh token row in `refresh_tokens` still has `revoked_at IS NULL` (**Review Focus #2**).
   - Send `PATCH /api/v1/users/{id}` with `{}` -> `400 Bad Request` (**Review Focus #2**).
   - `POST /api/v1/users/resolve-names` for that user -> `data[0].avatar_style == "emblem"`.
3. In `crates/kinet-api/tests/portal_test.rs` and `crates/kinet-api/tests/archive_search_test.rs`, assert that comments returned by `POST /api/v1/portal/tickets/{id}/comments`, `GET /api/v1/portal/tickets/{id}`, and `GET /api/v1/tickets/{id}` carry `author_avatar_style` matching the author's `users.avatar_style`, and `GET /api/v1/tickets/{id}/audit-logs` items carry `actor_avatar_style`.

- [ ] **Step 2: Run integration tests to verify they fail**

Run: `cd crates/kinet-api && cargo test --test auth_test --test users_test --test portal_test --test archive_search_test`
Expected: FAIL (`PATCH /api/v1/auth/me` 405 / missing `avatar_style` fields).

- [ ] **Step 3: Implement DTO updates and `PATCH /api/v1/auth/me`**

- **`crates/kinet-api/src/auth/routes.rs`**:
  - Route `/api/v1/auth/me` to `get(me).patch(update_me)`.
  - Include `avatar_style` in `RefreshTokenRow`, `UserRow`, `AuthUserSummary`, and `UserProfileResponse` (parsed via `AvatarStyle::parse(&row.avatar_style)?.as_str()`).
  - Implement `pub struct UpdateMyProfileRequest { pub avatar_style: String }` and `#[utoipa::path(patch, path = "/api/v1/auth/me", operation_id = "auth_update_me", tag = "auth", ...)] pub async fn update_me(State(state): State<AppState>, AuthUser(claims): AuthUser, Json(req): Json<UpdateMyProfileRequest>) -> Result<impl IntoResponse, ApiError>` following Spec Section 6.3.
- **`crates/kinet-api/src/users/routes.rs`**:
  - Add `avatar_style` to `USER_COLUMNS`, `UserRow`, `ManagedUserResponse`, `CreateManagedUserRequest` (`#[serde(default)] pub avatar_style: Option<String>`), `UpdateUserRequest` (`#[serde(default)] pub avatar_style: Option<String>`), and `ResolvedUserName` (`pub avatar_style: String`).
  - In `update_user`, require at least one of `display_name`, `email`, `role`, `is_active`, or `avatar_style` to be `Some(...)` (returning `ApiError::Validation` when all five are `None`), validate `next_avatar_style` with `AvatarStyle::parse`, persist `avatar_style`, and keep `revoke_all_active_tokens` strictly gated on `deactivated || downgraded`.
- **`crates/kinet-api/src/tickets/search.rs` & `crates/kinet-api/src/portal/routes.rs`**:
  - Add `pub author_avatar_style: String` to `TicketCommentItem` and `u.avatar_style AS author_avatar_style` to comment `SELECT` queries in `tickets/search.rs::get_ticket_detail`, `portal/routes.rs::get_ticket_detail`, and `portal/routes.rs::add_comment`.
  - Add `pub actor_avatar_style: String` to `AuditLogItem` and `u.avatar_style AS actor_avatar_style` to `tickets/search.rs::query_ticket_audit_logs`.
- **`crates/kinet-api/src/openapi.rs`**:
  - Register `crate::auth::routes::update_me`, `crate::auth::AvatarStyle`, and `crate::auth::routes::UpdateMyProfileRequest`.

- [ ] **Step 4: Regenerate OpenAPI spec & TypeScript API bindings, and run backend checks**

Run:
```bash
cd crates/kinet-api
cargo run --bin export_openapi
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cd ../../web
npm run generate:api
```
Expected: `openapi.json` and `web/src/generated/api/` updated cleanly; all Rust lints and tests PASS ( including `openapi_scalar_test`).

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/ crates/kinet-api/tests/ crates/kinet-api/openapi.json web/src/generated/api/
git commit -m "feat(api): expose avatar_style across auth, users, comments, and audit endpoints"
```

---

### Task 3: CSS Avatar Palette Tokens, Deterministic SVG Generator, and `<UserAvatar>`

**Files:**
- Modify: `web/src/shared/types.ts`
- Modify: `web/src/styles.css`
- Create: `web/src/shared/avatarGenerator.ts`
- Create: `web/src/shared/UserAvatar.tsx`
- Create: `web/src/shared/__tests__/avatarGenerator.test.ts`
- Create: `web/src/shared/__tests__/userAvatar.test.tsx`

**Interfaces:**
- Consumes: CSS variables `--avatar-{0..7}-{bg,border,primary,secondary,eye}` in `web/src/styles.css`.
- Produces:
  - In `web/src/shared/types.ts`:
    - `export const AVATAR_STYLES = ['emblem', 'critter'] as const;`
    - `export type AvatarStyle = (typeof AVATAR_STYLES)[number];`
    - `export const AVATAR_STYLE_LABELS: Record<AvatarStyle, string>;`
    - `avatar_style: AvatarStyle` on `CurrentUser`, `UserRecord`, `ManagedUserRecord`, `ResolvedUserName`; `author_avatar_style?: AvatarStyle` on `TicketCommentRecord`; `actor_avatar_style?: AvatarStyle` on `TicketAuditLogRecord`.
  - In `web/src/shared/avatarGenerator.ts`:
    - `export type AvatarPaletteIndex = 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7;`
    - `export function normalizeAvatarStyle(raw: string | null | undefined): AvatarStyle`
    - `export function hashAvatarSeed(seed: string): number`
    - `export function resolveAvatarPaletteIndex(seed: string): AvatarPaletteIndex`
    - `export function resolveExternalRequesterSeed(email?: string | null, name?: string | null, fallbackId?: string): string | null`
    - `export function generateEmblemSpec(seed: string): EmblemSpec`
    - `export function generateCritterSpec(seed: string): CritterSpec` (`{ bodyPath: string; accentPath: string; eyePath: string }`)
  - In `web/src/shared/UserAvatar.tsx`:
    - `export interface UserAvatarProps { seed: string; variant?: AvatarStyle | null; size?: number; label?: string; className?: string; }`
    - `export function UserAvatar(props: UserAvatarProps): JSX.Element`

- [ ] **Step 1: Write failing unit and component tests for `avatarGenerator` and `<UserAvatar>`**

In `web/src/shared/__tests__/avatarGenerator.test.ts`, write tests asserting:
1. Determinism: `hashAvatarSeed`, `generateEmblemSpec`, and `generateCritterSpec` return identical results across repeated calls for the same seed and distinct specs across sample UUID/email seeds.
2. Consistent signature hue: `resolveAvatarPaletteIndex(seed)` returns an integer in `0..7` independent of `'emblem'` vs `'critter'`.
3. **Review Focus #3 (Edge-case seeds):** `""` and `"   "` normalize to the same fallback seed (`'kinet'`), and CJK (`"山田 太郎"`) plus surrogate-pair emoji (`"🚀"`) produce non-empty `bodyPath` and `eyePath` strings with zero `"NaN"` substrings and bilateral symmetry (`col c === col 8 - c` on the underlying grid).
4. `resolveExternalRequesterSeed("  Partner@Vendor.IO ", "Partner")` returns `"partner@vendor.io"`, falls back to trimmed `name` when `email` is blank, and returns `null` when both `email` and `name` are blank/null.

In `web/src/shared/__tests__/userAvatar.test.tsx`, write tests asserting:
1. Default `<UserAvatar seed="user-1" />` renders `<svg data-avatar-variant="emblem" aria-hidden="true" focusable="false">` with zero `<clipPath>` elements and CSS variable fills (`var(--avatar-`).
2. `<UserAvatar seed="user-1" variant="critter" size={18} />` renders `width="18" height="18" data-avatar-variant="critter"` with `<= 3` `<path>` elements and the exact same `data-avatar-palette` index as `variant="emblem"`.
3. `<UserAvatar seed="user-1" label="Aoi Sato" />` sets `role="img"` and `aria-label="Aoi Sato"` without `aria-hidden`.

- [ ] **Step 2: Run Vitest on the new test files to verify they fail**

Run: `cd web && npx vitest run src/shared/__tests__/avatarGenerator.test.ts src/shared/__tests__/userAvatar.test.tsx`
Expected: FAIL (missing modules).

- [ ] **Step 3: Add `AvatarStyle` types, CSS palette tokens, `avatarGenerator.ts`, and `UserAvatar.tsx`**

- Update `web/src/shared/types.ts` with `AVATAR_STYLES`, `AvatarStyle`, `AVATAR_STYLE_LABELS`, and the DTO properties listed in Spec Section 6.4 (update existing test fixtures if TypeScript flags missing `avatar_style` on `CurrentUser` / `UserRecord` / `ManagedUserRecord` — default `'emblem'`).
- Add the 8 sRGB-safe Light and Dark `--avatar-{0..7}-{bg,border,primary,secondary,eye}` custom property blocks (`cobalt`, `teal`, `plum`, `emerald`, `indigo`, `sky`, `ochre`, `mauve`) and `@media (forced-colors: active) { .kinet-avatar-frame { stroke: CanvasText; } }` to `web/src/styles.css` (in `:root`, `html[data-theme='dark']`, and `@media (prefers-color-scheme: dark) { html:not([data-theme='light']) }`).
- Implement `web/src/shared/avatarGenerator.ts` (FNV-1a 32-bit hash, Mulberry32 PRNG, 8×4×6×4 `[8..56]`-bounded `emblem` crest descriptors with stroke width `>= 5`, and 9×9 horizontal-run-merged `critter` paths with guaranteed solid primary body behind eye cells).
- Implement `web/src/shared/UserAvatar.tsx` rendering the `64×64` `rx="14"` squircle `<svg>` without `<clipPath>`, setting `data-avatar-variant`, `data-avatar-palette`, and `.kinet-avatar-frame` with `vectorEffect="non-scaling-stroke"`.

- [ ] **Step 4: Run tests and typecheck**

Run: `cd web && npx vitest run src/shared/__tests__/avatarGenerator.test.ts src/shared/__tests__/userAvatar.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/shared/types.ts web/src/styles.css web/src/shared/avatarGenerator.ts web/src/shared/UserAvatar.tsx web/src/shared/__tests__/avatarGenerator.test.ts web/src/shared/__tests__/userAvatar.test.tsx
git commit -m "feat(web): add deterministic emblem and critter SVG avatar generator"
```

---

### Task 4: Session State Sync, `<UserProfileMenu>` Header Switcher, and Portal Integration

**Files:**
- Modify: `web/src/shared/api.ts`
- Modify: `web/src/auth/AuthContext.tsx`
- Create: `web/src/shared/UserProfileMenu.tsx`
- Modify: `web/src/portal/PortalApp.tsx`
- Modify: `web/src/portal/PortalTicketDetail.tsx`
- Test: `web/src/shared/__tests__/userProfileMenu.test.tsx`, `web/src/portal/__tests__/portal-ui.test.tsx`, `web/src/auth/__tests__/auth-routing.test.tsx`

**Interfaces:**
- Consumes: `<UserAvatar>`, `AVATAR_STYLES`, `AVATAR_STYLE_LABELS`, `AvatarStyle` from Task 3; `PATCH /api/v1/auth/me` from Task 2.
- Produces:
  - `updateCurrentUser(patch: Partial<CurrentUser>, expectedEpoch?: number): void` in `web/src/shared/api.ts`
  - `AuthContextValue.updateAvatarStyle: (style: AvatarStyle) => Promise<CurrentUser>` in `web/src/auth/AuthContext.tsx`
  - `export interface UserProfileMenuProps { compact?: boolean; className?: string; }` and `export function UserProfileMenu(props: UserProfileMenuProps): JSX.Element | null` in `web/src/shared/UserProfileMenu.tsx`

- [ ] **Step 1: Write failing tests for `<UserProfileMenu>`, epoch race protection, and Portal comment avatars**

Create `web/src/shared/__tests__/userProfileMenu.test.tsx` testing:
1. Trigger renders the signed-in user's `<UserAvatar>` (`data-avatar-variant="emblem"`) and `{display_name} ({email})` text.
2. Opening the menu shows both `"Kinet Emblem"` and `"Kinetic Critter"` radio items with `24px` preview avatars; selecting `"Kinetic Critter"` calls `PATCH /api/v1/auth/me` with `{ avatar_style: 'critter' }` and updates the trigger avatar to `data-avatar-variant="critter"`.
3. **Review Focus #4 (Session epoch race):** If `clearAuthSession()` (or `applyAuthSession()` for another user) runs while `PATCH /api/v1/auth/me` is in flight, resolving the stale request does **not** overwrite `getCurrentUser()`.

In `web/src/portal/__tests__/portal-ui.test.tsx`, update user fixtures with `avatar_style: 'emblem'` and add an assertion on `PortalTicketDetail` verifying that a public comment with `author_avatar_style: 'critter'` renders a `data-avatar-variant="critter"` `<UserAvatar>` beside `author_display_name`, and `PortalApp` renders the `<UserProfileMenu>` button in the header.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd web && npx vitest run src/shared/__tests__/userProfileMenu.test.tsx src/portal/__tests__/portal-ui.test.tsx`
Expected: FAIL (`UserProfileMenu` / `updateCurrentUser` not yet implemented).

- [ ] **Step 3: Implement `updateCurrentUser`, `AuthContext.updateAvatarStyle`, `<UserProfileMenu>`, and Portal integration**

- In `web/src/shared/api.ts`, export `updateCurrentUser(patch: Partial<CurrentUser>, expectedEpoch?: number): void`: if `!inMemoryCurrentUser` or `(expectedEpoch !== undefined && expectedEpoch !== sessionEpoch)`, return without mutating; otherwise merge `patch` into `inMemoryCurrentUser` and notify `sessionListeners` with the current token + updated user + current attachment settings (without bumping `sessionEpoch`).
- In `web/src/auth/AuthContext.tsx`, implement `updateAvatarStyle` capturing `const epoch = getSessionEpoch()`, calling `apiFetch<CurrentUser>('/api/v1/auth/me', { method: 'PATCH', body: JSON.stringify({ avatar_style: style }) })`, calling `updateCurrentUser({ avatar_style: updated.avatar_style }, epoch)`, and returning `updated`.
- Create `web/src/shared/UserProfileMenu.tsx` using shadcn `DropdownMenu` (`DropdownMenuTrigger` wrapping `Button variant="ghost" size="sm"`, `DropdownMenuContent align="end"`, `DropdownMenuLabel` `"Avatar style"`, `DropdownMenuRadioGroup` over `AVATAR_STYLES` with live `24px` `<UserAvatar>` previews, and `role="alert"` error line if the PATCH fails).
- Replace the header `{user?.display_name} ({user?.email})` `<span>` in `web/src/portal/PortalApp.tsx` with `<UserProfileMenu />`.
- Render `<UserAvatar seed={comment.author_id} variant={comment.author_avatar_style} size={28} />` before `<strong>{comment.author_display_name || 'Support'}</strong>` in `web/src/portal/PortalTicketDetail.tsx`.

- [ ] **Step 4: Run Portal, Auth, and Shared tests**

Run: `cd web && npx vitest run src/shared/__tests__/userProfileMenu.test.tsx src/portal/__tests__/portal-ui.test.tsx src/auth/__tests__/auth-routing.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/shared/api.ts web/src/auth/AuthContext.tsx web/src/shared/UserProfileMenu.tsx web/src/portal/PortalApp.tsx web/src/portal/PortalTicketDetail.tsx web/src/shared/__tests__/userProfileMenu.test.tsx web/src/portal/__tests__/portal-ui.test.tsx web/src/auth/__tests__/auth-routing.test.tsx
git commit -m "feat(web): add header UserProfileMenu avatar switcher and portal avatars"
```

---

### Task 5: Operator Workbench Sync Schema, Ticket Views, Audit History, and User Management

**Files:**
- Modify: `web/src/ops/sync/schema.ts`
- Modify: `web/src/ops/sync/queries.ts`
- Modify: `web/src/ops/hooks/useResolvedNames.ts`
- Modify: `web/src/ops/OpsApp.tsx`
- Modify: `web/src/ops/components/ticketColumns.tsx`
- Modify: `web/src/ops/components/TicketDetail.tsx`
- Modify: `web/src/ops/components/TicketAuditHistory.tsx`
- Modify: `web/src/ops/components/UserManagementView.tsx`
- Modify: `web/src/ops/components/UserManagementDialogs.tsx`
- Test: `web/src/ops/__tests__/operator-ui.test.tsx`, `web/src/ops/__tests__/user-management.test.tsx`, `web/src/ops/__tests__/workbench.test.tsx`, `web/src/ops/__tests__/bundle-isolation.test.ts`

**Interfaces:**
- Consumes: `<UserAvatar>`, `<UserProfileMenu>`, `normalizeAvatarStyle`, `resolveExternalRequesterSeed`, `updateCurrentUser`, `AVATAR_STYLES`, `AVATAR_STYLE_LABELS` from Tasks 3–4.
- Produces:
  - PowerSync client table `users` with `avatar_style: column.text` and `mapUserRow` returning `UserRecord` with normalized `avatar_style`.
  - `resolveUsers(ids: Iterable<string>, signal?: AbortSignal): Promise<Map<string, ResolvedUserName>>` and `useResolvedUsers(ids: Iterable<string | null | undefined>, knownUsersById?: Map<string, UserRecord>): Map<string, ResolvedUserName>` in `web/src/ops/hooks/useResolvedNames.ts`.

- [ ] **Step 1: Write failing Workbench and User Management tests**

1. In `web/src/ops/__tests__/operator-ui.test.tsx`:
   - Verify `OpsApp` header renders `<UserProfileMenu compact />` with the operator's avatar and `{display_name} ({email})`.
   - Verify `TicketList` / `buildTicketColumns` renders an `18px` `<UserAvatar>` in the `Assignee` cell for assigned tickets (matching the operator's `avatar_style: 'critter'`) and **zero** `<svg>` avatars when `assignee_id` is `null` (`"Unassigned"`).
   - **Review Focus #5:** Verify an external-requester ticket (`requester_id: null`, `requester_email: "  Partner@Vendor.IO "`) renders `<UserAvatar>` with identical palette/geometry in both the `Requester` table column and `TicketDetail` Requester `<dd>`, whereas a ticket with no requester (`"—"`) renders zero avatar `<svg>` in the `Requester` cell.
   - Verify `TicketDetail` comments render `24px` `<UserAvatar>` reflecting the author's `avatar_style` on both `public` and `internal` cards.
2. In `web/src/ops/__tests__/user-management.test.tsx`:
   - Verify `UserManagementView` renders `24px` `<UserAvatar>` in each row's `Display Name` cell.
   - Verify `CreateUserDialog` and `EditUserDialog` expose an `"Avatar Style"` `Select` (`Kinet Emblem` / `Kinetic Critter`) with a `36px` live `<UserAvatar>` preview, submit `avatar_style` in `POST /api/v1/users` and `PATCH /api/v1/users/{id}`, and update the signed-in admin's header session via `updateCurrentUser` when editing their own account.

- [ ] **Step 2: Run Workbench tests to verify they fail**

Run: `cd web && npx vitest run src/ops/__tests__/operator-ui.test.tsx src/ops/__tests__/user-management.test.tsx`
Expected: FAIL.

- [ ] **Step 3: Wire PowerSync `users.avatar_style` and integrate avatars across `/ops/*`**

- **`web/src/ops/sync/schema.ts` & `queries.ts`**: Add `avatar_style: column.text` to `users`, add `avatar_style: string | null` to `SqliteUserRow`, include `avatar_style` in `USERS_DIRECTORY_SQL`, and map `avatar_style: normalizeAvatarStyle(row.avatar_style)` in `mapUserRow`.
- **`web/src/ops/hooks/useResolvedNames.ts`**: Add `resolveUsers` and `useResolvedUsers` returning `Map<string, ResolvedUserName>` (retaining both `display_name` and normalized `avatar_style`), and derive `useResolvedUserNames` from it so existing callers stay unchanged.
- **`web/src/ops/OpsApp.tsx`**: Replace the static `{user?.display_name} ({user?.email})` `<span>` in `<header>` with `<UserProfileMenu compact />`.
- **`web/src/ops/components/ticketColumns.tsx`**:
  - `Assignee` cell: when `ticket.assignee_id` is non-null, render `<span className="inline-flex min-w-0 items-center gap-1.5"><UserAvatar seed={ticket.assignee_id} variant={usersById.get(ticket.assignee_id)?.avatar_style} size={18} /><span className="truncate">{name}</span></span>`; keep plain `'Unassigned'` when null.
  - `Requester` cell: when resolved display is not `'—'`, compute `seed = ticket.requester_id ?? resolveExternalRequesterSeed(ticket.requester_email, ticket.requester_name, ticket.id)` and `variant = linked?.avatar_style ?? 'emblem'`, rendering `<UserAvatar size={18} />` beside the text.
- **`web/src/ops/components/TicketDetail.tsx` & `TicketAuditHistory.tsx`**:
  - Render `18px` `<UserAvatar>` inside non-empty `Assignee` `SelectItem` entries (so both dropdown items and Radix `SelectValue` show avatar + name while `Unassigned` stays text-only).
  - Render `18px` `<UserAvatar>` inline in the `Requester` `<dd>` using the same `ticket.requester_id ?? resolveExternalRequesterSeed(...)` helper.
  - Render `24px` `<UserAvatar>` before `<strong>{authorName}</strong>` on `TicketDetail` comment cards (`variant = usersById.get(comment.author_id)?.avatar_style ?? comment.author_avatar_style ?? 'emblem'`).
  - Render `20px` `<UserAvatar>` beside actor display names in `TicketAuditHistory.tsx` (`variant = usersById.get(entry.actor_id)?.avatar_style ?? resolvedUsers.get(entry.actor_id)?.avatar_style ?? entry.actor_avatar_style ?? 'emblem'`).
- **`web/src/ops/components/UserManagementView.tsx` & `UserManagementDialogs.tsx`**:
  - Prepend `<UserAvatar seed={entry.id} variant={entry.avatar_style} size={24} />` inside `UserManagementView`'s `display_name` cell.
  - Add `Avatar Style` `Select` (`AVATAR_STYLES` / `AVATAR_STYLE_LABELS`) + `36px` `<UserAvatar>` preview to `CreateUserDialog` (default `'emblem'`, preview seeded from `email.trim().toLowerCase() || displayName.trim() || 'new-user'`) and `EditUserDialog` (initialized from `user.avatar_style`, preview seeded from `user.id`). When `updated.id === currentUserId`, call `updateCurrentUser({ display_name: updated.display_name, email: updated.email, role: updated.role, avatar_style: updated.avatar_style })`.

- [ ] **Step 4: Build production bundle and run full frontend test suite (including `bundle-isolation.test.ts`)**

Run:
```bash
cd web
npm run build
npm test -- --run
```
Expected: `tsc --noEmit && vite build` succeeds; all Vitest suites including `bundle-isolation.test.ts` PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/ops/
git commit -m "feat(ops): render user seed avatars across workbench queues, details, and admin dialogs"
```

---

### Task 6: Design System Documentation (`DESIGN.md`), Bilingual Manual (`website/`), and Final Verification

**Files:**
- Modify: `DESIGN.md`
- Modify: `website/docs/guides/operator-workbench.md`
- Modify: `website/docs/guides/requester-portal.md`
- Modify: `website/docs/guides/administration.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/operator-workbench.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/requester-portal.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/administration.md`

**Interfaces:**
- Consumes: Final UI labels (`Avatar style`, `Kinet Emblem`, `Kinetic Critter`) and visual rules from Tasks 1–5.
- Produces: Synchronized developer design documentation (`DESIGN.md`) and bilingual user/operator manual (`en` & `ja`).

- [ ] **Step 1: Update `DESIGN.md`**

Under `Component Guidelines -> Shared UI Primitives` (and header descriptions for `/ops/*` and `/portal/*`), document:
- `UserAvatar` (`web/src/shared/UserAvatar.tsx`): deterministic `64×64` `rx="14"` squircle inline SVG, two variants (`emblem` default crest, `critter` 9×9 merged-path creature), 8 non-alarm Light/Dark `--avatar-{0..7}-*` CSS token palettes, `aria-hidden="true"` decorative contract when paired with visible names, and omission on `Unassigned` / empty slots.
- `UserProfileMenu` (`web/src/shared/UserProfileMenu.tsx`): header account button opening the self-service `Avatar style` dropdown in both workspaces.

- [ ] **Step 2: Update English and Japanese Docusaurus manual guides in lockstep**

Describe user-observable behavior only (no internal Rust module or SQL column names, matching ` {#anchor}` heading IDs in Japanese):
- `operator-workbench.md` (`en` & `ja`): switching your avatar style (**Kinet Emblem** or **Kinetic Critter**) from your name in the top header bar, and recognizing assignees, requesters, and comment authors by their avatars.
- `requester-portal.md` (`en` & `ja`): switching your avatar style from your name in the portal header and viewing avatars alongside support replies.
- `administration.md` (`en` & `ja`): choosing or updating a user's **Avatar Style** with live preview when creating or editing user accounts in **Users**.

- [ ] **Step 3: Build the bilingual manual site and run all repository checks**

Run:
```bash
cd website && npm run build
cd ../crates/kinet-api && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cd ../../web && npm run build && npm test -- --run
```
Expected: Docusaurus builds cleanly for both `en` and `ja` with zero broken links; all backend and frontend static checks and tests PASS.

- [ ] **Step 4: Commit**

```bash
git add DESIGN.md website/docs/guides/ website/i18n/ja/docusaurus-plugin-content-docs/current/guides/
git commit -m "docs: document user seed avatars in DESIGN.md and bilingual manual"
```
