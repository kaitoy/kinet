# kinet Design System (`DESIGN.md`) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Author a root-level `DESIGN.md` in English establishing `kinet`'s design system from scratch — with machine-readable YAML tokens, workspace-tailored sub-themes for `/ops/*` and `/portal/*`, verified WCAG 2.1 contrast and CVD-safe non-color rules, layout/component guidelines, and explicit Do/Don't rules — without altering existing application code.

**Architecture:** A single authoritative root `DESIGN.md` structured comparably to `kaitoy/a2flow`'s `DESIGN.md` (YAML token frontmatter followed by specification sections). The token system pairs a shared brand core (flat solid cobalt accent anchored to `assets/img/logo.svg`, self-hosted `Inter` + `JetBrains Mono` variable WOFF2 with zero-download system CJK fallback, and dynamic-schema semantic status/priority/severity slots) with two CSS workspace sub-themes (`data-workspace="ops"` crisp flat Precision Triage vs. `data-workspace="portal"` warm approachable Calm Guidance across `data-theme="light" | "dark"`).

**Tech Stack:** Markdown + YAML frontmatter, CSS Custom Properties (`@layer reset, base, components`, `@container`, `oklch()` sRGB-in-gamut color tokens, native `<dialog>` and `popover="manual"`), PowerShell WCAG 2.1 & sRGB gamut verification.

**Spec:** `docs/superpowers/specs/2026-12-09-kinet-design-system-design.md`

## Global Constraints

- All documentation and commit messages must be written in **English** (`AGENTS.md`).
- **Specification only (Issue #14):** Do **not** modify any existing files under `web/`, `crates/`, `infra/`, `scripts/`, or `assets/`. Only `DESIGN.md` (and `docs/superpowers/` spec/plan files) may be added.
- Do **not** copy `kaitoy/a2flow`'s visual theme (no teal accent, no aurora washes, no frosted glass chrome, no rotating conic live-edge glow, no Mission Control wallboard) and do **not** copy IBM Carbon Design System.
- **Architectural UI boundary (`AGENTS.md`):** `/portal/*`, `/login` (`web/src/auth/`), and `web/src/shared/` must never import from `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite`. Sub-theming and shared visual primitives operate through pure CSS custom properties and `@layer components` selectors.
- Every `oklch(L C H)` color token in YAML frontmatter must lie strictly inside the sRGB gamut (`r, g, b` linear values within `[0, 1]`), with `colors.light` and `colors.dark` exposing identical token key sets.
- Minimum verified WCAG 2.1 contrast ratios across both `light` and `dark` themes and both `ops` and `portal` sub-themes: `>= 7.0:1` (AAA) for primary and secondary ink on surfaces, `>= 4.5:1` (AA) for muted ink on primary/subtle/recessed surfaces and all semantic badge text on badge backgrounds, and `>= 3.0:1` (WCAG 1.4.11) for strong input borders and focus rings.
- Never rely on color alone for ticket status, priority, severity, ticket type, sync connection state, or comment visibility (`public` vs. `internal`); every state must pair color with an explicit geometric glyph/prefix and text label.
- Local OPFS SQLite reads, queue filtering, tab switching, and `j`/`k` row navigation in `/ops/*` must have `0ms` transition delay; all non-zero transitions must collapse under `@media (prefers-reduced-motion: reduce)`.

## Review Focus

- **Light/Dark YAML token key asymmetry:** A key defined in `colors.light` missing or renamed in `colors.dark` breaks theme switching -> verified mechanically in Task 1 Step 3.
- **Out-of-gamut `oklch()` or sub-4.5:1 muted text on subtle/recessed surfaces:** High-lightness tints clipping sRGB or `ink-muted` failing AA when placed on `ops-surface-recessed` / `portal-surface-subtle` -> verified mechanically in Task 1 Step 3.
- **Unmapped admin-customized schema options:** Runtime-created custom statuses, priorities, or detail `select` options (plus deactivated historical values) lacking deterministic visual fallback -> pinned by the 5-slot lifecycle table, 4-tier urgency table, and neutral `•` fallback rule in Task 2.
- **Bundle-isolation breach via shared component guidance:** Guidance accidentally recommending shared React components inside `web/src/ops/` for Portal forms/badges -> pinned by explicit CSS-token boundary rules and Do/Don't checks in Task 2.
- **Broken links/anchors or out-of-scope file edits:** Internal `#anchor` links or relative repo links (`assets/img/logo.svg`, `web/src/styles.css`, `AGENTS.md`) failing to resolve, or accidental edits under `web/` -> verified mechanically in Task 2 Step 2.

---

### Task 1: Author `DESIGN.md` YAML Token Frontmatter and Foundation Sections

**Files:**
- Create: `DESIGN.md` (YAML frontmatter + Sections 1–5: Brand & Visual Philosophy, Color System, Typography, Layout/Spacing/Responsive, Surfaces/Shapes/Elevation)

**Interfaces:**
- Produces in `DESIGN.md`:
  - YAML frontmatter keys: `name: kinet`, `themes: [light, dark]`, `workspaces: [ops, portal]`, `colors` (`light`, `dark`), `typography`, `rounded`, `spacing`, `surfaces`, `motion`.
  - Workspace alias CSS contract: `[data-theme="light" | "dark"]` on `<html>` + `[data-workspace="ops" | "portal"]` on shell root binding `--color-canvas`, `--color-surface`, `--color-surface-raised`, `--color-surface-subtle`, `--color-surface-recessed`, `--color-border`, `--color-border-strong`, `--color-ink`, `--color-ink-secondary`, `--color-ink-muted`, `--radius-control`, `--radius-panel`, `--control-height`, `--shadow-panel`.
  - Foundation section anchors consumed by Task 2 cross-references: `#brand--visual-philosophy`, `#color-system`, `#typography`, `#layout-spacing--responsive-behavior`, `#surfaces-shapes--elevation`.

- [ ] **Step 1: Write failing verification check for `DESIGN.md` frontmatter, token symmetry, sRGB gamut, and WCAG contrast**

Run a PowerShell check expecting `DESIGN.md` to exist at repo root with `---` frontmatter, symmetric `light`/`dark` color keys, in-gamut `oklch()` values, and passing contrast pairs:
Run: `powershell -NoProfile -Command "if (-not (Test-Path 'DESIGN.md')) { throw 'DESIGN.md missing' }"`
Expected: FAIL (`DESIGN.md missing`).

- [ ] **Step 2: Author YAML frontmatter and Sections 1–5 in `DESIGN.md`**

Create `DESIGN.md` containing:
1. **YAML frontmatter**:
   - `name: kinet`, `themes: [light, dark]`, `workspaces: [ops, portal]`.
   - `colors.light` and `colors.dark` with identical keys covering:
     - `ops` sub-theme neutrals (`ops-canvas`, `ops-surface`, `ops-surface-raised`, `ops-surface-subtle`, `ops-surface-recessed`, `ops-border`, `ops-border-strong`, `ops-ink`, `ops-ink-secondary`, `ops-ink-muted`).
     - `portal` sub-theme neutrals (`portal-canvas`, `portal-surface`, `portal-surface-raised`, `portal-surface-subtle`, `portal-surface-recessed`, `portal-border`, `portal-border-strong`, `portal-ink`, `portal-ink-secondary`, `portal-ink-muted`).
     - Shared cobalt interactive accent (`accent`, `accent-hover`, `on-accent`, `accent-soft`, `accent-border`, `on-accent-soft`, `focus-ring`).
     - Semantic status, priority/severity, ticket-type, internal-note, and danger tokens (`critical-bg`/`critical-border`/`critical-fg`, `danger`, `danger-hover`, `on-danger`, `high-bg`/`high-border`/`high-fg`, `waiting-bg`/`waiting-border`/`waiting-fg`, `resolved-bg`/`resolved-border`/`resolved-fg`, `info-bg`/`info-border`/`info-fg`, `problem-bg`/`problem-border`/`problem-fg`, `internal-surface`, `internal-border`, `scrim`), using the Spec Section 5.3 sRGB-verified `oklch()` values.
   - `typography` scale (`ops-h1`, `portal-h1`, `h2`, `h3`, `body-ops`, `body-portal`, `input-portal`, `list-compact`, `label-ops`, `label-portal`, `mono-key-lg`, `mono-key`, `mono-meta`, `badge`) specifying `Inter` and `JetBrains Mono`.
   - `rounded` (`xs: 0.25rem`, `ops-control: 0.375rem`, `ops-panel: 0.5rem`, `portal-control: 0.5rem`, `portal-panel: 0.75rem`, `full: 9999px`).
   - `spacing` (`unit: 0.25rem`, `ops-sidebar-width: 15rem`, `ops-max-width: 104rem`, `ops-gutter: 0.875rem`, `ops-panel-padding: 1rem`, `ops-control-height: 2.25rem`, `ops-control-compact-height: 1.75rem`, `ops-row-height: 4.5rem`, `portal-max-width: 60rem`, `portal-form-max-width: 44rem`, `auth-card-max-width: 26rem`, `portal-gutter: 1.25rem`, `portal-card-padding: 1.5rem`, `portal-control-height: 2.75rem`, `touch-control-height: 3.25rem`, `stack-xs: 0.25rem`, `stack-sm: 0.5rem`, `stack-md: 0.75rem`, `stack-lg: 1.25rem`).
   - `surfaces` (`hairline: 1px solid var(--color-border)`, `field-border: 1px solid var(--color-border-strong)`, `active-rail: 3px solid var(--color-accent)`, `conflict-rail: 4px solid var(--color-danger)`, `ops-shadow-panel: none`, `portal-shadow-panel`, `shadow-toast`, `shadow-dialog`).
   - `motion` (`duration-instant: 0ms`, `duration-fast: 120ms`, `duration-base: 160ms`, `pending-delay: 200ms`, `ease-standard: cubic-bezier(0.2, 0, 0, 1)`, `ease-exit: cubic-bezier(0.3, 0, 0.8, 0.15)`).
2. **Prose Sections**:
   - `## Brand & Visual Philosophy` (Two Workspaces / One Identity, Precision Triage vs. Calm Guidance, Kinetic K logo usage across `assets/img/logo.svg` & `logo-dark.svg` vs. inline header mark, `data-theme` + `data-workspace` cascade including `/login` under `portal`, and the strict zero-WASM `/portal/*` bundle boundary).
   - `## Color System` (Palette architecture, workspace neutral comparison, single flat cobalt accent, semantic triplets, and a verified WCAG 2.1 contrast ratio reference table for both Light and Dark themes).
   - `## Typography` (Self-hosted `Inter` + `JetBrains Mono` variable WOFF2 font stacks, no external CDN rule, dual-workspace type scale table, mandatory `tabular-nums` contexts, CJK system fallback and `:lang(ja), :lang(zh), :lang(ko)` zero letter-spacing rule).
   - `## Layout, Spacing & Responsive Behavior` (`100dvh` Workbench shell wireframe + `240px` sidebar + tabbed canvas vs. centered `60rem`/`44rem`/`26rem` Portal/Auth document flow, `@container` breakpoints for `ticket-list` and admin tables, `< 900px` single-column collapse, `pointer: coarse` 44–52px hit targets and 16px mobile input floor).
   - `## Surfaces, Shapes & Elevation` (Flat 1px hairline depth in `ops` vs. gently elevated warm cards in `portal`, native `<dialog>` modal layer & backdrop scrim, `popover="manual"` conflict toast top-layer, corner-radius discipline including single-line pill vs. bounded-width chip rules).

- [ ] **Step 3: Run automated YAML token symmetry, sRGB gamut, and WCAG 2.1 contrast verification**

Run a PowerShell verification script parsing `DESIGN.md`'s YAML `colors.light` and `colors.dark` blocks and asserting:
1. `colors.light` and `colors.dark` have identical ordered key sets (0 missing/extra keys).
2. Every `oklch(L C H)` token without alpha is strictly inside sRGB gamut (`InGamut -eq $true`).
3. Contrast assertions all pass (`ops-ink`/`portal-ink` & `*-ink-secondary` on `*-surface` `>= 7.0`; `*-ink-muted` on `*-surface`, `*-surface-subtle`, `*-surface-recessed` `>= 4.5`; `*-border-strong` & `focus-ring` on `*-surface` `>= 3.0`; `on-accent` on `accent` `>= 4.5`; `on-danger` on `danger` `>= 4.5`; all `*-fg` on `*-bg` `>= 4.5`; `ops-ink`/`portal-ink` on `internal-surface` `>= 7.0`).
Expected: PASS (`0 failures`).

---

### Task 2: Author Component Guidelines, Accessibility, Motion, and Do/Don't Sections & Final Verification

**Files:**
- Modify: `DESIGN.md` (append Sections 6–9: Component Guidelines, Accessibility & Legibility, Motion & 0ms-Feel UX, Do's and Don'ts)

**Interfaces:**
- Consumes: Token names, workspace alias variables, and section anchors produced in Task 1.
- Produces: Complete root `DESIGN.md` fulfilling all Issue #14 requirements and acceptance criteria.

- [ ] **Step 1: Author Sections 6–9 in `DESIGN.md`**

Append to `DESIGN.md`:
1. `## Component Guidelines`:
   - **Shared CSS Primitives** (zero cross-bundle JS coupling): Buttons (`primary`, `secondary`, `inline/ghost`, `danger`, `danger-outline`, compact `36px` vs. portal `44px`, fixed-width or non-jumping busy labels), Form Controls & Dynamic Schema Fields (`text`, `textarea`, `select`, `multi_select` checkbox fieldset, `number`, `datetime` ISO-8601 format + hint, tri-state `boolean` select, required `*` indicator + `aria-invalid` error messaging), Status/Priority/Severity/Type Badges (exact 5 lifecycle slots + 4 urgency tiers + custom `•` fallback + 6 type prefixes), Inline Alerts & Status Notices (`form-alert`, `status-banner`), Theme Toggle (`light` / `dark` / `system`).
   - **Operator Workbench (`/ops/*`, `data-workspace="ops"`)**:
     - *App Header & Sync Status Badge*: Compact single-row bar, workspace title, monospace role pill, non-color + text sync badge (`Connected`, `Syncing`, `Connecting`, `Offline Ready`), `New Ticket` (`c`), `Commands (Ctrl+K)`, user identity, `Sign Out`.
     - *Ticket-Type Sidebar (`TicketSidebar`)*: `240px` pane with `Queues` (`ALL` + 6 ITSM prefixes with tabular live counts), `History` (`ARC` Archive Search), and admin-only `Administration` (`USR` Users, `FLD` Ticket Fields), active item `3px` inline-start cobalt rail + `accent-soft` tint.
     - *Tabbed Main Panel (`WorkspaceTabs`)*: WAI-ARIA `tablist` with roving `tabindex`, pinned `Ticket List` tab, closable ticket tabs (`< monospace key > · < truncated title >` + `×` button), `3px` bottom active bar, `ArrowLeft`/`ArrowRight`/`Home`/`End`, `Delete`/`Backspace`/`Alt+W`/middle-click close with adjacent-tab focus restoration.
     - *Virtualized Ticket List (`TicketList`)*: Filter header (`/` search, `Clear`, dynamic Status/Priority/Assignee selects, count + shortcut hint bar), `@tanstack/react-virtual` fixed row height (`72px–76px`), `@container ticket-list (inline-size >= 46rem)` 3-column grid reflow, `j`/`k` highlight (`3px` inset cobalt bar + `accent-soft`) and `Enter` open.
     - *Ticket Detail Form (`TicketDetail`)*: Header badges + inline title/status/priority/assignee controls, `Overview` vs. on-demand `Audit History` sub-tabs, dynamic `TicketDetailsFields`, **Decision API Suggestions** (`SuggestionChip` beneath scalar/detail fields and `Suggested Links` card with `3px` cobalt start border, tabular confidence pill `85%`, `Accept` + `Dismiss`), Linked Tickets list + link builder, Comments thread (`Public` vs. `Internal` lock badge + amber card + mode-reactive composer), read-only Archived state with `Reopen Ticket` action, and Audit field-diff timeline.
     - *Command Palette (`CommandPalette`)*: Native `<dialog closedby="any">` (`Ctrl+K` / `Cmd+K`), instant local SQLite ticket candidate search + workspace/create actions, `ArrowUp`/`ArrowDown`/`Enter`/`Escape`.
     - *Persistent Conflict & Sync Reject Toasts (`ConflictToast`)*: Top-layer `popover="manual"` region (`aria-live="assertive"`), `4px` crimson start rail for `409 Conflict`, explicit `field` / `Server value` / `Your edit` diff list, manual dismiss (never auto-dismissed!) with focus restoration, suppressed while a modal `<dialog>` is open.
     - *Secondary Workbench Views*: `ArchiveSearchView` (explicit server-search toolbar, `Archived` amber pill, master-detail preview + reopen), `UserManagementView` (sticky-header table collapsing to labeled cards `< 46rem`, `(You)` badge, role/active pills, action dialogs), `FieldCustomizationView` (scope switcher, 2-column field list + option/workflow-flag editor, `Schema Audit Log` JSON diff panel).
   - **Requester Portal (`/portal/*`) & Authentication (`/login`) (`data-workspace="portal"`)**:
     - *Login Card (`LoginPage`)*: Centered `26rem` elevated card on warm paper canvas, brand mark, `Show/Hide password` inline toggle (`aria-pressed`), accessible field-level & form-level error alerts.
     - *My Tickets (`PortalTicketList`)*: Centered `60rem` card panel, `New Request / Inquiry` CTA, generous touch-friendly ticket cards showing monospace key, type (`Inquiry`/`Request`), semantic status pill with glyph, priority, title, and human-readable update date, plus friendly empty & retry states.
     - *New Request / Inquiry (`PortalCreateTicket`)*: Guided form (`Inquiry` vs. `Request`), plain-language helper copy, dynamic `requester_visible` fieldset, right-aligned `Cancel` + `Submit Ticket`.
     - *Portal Ticket Detail (`PortalTicketDetail`)*: Prominent status header, conditional `Cancel Ticket` danger-outline button (initial status only), read-only facts grid (`Created`, `Updated`, `Closed`, populated `requester_visible` fields), `Public Comments` thread, and auto-resume notice when replying to a `Waiting on Requester` ticket.
2. `## Accessibility & Legibility`:
   - Keyboard navigation & shortcut reference table (Global, Workbench Tabs, Ticket List, Command Palette, Dialogs, Toasts, Skip Link).
   - Focus ring contract (`:focus-visible` outline width, offset, and `-2px`/`-3px` inset exception for clipped rows/tabs/scroll wrappers).
   - Color-vision-deficiency (CVD) non-color encoding matrix covering Status (5 glyphs), Priority/Severity (4 glyphs + neutral `•`), Ticket Types (6 3-letter prefixes), Comment Visibility (lock + label + border + tint), and Sync Status (glyph + label).
   - Landmarks, live regions (`role="alert"`, `role="status"`, `aria-live="assertive"` on conflict toasts), and form error associations (`aria-invalid` + `aria-describedby`).
3. `## Motion & 0ms-Feel UX`:
   - Core rule: **Local is instant (`0ms`); network is honest (`200ms` threshold); chrome is crisp (`120–160ms`).**
   - Token table, allowed vs. forbidden animations, optimistic vs. REST-bound action feedback, and global `@media (prefers-reduced-motion: reduce)` collapse contract.
4. `## Do's and Don'ts`:
   - Categorized enforceable rules covering Architecture & Bundle Isolation, Sub-Themes & Surfaces, Color & Dynamic Schema Badges, Typography & Density, Accessibility, and Motion.

- [ ] **Step 2: Run mechanical verification of section completeness, markdown links/anchors, and repository scope**

Run a PowerShell verification check asserting:
1. All required headings and anchors exist and every internal `[...](#anchor)` and relative file link in `DESIGN.md` (and `[DESIGN.md](DESIGN.md)` in `AGENTS.md`) resolves cleanly.
2. `git status --porcelain` shows zero modified or untracked files outside `DESIGN.md`, `docs/superpowers/specs/2026-12-09-kinet-design-system-design.md`, and `docs/superpowers/plans/2026-12-09-kinet-design-system.md`.
Expected: PASS.

- [ ] **Step 3: Commit spec, plan, and `DESIGN.md`**

```bash
git add docs/superpowers/specs/2026-12-09-kinet-design-system-design.md docs/superpowers/plans/2026-12-09-kinet-design-system.md
git commit -m "docs: add design spec and implementation plan for kinet design system (#14)"
git add DESIGN.md
git commit -m "docs: add DESIGN.md defining the kinet design system (#14)"
```
