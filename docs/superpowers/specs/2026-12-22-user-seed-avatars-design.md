# User Seed Avatars Design

**Date:** 2026-12-22
**Status:** Approved

## 1. Intent & Why

Users across `kinet`—in app headers, dense 50-row operator ticket queues, ticket detail panes, comment threads, and admin user management tables—are currently represented solely by plain text (`display_name` and/or `email`). Adding a lightweight, deterministic, seed-based inline SVG avatar module gives operators and requesters rapid visual recognition of who owns, requested, or commented on a ticket while staying faithful to `kinet`'s strict visual and architectural invariants (opaque flat surfaces, zero gradients, calm non-alarm hues, color-vision-deficiency distinguishability via shape, `0ms` local-first rendering, and zero external/WASM bundle weight).

Each user account persists a chosen avatar style—defaulting to **`emblem`** (*Kinet Emblem*, a symmetric geometric crest inspired by the *Kinetic K* chevron-and-anchor motif) with **`critter`** (*Kinetic Critter*, a blocky bilateral-symmetric 9×9 geometric creature) available as an opt-in user preference—so a user's chosen style is visible consistently on every colleague's and requester's screen.

## 2. Goals, Non-Goals, and Anti-Goals

### Goals

- Provide a zero-dependency, pure TypeScript + inline SVG seed avatar generator and React primitive in `web/src/shared/` usable across both **Operator Workbench (`/ops/*`)** and **Requester Portal (`/portal/*`)** with `0ms` render cost.
- Support two deterministic visual variants generated from an immutable seed (`user.id` UUID for registered accounts; normalized `email` or `display_name` fallback for unregistered external requesters):
  - **`emblem`** *(default)*: Symmetric geometric chevron-and-node crest echoing the `Kinetic K` emblem language.
  - **`critter`** *(optional)*: Bilateral-symmetric 9×9 coarse-grid geometric creature rendered via horizontal run-length merged `<path>` geometry (eliminating subpixel seams and keeping DOM size to `<= 5` SVG elements per avatar).
- Persist each user's `avatar_style` (`'emblem' | 'critter'`) in PostgreSQL (`users.avatar_style`), replicate it to `/ops/*` via PowerSync (`users` bucket query + WA-SQLite schema), and include it in REST payloads consumed by `/portal/*`, authentication sessions, archive search, audit logs, and admin user management.
- Allow every active signed-in user (`admin`, `operator`, `requester`) to switch their own `avatar_style` directly from a header profile dropdown (`PATCH /api/v1/auth/me`) with live preview of both styles for their seed, and allow administrators to set/edit `avatar_style` in `CreateUserDialog` and `EditUserDialog`.
- Render user avatars consistently across the target UI surfaces:
  1. **App headers** (`/ops/*` and `/portal/*` signed-in user trigger).
  2. **Ticket Assignee & Requester** (`TicketList`, `ArchiveSearchView`, and `TicketDetail` Assignee selector & Requester metadata).
  3. **Comment authors** (`TicketDetail` public and internal notes, `PortalTicketDetail` public comments, and `TicketAuditHistory` actor headers).
  4. **User Management** (`UserManagementView` table rows and `CreateUserDialog` / `EditUserDialog` previews).
- Keep `crates/kinet-api/openapi.json`, `web/src/generated/api/`, `DESIGN.md`, and the bilingual manual (`website/docs/` and `website/i18n/ja/`) synchronized in the same change.

### Non-Goals

- Uploading, cropping, storing, or serving raster/custom image avatars (`PNG`/`JPEG`/`WebP`) via S3/object storage.
- External third-party avatar services (Gravatar, OAuth provider image URLs) or third-party avatar npm packages.
- Custom user-editable or re-rollable `avatar_seed` strings (seed is deterministically derived from `user.id` for registered accounts).
- Avatars for operator user groups (`user_groups`) or unassigned ticket placeholders (`Unassigned` / `No group` remain text-only so empty assignment slots stay visually quiet in dense queues).

### Anti-Goals

- **No gradients, blurs, or translucent glass:** Avatars must use 100% opaque flat fills and crisp `1px` borders, honoring `DESIGN.md` (*"The emblem tile is the only place in `kinet` where the cobalt-to-cyan brand gradient appears"*).
- **No alarm-hue collisions in dense queues:** Avatar palettes must never use `Urgent`/`Sev1` crimson (`H ≈ 22`) or `High`/`Sev2` burnt orange (`H ≈ 58`), preventing peripheral false alarms in 50-row virtualized `TicketList` views.
- **No color-only identity:** Two users whose seeds map to the same color palette must remain distinguishable in grayscale and under protanopia/deuteranopia/tritanopia by distinct geometry.
- **No requester privacy regressions in `/portal/*`:** Exposing `author_avatar_style` on public portal comments (`TicketCommentItem`) must never leak operator email addresses, roles, active status, or a user directory endpoint to requesters.
- **No PowerSync or WASM imports in `web/src/shared/` or `web/src/portal/`:** Enforced by `web/src/ops/__tests__/bundle-isolation.test.ts`.
- **No session revocation on avatar style change:** Updating `avatar_style` (via `PATCH /api/v1/auth/me` or admin `PATCH /api/v1/users/{id}`) must never revoke refresh tokens or force re-authentication.

## 3. Constraints

- **Toolchain & bundle isolation:** Zero new npm or Cargo dependencies. Shared frontend modules under `web/src/shared/` must compile cleanly under `strict` TypeScript (`noUnusedLocals`, `noUnusedParameters`) and keep `PortalApp` 100% free of `OpsApp`, `@powersync/*`, and `@journeyapps/wa-sqlite`.
- **0ms theme reactivity:** Light/Dark palette adaptation must be driven purely by CSS custom properties in `web/src/styles.css` (`:root`, `html[data-theme='dark']`, and `@media (prefers-color-scheme: dark) { html:not([data-theme='light']) }`) so virtualized tables never attach per-row JS theme listeners or re-render SVG trees on theme toggle.
- **Dense row geometry:** `TicketList` rows are `40px` (`h-10`) desktop / `44px` coarse pointer; inline cell avatars must sit at `18px` (`size-[18px]`) without increasing row height or breaking `@tanstack/react-virtual` measurements or `InlineEditCell` triggers.
- **OpenAPI & bilingual docs contract:** Backend route/schema additions require regenerating `crates/kinet-api/openapi.json` and `web/src/generated/api/`, plus updating English and Japanese Docusaurus manual pages in lockstep.

## 4. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
|---|---|---|---|
| **1. `users.avatar_style` + fixed `user.id` seed + self-service header picker (`PATCH /api/v1/auth/me`)** | Add single `avatar_style` column (`'emblem' \| 'critter'`, default `'emblem'`); derive seed from `user.id` (or external email/name fallback); sync via PowerSync `users` and enrich REST auth/user/comment/audit payloads; provide header dropdown picker for all roles plus admin dialog field. | Minimal schema footprint (1 column); rock-solid visual identity per person even across name/email edits; works for all 3 roles without breaking Portal privacy or `/ops/*` `0ms` local reads. Cannot re-roll random seeds. | **Selected** |
| **2. `users.avatar_style` + nullable `users.avatar_seed` (re-rollable seed)** | Same as Approach 1 plus a second `avatar_seed` column and "Shuffle" action in the UI. | Lets users hunt for a favorite creature/color, but doubles field additions across PowerSync and every REST DTO and weakens long-term visual recognition when colleagues re-roll avatars. | Rejected |
| **3. Admin-only style assignment (`PATCH /api/v1/users/{id}` only)** | Persist `users.avatar_style` and render everywhere, but omit `PATCH /api/v1/auth/me` and the header picker UI. | Smallest API surface, but prevents non-admin operators and portal requesters from choosing `critter` themselves. | Rejected |

User explicitly selected:
- Visual styles: **`emblem`** as default, **`critter`** as selectable option.
- Persistence model: **Per-user DB persistence** reflected on all viewers' screens.
- Implementation architecture: **Approach 1**.

## 5. User Decisions vs. Builder Design Calls

### Decided by User
- Default style is **Kinet Emblem** (`'emblem'`); optional style is **Kinetic Critter** (`'critter'`).
- Avatar style is stored per user in PostgreSQL and shown across other users' screens.
- Primary display locations: app header signed-in user, ticket assignee (and requester), comment authors, and user list / detail-edit screens.
- Approach 1 (`users.avatar_style` with `user.id` deterministic seed + self-service header switcher + admin user management support).

### Builder Design Calls (Proposed & Settled Here)
- **Avatar silhouette (`Squircle`, `rx="14"` on `64×64` viewBox, ~22% corner radius):** Matches `KineticLogoMark` (`rx="14"` on `60×60`) and cleanly distinguishes *people* from `9999px` lifecycle `StatusPill` / `PriorityBadge` / `RoleBadge` pills and `4px` (`--radius-xs`) ticket-type chips.
- **Consistent signature hue across styles:** Palette index (`0..7`) is hashed from `seed` alone (`hashSeed(seed) % 8`), while internal geometry PRNG is seeded with `${seed}:${variant}`. Switching between `emblem` and `critter` preserves the user's signature color while changing the graphic motif.
- **8 sRGB-safe CSS-token palettes excluding alarm red/orange:** Defined in `web/src/styles.css` as `--avatar-{0..7}-{bg,border,primary,secondary,eye}` for Light and Dark themes (`cobalt`, `teal`, `plum`, `emerald`, `indigo`, `sky`, `ochre`, `mauve`), with `@media (forced-colors: active)` border fallback to `CanvasText`.
- **Unregistered external requester fallback:** When `ticket.requester_id` is `null` (shadow/external requester), `seed` falls back to `ticket.requester_email?.trim().toLowerCase() || ticket.requester_name?.trim() || ticket.id` and `variant` defaults to `'emblem'`. When a field is genuinely empty (`Unassigned`, `—`), no avatar is rendered.
- **Self-service endpoint path:** `PATCH /api/v1/auth/me` (alongside existing `GET /api/v1/auth/me`), accepting `{ "avatar_style": "emblem" | "critter" }` for any active authenticated user (`AuthUser`).

## 6. Detailed Design

### 6.1 Database Schema (`crates/kinet-api/migrations/0013_user_avatar_style.sql`)

```sql
ALTER TABLE users
    ADD COLUMN avatar_style TEXT NOT NULL DEFAULT 'emblem'
    CHECK (avatar_style IN ('emblem', 'critter'));
```

- `users` is already a member of `PUBLICATION powersync` (added at table level in `0002_tickets_core.sql`), so PostgreSQL logical replication automatically streams the new column once added to `infra/powersync/sync-rules.yaml`.

### 6.2 PowerSync & Local SQLite Schema

1. **`infra/powersync/sync-rules.yaml`** (`operator_active` bucket):
   ```yaml
   - SELECT id, display_name, email, role, is_active, avatar_style, updated_at
     FROM users
   ```
2. **`web/src/ops/sync/schema.ts`**:
   Add `avatar_style: column.text` to the `users` `Table` definition.
3. **`web/src/ops/sync/queries.ts`**:
   - Add `avatar_style: string | null` to `SqliteUserRow`.
   - Select `avatar_style` in `USERS_DIRECTORY_SQL`.
   - Normalize via helper `normalizeAvatarStyle(raw: string | null | undefined): AvatarStyle` (`raw === 'critter' ? 'critter' : 'emblem'`) in `mapUserRow` so pre-sync or null SQLite rows gracefully fall back to `'emblem'`.

### 6.3 Backend Domain & REST API Contract (`crates/kinet-api/`)

#### `AvatarStyle` Enum (`crates/kinet-api/src/auth/mod.rs`)

- Variants: `Emblem` (`"emblem"`, default) and `Critter` (`"critter"`).
- `AvatarStyle::parse(raw: &str) -> Result<Self, ApiError>` trims + lowercases and returns `ApiError::Validation("invalid avatar_style '...'; expected 'emblem' or 'critter'")` on unknown values.
- Implements `Serialize`, `Deserialize`, `ToSchema`, `Copy`, `Clone`, `PartialEq`, `Eq`, `Default`.

#### Endpoints & DTO Updates

1. **Auth endpoints (`crates/kinet-api/src/auth/routes.rs`)**:
   - `AuthUserSummary` (`POST /api/v1/auth/login`, `POST /api/v1/auth/refresh`): add `pub avatar_style: &'static str`.
   - `UserProfileResponse` (`GET /api/v1/auth/me`, `PATCH /api/v1/auth/me`): add `pub avatar_style: &'static str`.
   - **`PATCH /api/v1/auth/me` (`operation_id = "auth_update_me"`, tag `"auth"`)**:
     - Extractor: `AuthUser(claims)` + `Json(UpdateMyProfileRequest { avatar_style: String })`.
     - Validates `AvatarStyle::parse(&req.avatar_style)?`.
     - Executes:
       ```sql
       UPDATE users
       SET avatar_style = $1, updated_at = NOW()
       WHERE id = $2 AND is_active = TRUE
       RETURNING id, display_name, email, role, is_active, avatar_style
       ```
     - If no row is returned: checks whether user exists (`403 Forbidden` if inactive, `401 Unauthorized` if missing).
     - Does **not** revoke refresh tokens.
     - Returns `200 OK` with `ApiResponse<UserProfileResponse>`.

2. **Admin User Management & Name Resolution (`crates/kinet-api/src/users/routes.rs`)**:
   - `USER_COLUMNS`: `"id, display_name, email, role, is_active, avatar_style, created_at, updated_at"`.
   - `ManagedUserResponse`: add `pub avatar_style: &'static str`.
   - `CreateManagedUserRequest` (`POST /api/v1/users`): add `#[serde(default)] pub avatar_style: Option<String>` (defaults to `AvatarStyle::Emblem` when `None`).
   - `UpdateUserRequest` (`PATCH /api/v1/users/{id}`): add `#[serde(default)] pub avatar_style: Option<String>`. Updating `avatar_style` updates `updated_at = NOW()` when changed and does **not** trigger `revoke_all_active_tokens`. Reject empty PATCH payloads when all fields (`display_name`, `email`, `role`, `is_active`, `avatar_style`) are `None`.
   - `ResolvedUserName` (`POST /api/v1/users/resolve-names`): add `pub avatar_style: String` (`SELECT id, display_name, avatar_style FROM users WHERE id = ANY($1)`).

3. **Ticket Comments & Audit Logs (`crates/kinet-api/src/tickets/search.rs` & `crates/kinet-api/src/portal/routes.rs`)**:
   - `TicketCommentItem`: add `pub author_avatar_style: String`, populated via `u.avatar_style AS author_avatar_style` in:
     - `tickets/search.rs::get_ticket_detail`
     - `portal/routes.rs::get_ticket_detail`
     - `portal/routes.rs::add_comment`
   - `AuditLogItem` (`tickets/search.rs::query_ticket_audit_logs`): add `pub actor_avatar_style: String`, populated via `u.avatar_style AS actor_avatar_style`.
   - `SchemaAuditLogItem` (`schema/routes.rs::list_schema_audit_logs`): leave unchanged (schema audit log is a technical schema diff table, outside user avatar scope).

4. **OpenAPI & TypeScript Client Generation**:
   - Register `auth_update_me` and `UpdateMyProfileRequest` / `AvatarStyle` in `crates/kinet-api/src/openapi.rs`.
   - Export `crates/kinet-api/openapi.json` via `cargo run --bin export_openapi` and regenerate `web/src/generated/api/` via `npm run generate:api`.

### 6.4 Frontend Avatar Generator & Shared Components (`web/src/shared/`)

#### Types (`web/src/shared/types.ts`)
- `export const AVATAR_STYLES = ['emblem', 'critter'] as const;`
- `export type AvatarStyle = (typeof AVATAR_STYLES)[number];`
- `export const AVATAR_STYLE_LABELS: Record<AvatarStyle, string> = { emblem: 'Kinet Emblem', critter: 'Kinetic Critter' };`
- Add `avatar_style: AvatarStyle` to `CurrentUser`, `UserRecord`, `ManagedUserRecord`, and `ResolvedUserName`; add optional `author_avatar_style?: AvatarStyle` to `TicketCommentRecord` and `actor_avatar_style?: AvatarStyle` to `TicketAuditLogRecord`.

#### Session Sync (`web/src/shared/api.ts` & `web/src/auth/AuthContext.tsx`)
- Add `updateCurrentUser(patch: Partial<CurrentUser>): void` in `web/src/shared/api.ts` to update `inMemoryCurrentUser` in place while keeping the active access token and `sessionEpoch` intact, notifying `sessionListeners`.
- Expose `updateAvatarStyle(style: AvatarStyle): Promise<CurrentUser>` on `AuthContextValue` (`PATCH /api/v1/auth/me` -> `updateCurrentUser({ avatar_style: res.avatar_style })`).
- Also call `updateCurrentUser` from `EditUserDialog` when an administrator updates their own account (`updated.id === currentUserId`) so header display name, email, and avatar style stay immediately synchronized.

#### CSS Palette Tokens (`web/src/styles.css`)
- Declare 8 sRGB-gamut palette slots (`0` Cobalt, `1` Teal, `2` Plum, `3` Emerald, `4` Indigo, `5` Sky, `6` Ochre, `7` Mauve) in `:root`, `html[data-theme='dark']`, and `@media (prefers-color-scheme: dark) { html:not([data-theme='light']) }`:
  - `--avatar-{n}-bg` (`L ≈ 0.94–0.96` light / `L ≈ 0.21–0.25` dark)
  - `--avatar-{n}-border` (`L ≈ 0.76–0.80` light / `L ≈ 0.44–0.50` dark, `>= 3:1` boundary contrast or paired high-contrast foreground)
  - `--avatar-{n}-primary` (`L ≈ 0.40–0.46` light / `L ≈ 0.78–0.84` dark, `>= 4.5:1` against `-bg`)
  - `--avatar-{n}-secondary` (`L ≈ 0.56–0.62` light / `L ≈ 0.55–0.62` dark)
  - `--avatar-{n}-eye` (`#ffffff` light / dark tile ground `L ≈ 0.14–0.17` dark, `>= 4.5:1` against `-primary`)
- Under `@media (forced-colors: active)`, style `.kinet-avatar-frame` stroke with `CanvasText` so avatar boundaries remain crisp in Windows High Contrast Mode.

#### Pure Deterministic Geometry (`web/src/shared/avatarGenerator.ts`)
- **`hashAvatarSeed(seed: string): number`**: Deterministic 32-bit FNV-1a hash over UTF-16 code units (trimmed; empty string normalizes to `'kinet'`).
- **`resolveAvatarPaletteIndex(seed: string): 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7`**: `hashAvatarSeed(seed) % 8`.
- **`generateEmblemSpec(seed: string)`**:
  - Uses `Mulberry32` PRNG seeded with `hashAvatarSeed(`${seed}:emblem`)`.
  - Selects from `8` bold structural chevron/anchor/frame templates × `4` 90° rotations × `6` center node shapes × `4` peripheral pip accents (`6,144` combinations per palette × `8` palettes = `49,152` total combinations).
  - Minimum stroke width `5` units on `64×64` viewBox so `18px` avatars render strokes `>= 1.4px` cleanly.
- **`generateCritterSpec(seed: string)`**:
  - Uses `Mulberry32` PRNG seeded with `hashAvatarSeed(`${seed}:critter`)`.
  - Builds a `9×9` symmetric boolean grid (`5×5` units per cell centered at `(9.5, 9.5)` inside `64×64`) combining torso width/chamfer (`4`), crown/ears/antennae (`6`), side arms/pincers (`5`), legs (`5`), secondary markings (`3`), and guaranteed-contrast cutout eyes (`1×2` vertical Clawd bars or `1×1` squares + subtle `-1/0/+1` gaze shift).
  - Compiles contiguous horizontal cells per layer into at most **3 SVG `<path d="...">` strings** (`bodyPath`, `accentPath`, `eyePath`) so adjacent cells never show anti-aliasing hairline seams and virtualized list DOM node count stays minimal.

#### `<UserAvatar>` Component (`web/src/shared/UserAvatar.tsx`)
- Props:
  ```ts
  export interface UserAvatarProps {
    /** Deterministic seed (prefer `user.id`, falling back to normalized email or display name). */
    seed: string;
    /** Visual style (`'emblem'` default or `'critter'`). */
    variant?: AvatarStyle | null;
    /** Square pixel dimension (`18` table cell, `22` header, `24` user row/ops comment, `28` portal comment, `36`–`40` dialog preview). Defaults to `24`. */
    size?: number;
    /** Accessible label when standalone; omit (decorative `aria-hidden="true"`) when rendered beside visible user text. */
    label?: string;
    className?: string;
  }
  ```
- Avoids `<clipPath id="...">` DOM ID generation entirely by keeping all `emblem` and `critter` coordinates strictly inside the `64×64` rounded-rect safe zone (`[8..56]`), rendering `<rect width="64" height="64" rx="14" />` background + 2–3 geometry elements + `<rect x="0.75" y="0.75" width="62.5" height="62.5" rx="13.5" fill="none" vectorEffect="non-scaling-stroke" />` border. Zero `<defs>` or `useId()` overhead per row!

#### `<UserProfileMenu>` Header Switcher (`web/src/shared/UserProfileMenu.tsx`)
- Replaces the static `{user.display_name} ({user.email})` `<span>` in both `OpsApp.tsx` and `PortalApp.tsx` headers.
- Trigger: `Button` (`variant="ghost"` or `variant="outline"` `size="sm"`) containing `<UserAvatar seed={user.id} variant={user.avatar_style} size={20} />` + visible text `{user.display_name} ({user.email})` (preserving existing header text assertions!).
- Dropdown (`DropdownMenuContent align="end"`):
  - `DropdownMenuLabel`: `"Avatar style"`
  - `DropdownMenuRadioGroup` with two `DropdownMenuRadioItem` entries (`emblem` and `critter`), each showing a live `24px` `<UserAvatar seed={user.id} variant={option} size={24} />` preview + label (`Kinet Emblem` / `Kinetic Critter`), calling `updateAvatarStyle(next)` and surfacing any failure via a compact inline/aria-live error message inside the menu (or reverting selection on error).

### 6.5 UI Surface Integration Map

| Surface | File(s) | Avatar Size & Seed Resolution |
|---|---|---|
| **Operator Workbench Header** | `web/src/ops/OpsApp.tsx` | `<UserProfileMenu>` (`20px` trigger avatar, `24px` menu option previews; `seed = user.id`, `variant = user.avatar_style`) |
| **Requester Portal Header** | `web/src/portal/PortalApp.tsx` | `<UserProfileMenu>` (`22px` trigger avatar, `24px` menu option previews; `seed = user.id`, `variant = user.avatar_style`) |
| **Ticket Tables (`Assignee` & `Requester` columns)** | `web/src/ops/components/ticketColumns.tsx`, `ArchiveSearchView.tsx` | `18px` inline beside name. `Assignee`: `seed = ticket.assignee_id`, `variant = usersById.get(id)?.avatar_style ?? resolvedUsers?.get(id)?.avatar_style ?? 'emblem'`; omitted when `Unassigned`. `Requester`: `seed = ticket.requester_id ?? normalizedEmailOrName`, `variant = linkedUser?.avatar_style ?? 'emblem'`; omitted when `'—'`. |
| **Ticket Detail (`Assignee`, `Requester`, `Comments`)** | `web/src/ops/components/TicketDetail.tsx` | `Assignee` `SelectItem`s: `18px` avatar + name (omitted on `Unassigned`). `Requester` `<dd>`: `18px` avatar + label. `Comments`: `24px` avatar (`seed = comment.author_id`, `variant = usersById.get(comment.author_id)?.avatar_style ?? comment.author_avatar_style ?? 'emblem'`). |
| **Ticket Audit History** | `web/src/ops/components/TicketAuditHistory.tsx`, `web/src/ops/hooks/useResolvedNames.ts` | `20px` avatar beside actor display name (`seed = entry.actor_id`, `variant = usersById.get(entry.actor_id)?.avatar_style ?? entry.actor_avatar_style ?? 'emblem'`). Extend `useResolvedUserNames` (or companion map) to retain `ResolvedUserName` metadata for archived/inactive references. |
| **Portal Ticket Detail (`Public Comments`)** | `web/src/portal/PortalTicketDetail.tsx` | `28px` avatar beside `comment.author_display_name` (`seed = comment.author_id`, `variant = comment.author_avatar_style ?? 'emblem'`). |
| **Admin User Management Table & Dialogs** | `web/src/ops/components/UserManagementView.tsx`, `UserManagementDialogs.tsx` | `UserManagementView` `Display Name` column: `24px` avatar (`seed = entry.id`, `variant = entry.avatar_style`) before `entry.display_name` + `(You)` badge. `CreateUserDialog` & `EditUserDialog`: `Avatar Style` `Select` (`Kinet Emblem` / `Kinetic Critter`) paired with a `36px` live `<UserAvatar>` preview (`seed = user.id` in Edit; `email.trim().toLowerCase() || displayName.trim() || 'new-user'` preview in Create). |

### 6.6 Testing & Documentation Updates

- **Backend tests (`crates/kinet-api/`)**:
  - Unit tests for `AvatarStyle::parse` and default serialization.
  - Integration tests covering `PATCH /api/v1/auth/me` (all 3 roles, validation error on unknown style, `403` on deactivated user, no refresh-token revocation), `POST/PATCH /api/v1/users` & `POST /api/v1/users/resolve-names` `avatar_style` persistence, and `author_avatar_style` / `actor_avatar_style` on portal & operator ticket detail/comment/audit responses.
- **Frontend tests (`web/`)**:
  - Unit tests (`web/src/shared/__tests__/avatarGenerator.test.ts` & `userAvatar.test.tsx`): deterministic output across seeds, consistent palette index between `'emblem'` and `'critter'` for the same seed, zero `<clipPath>` IDs, `aria-hidden="true"` default vs `role="img"` when `label` is provided, and `critter` merged `<path>` output (`<= 3` paths).
  - Component tests: `UserProfileMenu` style switching, `UserManagementView` / `UserManagementDialogs` avatar style creation & editing, `TicketList` / `TicketDetail` / `PortalTicketDetail` avatar rendering, and `bundle-isolation.test.ts` after `npm run build`.
- **Documentation**:
  - Update `DESIGN.md` (documenting `UserAvatar` squircle geometry, 8 non-alarm palette tokens, and `emblem` / `critter` variants).
  - Update bilingual Docusaurus manual pages (`website/docs/guides/operator-workbench.md`, `website/docs/guides/requester-portal.md`, `website/docs/guides/administration.md` and matching `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/*.md`) and verify `cd website && npm run build`.

## 7. What's Left to the Builder

- Exact SVG path coordinates of the 8 `emblem` structural templates, 6 center nodes, and 4 peripheral accents, provided all strokes are `>= 5` units on the `64×64` canvas, stay inside `[8..56]` so no `<clipPath>` is required, and pass visual clarity at `18px`.
- Exact boolean bitmasks for the `critter` 9×9 crowns, arms, legs, and markings, provided bilateral symmetry and clear eye contrast margins are preserved.
- Exact OKLCH lightness/chroma tuning of `--avatar-{0..7}-*` in `web/src/styles.css`, provided every slot stays inside the sRGB gamut, avoids hues `15..65` (alarm red/orange), and clears `>= 3:1` non-text contrast in both Light and Dark themes.
