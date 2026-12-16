# kinet UI Modernization: Tailwind CSS v4 & shadcn/ui Design Specification

**Date:** 2026-12-16
**Status:** Ready for User Approval (Builder Check Completed)
**Scope:** Full frontend (`web/`) — Authentication (`/login`), Requester Portal (`/portal/*`), Operator Workbench (`/ops/*`), shared UI primitives, styling system, tests, developer documentation (`DESIGN.md`, `AGENTS.md`), and bilingual user/operator manual (`website/`).

---

## 1. Intent & Why

`kinet`'s current frontend (`web/`) is implemented with hand-written HTML controls (`<select>`, `<dialog>`, `<progress>`), Unicode symbol glyphs, and a monolithic ~3,100-line stylesheet (`web/src/styles.css`). While the underlying information architecture and token philosophy in `DESIGN.md` are solid, the resulting UI feels inconsistent and dated in both visual polish and interaction quality.

The goal of this redesign is to elevate **visual polish, interactive feel, component consistency, and accessibility** across every screen in `kinet-web` by adopting **Tailwind CSS v4** and **shadcn/ui** (Radix UI primitives + `cmdk` + `lucide-react`), while preserving `kinet`'s domain-specific strengths defined in `DESIGN.md`:

- Dual workspace sub-themes (`ops` high-density slate vs. `portal` calm warm paper)
- Strict OKLCH light/dark color system and color-vision-deficiency (CVD) non-color cues
- 0ms local-first responsiveness on OPFS SQLite operations in the Operator Workbench
- Comprehensive keyboard-first shortcut contract
- Strict bundle isolation keeping Requester Portal free of PowerSync and WA-SQLite

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- Introduce **Tailwind CSS v4** (`@tailwindcss/vite`) and **shadcn/ui** (`web/src/components/ui/`) as the single component foundation for the entire SPA.
- Map `DESIGN.md`'s OKLCH dual-workspace (`ops` / `portal`) and light/dark (`data-theme`) tokens cleanly onto Tailwind v4 `@theme inline` and shadcn/ui CSS variables so every shared primitive automatically adapts to its workspace and color theme.
- Replace raw browser `<select>`, native `<dialog>`, `<progress>`, ad-hoc forms, buttons, tables, tabs, command palette, and status/priority glyphs with cohesive, accessible shadcn/ui + Lucide components.
- Migrate **all screens** consistently in one coordinated effort (`/login`, `/portal/*`, `/ops/*` active workbench, archive search, user management, and ticket field customization) and dismantle the legacy monolithic rules in `web/src/styles.css`.
- Update all affected unit/component tests, `DESIGN.md`, `AGENTS.md`, and the bilingual manual site (`website/docs/` & `website/i18n/ja/docusaurus-plugin-content-docs/current/`) in sync.

### Non-Goals
- Changing backend API contracts, PostgreSQL schemas, PowerSync sync rules, or authentication flows.
- Redesigning core ITSM workflows, navigation hierarchy, or ticket lifecycle rules.
- Replacing `@tanstack/react-virtual` in `TicketList` (fixed-height virtualized rows stay).
- Adding a runtime CSS-in-JS library or external CDN font/icon dependencies.

### Anti-Goals (Failure Conditions)
- **Bundle boundary leak**: Importing anything from `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite` into `web/src/components/ui/`, `web/src/shared/`, `web/src/auth/`, or `web/src/portal/`. `bundle-isolation.test.ts` must continue to pass strictly.
- **Sluggish local-first UX**: Adding artificial animations, spinners, or skeleton shimmers to 0ms OPFS SQLite reads, queue switches, `j`/`k` row movement, tab switches, or inline filters.
- **Broken keyboard shortcuts**: Allowing global single-key shortcuts (`c`, `/`, `j`, `k`, `Enter`) to misfire while a Radix `Dialog`, `AlertDialog`, `Select`, `DropdownMenu`, or `CommandDialog` is open.
- **Lost conflict alerts**: Auto-dismissing `ConflictToast` (`409` sync collisions) on a timer or hiding server vs. client conflict values.
- **Theme-broken portals**: Rendering Radix portaled menus/dialogs outside `[data-workspace]` so they lose workspace-specific surface/radius/focus-ring tokens.
- **Mixed old/new UI**: Leaving half the screens on legacy `.ops-*` / `.portal-*` stylesheets.

---

## 3. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
|---|---|---|---|
| **A. Full migration to Tailwind CSS v4 + shadcn/ui (Radix UI + `cmdk` + Lucide)** | Install Tailwind v4 (`@tailwindcss/vite`), build `web/src/components/ui/` on Radix UI + `cmdk` + `lucide-react`, map `DESIGN.md` tokens into CSS variables, migrate all ~20 components, and strip `styles.css` down to fonts, tokens, and minimal base utilities. | **Pros:** Best visual polish, interaction feel, and accessibility consistency across every control (`Select`, `Dialog`, `Command`, `DropdownMenu`, `Table`, `Tabs`); eliminates 3,000+ lines of legacy CSS; mature Vitest/jsdom testing patterns.<br>**Cons:** Requires updating existing tests that interact with `<select>`/`<dialog>` directly; adds a modest footprint of Radix primitives to Requester Portal (still zero WASM/PowerSync). | **Selected** |
| **B. Full migration to Tailwind CSS v4 + shadcn/ui (Base UI)** | Same architecture as A, but built on `@base-ui/react` primitives instead of Radix UI. | **Pros:** Modern single-package primitive architecture with good React 19 alignment.<br>**Cons:** Less battle-tested Vitest/jsdom testing ecosystem and `cmdk` integration patterns compared to Radix UI, increasing migration friction. | Rejected |
| **C. Hybrid Tailwind CSS v4 + native `<select>` / `<dialog>` wrappers** | Upgrade buttons, cards, tables, and command palette with shadcn/ui, but leave forms/filters on styled native `<select>` and `<dialog>`. | **Pros:** Smaller bundle impact on Portal and fewer test changes.<br>**Cons:** Native `<select>` popups keep inconsistent OS-default rendering, leaving the primary visual and interaction complaints only half-solved. | Rejected |

---

## 4. Technical Architecture & Design

### 4.1 Tooling, Aliases & Dependencies (`web/`)

- **Tailwind CSS v4**:
  - Install `tailwindcss` and `@tailwindcss/vite`, registering `tailwindcss()` in `web/vite.config.ts` alongside `react()`.
  - Install `tw-animate-css` for subtle floating-chrome entrance/exit transitions (gated by `prefers-reduced-motion`).
- **shadcn/ui Utilities & Primitives**:
  - Add `clsx`, `tailwind-merge`, `class-variance-authority`, `lucide-react`, `cmdk`, and the needed Radix UI primitives (builder's call whether to install unified `radix-ui` or scoped `@radix-ui/react-*` packages, provided Vite tree-shakes cleanly and `web/package-lock.json` is kept in sync for `npm ci` in `web/Dockerfile`).
  - Configure `@/*` -> `./src/*` path alias in both `web/tsconfig.json` (`paths`) and `web/vite.config.ts` (`resolve.alias`).
  - Add `web/components.json` configured for Vite (`rsc: false`, `tsx: true`, `tailwind.cssVariables: true`, `iconLibrary: "lucide"`, aliases under `@/components/ui` and `@/lib/utils`).
  - Create `web/src/lib/utils.ts` exporting `cn(...inputs: ClassValue[])` with JSDoc.

### 4.2 Dual-Workspace & Light/Dark Theme Token Layer (`web/src/styles.css`)

`web/src/styles.css` is refactored from a 3,100-line component stylesheet into a concise, structured foundation:

1. **Self-hosted Variable Fonts**: Keep `@font-face` declarations for `Inter Variable` and `JetBrains Mono Variable` from `web/src/assets/fonts/` (no external CDN fonts).
2. **Tailwind v4 Entry & Dark Mode Variant**:
   ```css
   @import "tailwindcss";
   @import "tw-animate-css";

   @custom-variant dark (&:where([data-theme=dark], [data-theme=dark] *));
   ```
3. **Semantic Token Mapping (`@theme inline`)**:
   - Map shadcn/ui tokens (`--color-background`, `--color-foreground`, `--color-card`, `--color-card-foreground`, `--color-popover`, `--color-popover-foreground`, `--color-primary`, `--color-primary-foreground`, `--color-secondary`, `--color-secondary-foreground`, `--color-muted`, `--color-muted-foreground`, `--color-accent`, `--color-accent-foreground`, `--color-destructive`, `--color-destructive-foreground`, `--color-border`, `--color-input`, `--color-ring`, `--color-sidebar`, `--color-sidebar-foreground`, `--color-sidebar-accent`, `--color-sidebar-accent-foreground`, `--color-sidebar-border`, `--radius-sm/md/lg/xl`, `--font-sans`, `--font-mono`) via `@theme inline` so utility classes resolve dynamically against runtime CSS custom properties.
   - Define the base OKLCH light palette in `:root`, dark overrides in `html[data-theme="dark"]` AND `@media (prefers-color-scheme: dark)` (for `html:not([data-theme="light"])` pre-hydration fallback — including elevation shadow tokens so the existing token-integrity & dark-fallback guarantees hold).
   - Scope workspace-specific semantic variables on `[data-workspace="ops"]` and `[data-workspace="portal"]`:
     - **`ops` workspace**: Cool slate canvas (`oklch(0.965 0.006 250)` light / `oklch(0.155 0.014 252)` dark), flat `1px` hairlines, `--radius: 0.5rem` (`8px` panels, `6px` controls), `--control-height: 2.25rem` (`36px`), `--focus-ring-width: 2px`.
     - **`portal` workspace** (used by `/portal/*` and `/login`): Warm paper canvas (`oklch(0.978 0.006 85)` light / `oklch(0.175 0.012 245)` dark), soft card elevation shadow, `--radius: 0.75rem` (`12px` panels, `8px` controls), `--control-height: 2.75rem` (`44px`), `--focus-ring-width: 3px`.
   - Preserve all `kinet` ITSM domain semantic OKLCH triplets (`critical`, `high`, `waiting`, `resolved`, `info`, `problem`, `internal`, `scrim`) as first-class custom properties usable by domain badges, alerts, and comment frames.
4. **Root Workspace Synchronization (Critical for Radix Portals)**:
   - Because Radix `Dialog`, `AlertDialog`, `Select`, `DropdownMenu`, `Tooltip`, and `CommandDialog` render via React Portals directly under `document.body`, the active route shell (`OpsApp`, `PortalApp`, `LoginPage`, and `SessionLoading`) MUST synchronize `document.documentElement.dataset.workspace = 'ops' | 'portal'` via a small shared hook (`useWorkspaceTheme('ops' | 'portal')` in `web/src/shared/theme.ts`) in addition to setting `data-workspace` on the root wrapper element. This guarantees portaled overlays always receive the active workspace's surface, border, radius, and focus-ring tokens.
5. **Minimal Non-Utility CSS Kept**:
   - Global `@media (prefers-reduced-motion: reduce)` collapse rule.
   - Accessible `.skip-link` reveal-on-focus helper.
   - `@container` responsive grid helpers for fixed-height virtualized `TicketList` rows (`76px`).
   - Tabular numerals (`font-variant-numeric: tabular-nums`) utility / base rules for monospace keys and counters.

### 4.3 Reusable shadcn/ui Primitives (`web/src/components/ui/`)

All files under `web/src/components/ui/` are strictly workspace-agnostic and **must never import** from `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite`.

Core primitive set:
- **Forms & Actions**: `button.tsx`, `input.tsx`, `textarea.tsx`, `label.tsx`, `select.tsx`, `checkbox.tsx`, `switch.tsx`
- **Layout & Data Display**: `card.tsx`, `badge.tsx`, `alert.tsx`, `separator.tsx`, `skeleton.tsx`, `table.tsx`, `tabs.tsx`
- **Overlays & Navigation**: `dialog.tsx`, `alert-dialog.tsx`, `dropdown-menu.tsx`, `tooltip.tsx`, `command.tsx`

Key primitive rules:
- **Workspace-aware density**: Interactive form controls (`Button`, `Input`, `SelectTrigger`) support size variants (`default`, `sm`, `compact`, `icon`) and default height driven by `var(--control-height)` so Portal automatically gets comfortable `44px` controls and Ops gets crisp `36px` controls without duplicating markup.
- **Radix `Select` empty-value sentinel**: Radix `SelectItem` rejects `value=""`. Any filter or optional field whose domain state uses `""` (for `"All"`, `"Unassigned"`, `"— Select —"`, etc.) translates at the UI boundary via a dedicated non-empty sentinel constant (e.g. `SELECT_EMPTY_VALUE = '__empty__'`) without altering underlying React state types, SQLite queries, or REST payloads.
- **Accessible focus rings**: Every interactive primitive uses `:focus-visible` (`focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2` or workspace-aware ring width), and clipped scroll containers use inset focus rings so rings are never clipped.
- **0ms local motion contract**: Tabs, list rows, and inline state switches have zero transition delay. Dialogs, popovers, and dropdowns use subtle `<= 150ms` transitions that collapse to `0ms` under `prefers-reduced-motion: reduce`.
- **Documentation comments**: Every exported component, prop interface, and helper carries JSDoc (`/** ... */`) per `AGENTS.md`.

### 4.4 Shared Domain Primitives (`web/src/shared/DesignPrimitives.tsx`)

- **`KineticLogoMark`**: Retained as the inline geometric SVG responding to CSS theme custom properties.
- **`ThemeToggle`** *(design call)*: Upgraded from a raw `<select>` to a shadcn/ui `DropdownMenu` with `DropdownMenuRadioGroup` (`System (Light/Dark)`, `Light`, `Dark`) and Lucide `Sun` / `Moon` / `Monitor` icons, displaying the current selection cleanly and preserving `kinet.theme` persistence, cross-tab `storage` sync, `html[data-theme]`, and `<meta name="color-scheme">`.
- **`StatusPill`, `PriorityBadge`, `TicketTypeBadge`, `RoleBadge`, `UserStatusBadge`**: Rebuilt on shadcn `Badge` using `kinet` OKLCH semantic tokens and crisp monochrome `lucide-react` icons (`aria-hidden="true"`) replacing raw Unicode glyphs, while preserving exact CVD non-color distinctiveness (`data-status-slot`, `data-priority-tier`, readable text labels separated from `aria-hidden` icons, and neutral fallback for admin-created custom options).
- **`useDelayedPending`**: Preserved (`200ms` threshold). Raw `<progress>` elements are replaced with accessible `Skeleton` placeholders or subtle `Loader2` (`animate-spin`) indicators with `role="status"` / `aria-busy`.

### 4.5 Screen-by-Screen Migration Specification

#### A. App Shell & Authentication (`web/src/App.tsx`, `web/src/auth/LoginPage.tsx`)
- `SessionLoading`: Centered calm card/stack on `portal` workspace with `KineticLogoMark`, wordmark, and subtle animated spinner (`aria-label` preserved).
- `LoginPage`: Centered shadcn `Card` (`max-w-[26rem]`) on warm `portal` canvas; top bar or card header with `KineticLogoMark` + `ThemeToggle`; `Label` + `Input` fields with `44px` height, inline password visibility toggle `Button` (`Eye` / `EyeOff`, `aria-pressed`, `aria-controls`), inline field errors with `aria-invalid` / `aria-describedby`, `Alert` (`variant="destructive"`, `role="alert"`) for sign-in failures, primary full-width submit `Button`, and clean quick-fill demo account `Button`s when `/demo.json` is present.

#### B. Requester Portal (`web/src/portal/*`)
- **`PortalApp.tsx`**: Top navigation `<header>` with `KineticLogoMark`, `RoleBadge`, signed-in user info, `ThemeToggle`, `Button` (`variant="outline"`) for `Sign Out`, `.skip-link` to `#portal-main`, and page intro header.
- **`PortalTicketList.tsx`**: `Card` panel with count badge (`tabular-nums`) and `New Request / Inquiry` primary `Button`; error `Alert` with `Retry` button; delayed `Skeleton` list while loading; reassuring empty state with primary/secondary CTA; tactile interactive ticket row cards displaying monospace ticket key, `TicketTypeBadge`, `StatusPill`, `PriorityBadge`, wrapping title, and updated timestamp.
- **`PortalCreateTicket.tsx`**: Centered `Card` (`max-w-[44rem]`), 2-column grid for `Ticket Type` and `Priority` using shadcn `Select`, full-width `Input` (`Title`) and `Textarea` (`Description`), dynamic `<fieldset>` rendering active `requester_visible` schema fields with shadcn `Input`/`Textarea`/`Select`/`Checkbox`, validation `Alert`, and right-aligned `Cancel` / `Submit Ticket` buttons.
- **`PortalTicketDetail.tsx`**: Top action bar with `Back to My Tickets` (`ArrowLeft`) and conditional `Cancel Ticket` (`variant="destructive"`) shown only in initial open status; ticket header `Card` with key/badges/title/description and clean `<dl>` metadata grid (omitting empty values); conversational public-only comment thread; `waiting_on_requester` informational `Alert` and green status confirmation `Alert` (`role="status"`); reply `Textarea` + submit `Button`, or calm closed notice `Alert` when ticket is closed.

#### C. Operator Workbench Core (`web/src/ops/*`)
- **`OpsApp.tsx`**: Compact `ops` `<header>` wrapped in `TooltipProvider`: `KineticLogoMark`, `RoleBadge`, PowerSync connection status pill with Lucide icon + explicit label (`Connected`, `Syncing`, `Connecting`, `Offline Ready`), `CommandPalette` trigger `Button` displaying `Ctrl+K` `<kbd>` hint, `+ New Ticket` primary `Button`, `ThemeToggle`, and `Sign Out` `Button`.
- **`TicketSidebar.tsx`**: Structured `<aside>` with `Queues`, `History`, and admin-only `Administration` sections separated by shadcn `Separator`; each nav item uses consistent hover/active styling, `3px` inline-start active accent bar (`aria-current="page"`), monospace prefix chip (`ALL`, `INC`, `CHG`, `INQ`, `PRB`, `REL`, `REQ`, `ARC`, etc.), and right-aligned `tabular-nums` live count.
- **`WorkspaceTabs.tsx`**: Preserve the custom WAI-ARIA tabbed workspace engine (pinned `Ticket List` tab + closable detail tabs, roving `tabindex`, `ArrowLeft`/`ArrowRight`/`Home`/`End`, `Delete`/`Backspace`, middle-click close, `Alt+W`, adjacent focus recovery) and restyle it completely with Tailwind utilities, active `3px` bottom accent bar, crisp Lucide `X` close `Button`s, and horizontal overflow scrolling without focus-ring clipping.
- **`TicketList.tsx`**: Keep `@tanstack/react-virtual` fixed `76px` row height, `j`/`k`/`Enter` keyboard navigation, and `@container` responsive layout. Upgrade the filter toolbar to shadcn `Input` (with `Search` icon and `/` shortcut hint), shadcn `Select` dropdowns for Type (when not hidden), Status, Priority, and Assignee, plus `Clear filters` ghost/outline `Button`. Upgrade rows with sharp selection border bar, hover surface tint, monospace keys, and badges.
- **`TicketDetail.tsx`, `TicketDetailsFields.tsx`, `SuggestionChip.tsx`**:
  - Upgrade metadata header & edit controls (`Status`, `Priority`, `Assignee`, `Title`, `Description`, `Reopen` button) to shadcn `Input`, `Textarea`, `Select`, and `Button`s while preserving 0ms optimistic local SQLite writes.
  - Upgrade `TicketDetailsFields` across all 7 field kinds (`text`, `textarea`, `select`, `multi_select`, `number`, `datetime`, `boolean`) using shadcn `Input`, `Textarea`, `Select`, `Checkbox`, `Label`, and `Badge` (for inactive historical fields).
  - Upgrade `SuggestionChip` to a compact accent-tinted inline banner with Lucide `Sparkles` icon, tabular confidence percentage, and `Accept` / `Dismiss` `Button`s.
  - Upgrade Linked Tickets (link-type `Select`, target search `Input` + candidate list, unlink `Button`s), Comment Composer (mode-reactive `Public` / `Internal` visibility switcher with `Globe` / `Lock` icons + amber internal tint border), Comment Cards (with inline edit mode), and on-demand Audit History section (`Skeleton` loading + structured monospace diff blocks).
- **`CreateTicketModal.tsx`**: Migrate from native `<dialog>` to shadcn `Dialog` (`DialogContent`, `DialogHeader`, `DialogTitle`, `DialogDescription`, `DialogFooter`), retaining all dynamic schema field behavior, external vs. existing requester toggle (`Checkbox`/`Switch`), validation `Alert`, and auto-focus on the Title input on open.
- **`CommandPalette.tsx`**: Migrate from native `<dialog>` to shadcn `CommandDialog` (`cmdk` + Radix `Dialog`) with `shouldFilter={false}` so existing instant local SQLite candidate search (`querySyncedTicketCandidates`) + action filtering (`New <Type>`, `Archive Search`, admin `Users` / `Ticket Fields`) continues with 0ms latency while gaining `cmdk`'s accessible combobox/listbox keyboard navigation, icons, and polished visual hierarchy. Retain `Ctrl+K` / `Cmd+K` global toggle.
- **`ConflictToast.tsx`** *(design call)*: Retain the persistent, never-auto-dismissed `409` sync collision / rejection notification behavior, `aria-live="assertive"`, server-vs-client diff list, focus handoff on dismiss, and `suppressed` prop. Replace browser top-layer `popover="manual"` with a fixed-position viewport region at `z-40` (strictly below Radix modal/overlay layers at `z-50`) styled with shadcn `Card`/`Alert` surface tokens, Lucide `AlertTriangle` / `X` icons, and a compact `Dismiss` `Button`. Dropping `popover="manual"` avoids a top-layer inversion bug where a top-layer toast would float on top of Radix `Dialog`/`AlertDialog` overlays (such as `UserManagementDialogs`) while Radix's modal pointer-events lock makes the toast's `Dismiss` button unclickable.

#### D. Operator Workbench Secondary & Admin Views
- **`ArchiveSearchView.tsx`**: Search form toolbar using shadcn `Input`, `Select` (Type, Status, Priority, Assignee), `Checkbox` (`Include archived`), and `Button` (`Search` / `Reset`); delayed `Skeleton` state; error `Alert`; result list rows + pagination bar; read-only `TicketDetail` preview pane with `Reopen` CTA.
- **`UserManagementView.tsx` & `UserManagementDialogs.tsx`**:
  - Filter toolbar with shadcn `Input`, `Select` (Role, Status), `Search` / `Reset` / `New User` `Button`s.
  - Data table built on shadcn `Table` (`TableHeader`, `TableBody`, `TableRow`, `TableHead`, `TableCell`) with sticky header, monospace email cells, `(You)` badge, `RoleBadge`, `UserStatusBadge`, action `Button`s (`Edit`, `Reset Password`, `Activate`/`Deactivate`), and pagination footer.
  - Migrate `CreateUserDialog`, `EditUserDialog`, `ResetPasswordDialog` to shadcn `Dialog`, and `ToggleUserActiveDialog` to shadcn `AlertDialog` (or `Dialog` with destructive confirmation styling and explicit self-session-revocation warning `Alert`), preserving busy-state close guards and accessible form validation.
- **`FieldCustomizationView.tsx`** *(design call)*:
  - Preserve the existing inline workflows (consistent with Non-Goals): left column hosts the field list with inline collapsible **Add Custom Field** and per-field **Edit** forms, system/required/requester-visible/inactive `Badge`s, Lucide `ArrowUp` / `ArrowDown` reorder `Button`s, and direct **Deactivate / Reactivate** and **Delete** action buttons; right column manages selectable options (including `Initial`, `Reopen Target`, and `Closed` workflow flags for `status` fields) for the selected field.
  - Upgrade scope selector bar (`Global` + 6 ITSM ticket types) to consistent `Button` pills (`aria-pressed`), `Fields` / `Schema Audit Log` to shadcn `Tabs`, all form inputs/selects/checkboxes to shadcn/ui primitives, feedback/error banners to shadcn `Alert`, and the `Schema Audit Log` tab to shadcn `Card` / `Table` rows with recessed monospace `<pre>` JSON diffs and pagination.

### 4.6 Keyboard Shortcut & Test Infrastructure Adjustments

1. **Keyboard Shortcut Guard (`web/src/ops/ticketFieldMeta.ts`)**:
   - Update `isEditableKeyboardTarget(target)` to return `true` whenever `target` is inside any open Radix overlay or menu (`[role="dialog"]`, `[role="alertdialog"]`, `[role="listbox"]`, `[role="menu"]`, `[data-slot="dialog-content"]`, `[data-slot="select-content"]`, `[data-slot="dropdown-menu-content"]`), AND also guard global single-key listeners (`c`, `/`, `j`, `k`) when `document.querySelector('[role="dialog"], [role="alertdialog"], dialog[open]')` is present so shortcuts never fire while a modal is open even if focus momentarily rests on `document.body`.
   - Remove the now-unused `syncModalDialogOpen` helper once all native `<dialog>` usages are replaced by shadcn `Dialog` / `AlertDialog`.
2. **Vitest / jsdom Setup (`web/src/test-setup.ts`)**:
   - Register a lightweight setup file in `web/vite.config.ts` (`test.setupFiles`) providing safe jsdom polyfills required by Radix UI & `cmdk`: `ResizeObserver` stub, `Element.prototype.hasPointerCapture` / `setPointerCapture` / `releasePointerCapture`, and `Element.prototype.scrollIntoView` fallback.
3. **Test Suite Synchronization**:
   - Update all affected unit & component tests across `web/src/auth/__tests__/`, `web/src/shared/__tests__/`, `web/src/portal/__tests__/`, and `web/src/ops/__tests__/` in the same change.
   - Update `designPrimitives.test.tsx`'s token-integrity assertions to verify the refactored Tailwind v4 `styles.css` (zero dangling `var(...)` references, light/dark + fallback shadows, `ThemeToggle` dropdown/radio interaction, accessible semantic badges).
   - Verify `bundle-isolation.test.ts` passes after `npm run build`.
4. **Documentation Synchronization**:
   - Update `DESIGN.md` to document the Tailwind CSS v4 + shadcn/ui + Lucide architecture, unified Radix overlay layering (`z-40` persistent toast tray below `z-50` Radix dialogs/popovers replacing `<dialog>`/`popover="manual"`), and workspace root token propagation.
   - Update `AGENTS.md` (Frontend stack / Design system section) so future contributors follow Tailwind CSS v4 + shadcn/ui conventions.
   - Update the bilingual Docusaurus manual (`website/docs/` and `website/i18n/ja/docusaurus-plugin-content-docs/current/`) per `AGENTS.md`'s stack/UI-change policy (including `guides/operator-workbench.md` sync status badge descriptions and `architecture/overview.md` frontend stack summary), and verify `cd website && npm run build` passes across both locales.

---

## 5. Decisions Made & What's Left to the Builder

### Settled in Design
- Full-app scope across `/login`, `/portal/*`, and all `/ops/*` views.
- Approach A: Tailwind CSS v4 (`@tailwindcss/vite`) + shadcn/ui (Radix UI + `cmdk` + Lucide), dismantling legacy `styles.css` component rules.
- Preserve `DESIGN.md`'s dual workspace aesthetics (`ops` vs `portal`), OKLCH light/dark palette, CVD non-color cues, 0ms local-first responsiveness, keyboard shortcuts, persistent `ConflictToast`, and Portal bundle isolation.
- Synchronize `data-workspace` on `document.documentElement` so Radix portaled overlays inherit workspace tokens.
- Upgrade `ThemeToggle` to shadcn `DropdownMenu` with radio items and Lucide icons *(designer's call for user confirmation)*.
- Keep `FieldCustomizationView`'s existing inline create/edit forms and direct Deactivate/Reactivate/Delete actions rather than redesigning them into modals *(designer's call consistent with Non-Goals)*.
- Move `ConflictToast` from `popover="manual"` top-layer to a fixed `z-40` region below `z-50` Radix modals to avoid top-layer/modal pointer-events conflicts *(designer's call)*.
- Include bilingual manual site updates (`website/docs/` & `website/i18n/ja/`) and `cd website && npm run build` per `AGENTS.md`.

### Left to the Builder
- Choosing between the unified `radix-ui` package vs. individual `@radix-ui/react-*` packages (whichever integrates cleanly with the latest shadcn CLI and Vite tree-shaking).
- Exact Lucide icon selection per status semantic slot (`initial`, `active`, `waiting`, `resolved`, `closed`) and priority tier (`critical`, `high`, `medium`, `low`, `custom`), provided each icon is monochrome `currentColor`, `aria-hidden="true"`, and visually distinct under grayscale/CVD.
- Exact Tailwind utility class composition and responsive breakpoint tuning within the `DESIGN.md` layout constraints.
- Migration wave ordering during implementation (recommended: tooling & tokens -> `components/ui` -> `DesignPrimitives` & `LoginPage` -> `Portal*` -> `Ops` core -> `Ops` admin/archive -> legacy CSS removal -> docs & full verification).
