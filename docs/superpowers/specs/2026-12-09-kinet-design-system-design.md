# kinet Design System Specification (`DESIGN.md`) — Design Document (#14)

## 1. Intent & Why

`kinet` is a local-first ITSM ticket management platform serving two distinct audiences from a single-origin React SPA:
1. **IT Operators & Administrators (`/ops/*`)** who spend extended shifts triaging dense ticket queues, editing structured ticket fields, linking incidents/changes/problems/releases, and resolving optimistic-sync conflicts at 0ms perceived latency.
2. **End-User Requesters (`/portal/*`)** who visit occasionally to ask questions (`Inquiry`) or request provisioning/access (`Request`) and check progress without technical clutter.

Today, [web/src/styles.css](../../../web/src/styles.css) contains an ad-hoc light-only stylesheet with hardcoded hex badges, while [AGENTS.md](../../../AGENTS.md) already designates a root-level `DESIGN.md` as the authoritative source of truth for colors, typography, spacing, surfaces, and component styles.

Issue #14 authors that root-level `DESIGN.md` from scratch — structured comparably to `kaitoy/a2flow`'s `DESIGN.md` (machine-readable YAML token frontmatter followed by opinionated architectural prose, component specifications, accessibility rules, and explicit Do/Don't rules), while establishing `kinet`'s own visual identity tailored to its dual-workspace ITSM architecture.

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- Author `DESIGN.md` at the repository root in English.
- Provide complete, machine-readable YAML frontmatter covering `themes` (`light`, `dark`), `workspaces` (`ops`, `portal`), `colors`, `typography`, `rounded`, `spacing`, `surfaces`, and `motion`.
- Define **two workspace-tailored sub-themes** built on a shared brand core:
  - **Operator Workbench (`ops`)**: radical simplicity, high information density, crisp 1px hairline surfaces, cool mineral-slate neutrals, and zero visual noise for multi-hour triage.
  - **Requester Portal & Auth (`portal`)**: high legibility paired with warmth, generous whitespace, softer card geometry, gentle elevation, and clear conversational status cues.
- Specify self-hosted webfont typography (`Inter` + `JetBrains Mono` variable WOFF2 with zero-download system CJK fallback) for deterministic cross-OS glyph disambiguation (`1`/`l`/`I`, `0`/`O`) and tabular alignment.
- Accommodate **runtime-customizable ticket schemas** (`ticket_field_definitions` and `ticket_field_options`) by mapping arbitrary statuses, priorities, and detail select options (such as `severity`) onto fixed semantic slots with **mandatory non-color glyphs/shapes** and a contrast-safe neutral fallback.
- Mathematically verify that all color tokens lie within the sRGB gamut and satisfy WCAG 2.1 contrast thresholds (`>= 4.5:1` AA minimum and `>= 7:1` AAA target for text; `>= 3:1` for input borders, focus rings, and graphical markers) across both `light` and `dark` themes and both sub-themes.
- Document layout, interaction, keyboard navigation, and visual rules for every Operator Workbench, Requester Portal, and Authentication surface, followed by explicit Do / Don't rules.

### Non-Goals
- Modifying existing application code, stylesheets, fonts, or tests under `web/`, `crates/`, `infra/`, or `scripts/` (tracked separately as follow-up UI migration work).
- Adding a user-facing theme-customization or custom-hex picker UI in Admin Field Customization.
- Introducing CSS frameworks (Tailwind, CSS-in-JS) or third-party UI widget libraries where native HTML (`<dialog>`, `popover="manual"`, `@layer`, `@container`) already suffices.

### Anti-Goals
- Never copy `a2flow`'s visual theme (teal accent, aurora background washes, frosted glass chrome, rotating conic "live edge" glow, or Mission Control dark wallboard) or IBM's Carbon Design System.
- Never violate the `/portal/*` bundle isolation boundary (`web/src/ops/__tests__/bundle-isolation.test.ts`): sub-theming and shared visual primitives must operate via pure CSS custom properties and `@layer components` classes (or lightweight `web/src/shared/` helpers free of `@powersync/*`, `@journeyapps/wa-sqlite`, and `web/src/ops/*`).
- Never rely on color alone to communicate ticket status, priority, severity, ticket type, sync state, or comment visibility (`public` vs. `internal`).
- Never add entrance animations, staggered list ripples, or transition delays to local OPFS SQLite reads, queue filtering, tab switching, or `j`/`k` row navigation — 0ms instant response is `kinet`'s signature UX.

## 3. Constraints

1. **CSS Architecture**: `kinet-web` uses plain CSS (`web/src/styles.css`) organized into `@layer reset, base, components`, CSS custom properties, CSS container queries (`@container`), logical properties (`inline-size`, `block-size`, `padding-inline`, `border-inline-start`), native `<dialog>` modals, and `popover="manual"` top-layer toast regions. `DESIGN.md` must specify tokens and rules natively in this model rather than assuming Tailwind utilities.
2. **Air-Gapped & Self-Hosted Deployments**: Many ITSM environments run on internal corporate networks without public internet access. Webfonts (`Inter` and `JetBrains Mono`) must be specified as self-hosted static WOFF2 assets served from the `kinet-web` origin — never fetched from external CDNs at runtime.
3. **Dynamic Schema Compatibility**: Because administrators can create, rename, reorder, and deactivate statuses, priorities, and detail select options at runtime, `DESIGN.md` must define deterministic slot resolution rules (using `is_initial`, `is_closed`, `is_reopen_target`, seeded keys, and a neutral custom-option slot) rather than one-off per-key hardcoded colors.
4. **Logo Continuity**: Existing brand assets ([assets/img/logo.svg](../../../assets/img/logo.svg) and [assets/img/logo-dark.svg](../../../assets/img/logo-dark.svg)) establish the "Kinetic K" geometric emblem in cobalt blue (`#0b57d0` / `#2563eb`) with a cyan forward chevron pulse. `DESIGN.md` keeps cobalt blue as the primary interactive accent (rendered as a flat solid fill on UI controls, reserving gradients strictly for the brand emblem SVG itself).

## 4. Approaches Considered

| Approach | Summary | Trade-offs |
|---|---|---|
| **1. Single Visual Theme + Dual Density** | One cool-slate visual theme shared everywhere; only control heights and font sizes step between Compact (`ops`) and Comfortable (`portal`). | Cohesive and compact token table, but `/portal/*` inherits utilitarian operator chrome and cool mineral surfaces that feel clinical to occasional end-user requesters. |
| **2. Single Uniform Density & Theme** | Identical intermediate sizing (40px controls, 14px body) and surfaces across `/ops/*`, `/portal/*`, and `/login`. | Smallest CSS surface, but compromises both workspaces: wastes vertical space in 50-row operator queues while still feeling technical in the requester portal. |
| **3. Workspace-Tailored Sub-Themes (`ops` vs. `portal`) (Selected)** | Shared brand core (cobalt accent, `Inter` + `JetBrains Mono`, semantic status/priority hues & glyphs) expressed through two distinct workspace sub-themes via `data-workspace="ops" \| "portal"`: crisp, flat, cool-slate high-density **Precision Triage** for `/ops/*`, and warm-paper, gently elevated, spacious **Calm Guidance** for `/portal/*` and `/login`. | Slightly larger token set (workspace surface/radius/spacing/elevation tokens verified across two sub-themes × two color modes), in exchange for uncompromising simplicity & scan speed in `/ops/*` and genuine approachability & readability in `/portal/*`. |

**Selection**: The user selected **Approach 3** because radical simplicity is critical in `/ops/*`, whereas `/portal/*` must optimize for ease of reading and approachability alongside legibility.

## 5. Design Specification Architecture (The How)

### 5.1 Theme & Workspace Sub-Theme Cascade

- **Color mode (`light` / `dark`)** is controlled by `data-theme="light" | "dark"` on `<html>`, persisted in `localStorage` (`kinet.theme`) with fallback to `prefers-color-scheme`.
- **Workspace sub-theme (`ops` / `portal`)** is controlled by `data-workspace="ops" | "portal"` on the route shell root (`.app-shell` / `.auth-layout`):
  - `/ops/*` mounts `data-workspace="ops"`.
  - `/portal/*` and `/login` mount `data-workspace="portal"` (`/login` is the universal front door before user role is known, so it greets all users with the approachable surface).
- **Token resolution**:
  - YAML frontmatter defines explicit tokens for both sub-themes where they diverge (`ops-canvas`, `ops-surface`, `ops-surface-subtle`, `ops-surface-recessed`, `ops-border`, `ops-border-strong`, `ops-ink`, `ops-ink-secondary`, `ops-ink-muted` vs. `portal-*` equivalents; `ops-*` vs. `portal-*` radii, spacing, and shadows) alongside shared tokens (`accent`, `status-*`, `priority-*`, `type-*`, `internal-*`, `danger-*`).
  - In CSS, `[data-workspace="ops"]` and `[data-workspace="portal"]` bind contextual alias variables (`--color-canvas`, `--color-surface`, `--color-surface-subtle`, `--color-surface-recessed`, `--color-border`, `--color-border-strong`, `--color-ink`, `--color-ink-secondary`, `--color-ink-muted`, `--radius-control`, `--radius-panel`, `--control-height`, `--shadow-panel`) so shared form/button/badge primitives adapt automatically to their workspace without duplicating component selectors.

### 5.2 Sub-Theme Character Comparison

| Dimension | Operator Workbench (`data-workspace="ops"`) | Requester Portal & Auth (`data-workspace="portal"`) |
|---|---|---|
| **Design Persona** | **Precision Triage** — crisp, flat, distraction-free instrument | **Calm Guidance** — warm, reassuring, self-explanatory service desk |
| **Canvas & Panels (Light)** | Cool mineral slate canvas (`oklch(0.965 0.006 250)`, `#f0f4f7`) with pure `#ffffff` opaque panels | Warm paper canvas (`oklch(0.978 0.006 85)`, `#f9f8f4`) with pure `#ffffff` cards and warm-stone subtle fills (`#f3f0ea`) |
| **Canvas & Panels (Dark)** | Deep carbon-slate canvas (`oklch(0.155 0.014 252)`) and `#10151c` panels | Soft deep slate canvas (`oklch(0.175 0.012 245)`) and `#151b20` cards with warm off-white ink (`#efece7`) |
| **Resting Elevation** | **Flat (`shadow: none`)** — hierarchy via 1px solid hairlines and surface lightness steps only | **Gentle card elevation** (`shadow-card`) paired with 1px warm hairline border |
| **Corner Radii** | Sharp & technical: `4px` (`xs` badges/prefixes), `6px` (`ops-control` inputs/buttons), `8px` (`ops-panel` panes/dialogs) | Tactile & friendly: `8px` (`portal-control` inputs/buttons), `12px` (`portal-panel` cards), `9999px` (`full` status pills) |
| **Control & Text Density** | `36px` standard control height (`28px` inline actions), `13px–14px` body/list text, `16px` pane padding, `72px` virtualized rows | `44px` control height (`52px` on `pointer: coarse`), `15px` body text (`16px` input text to prevent mobile auto-zoom), `24px` card padding |
| **Container Layout** | Full-viewport `100dvh` app frame (`max-width: 104rem`), `240px` fixed queue sidebar + fluid tabbed workspace | Document-flow centered single column (`max-width: 60rem` for lists/detail, `44rem` for creation form, `26rem` for login card) |

### 5.3 Verified `oklch()` Color Palette & Contrast Targets

All `oklch()` values are verified inside the sRGB gamut (`gamut=True`) so standard sRGB and wide-gamut displays render consistent colors without browser gamut-clipping drift:

- **Primary Accent (Cobalt — solid flat fill only)**:
  - Light: `accent: oklch(0.480 0.170 258)` (`#0b58bb`, `6.71:1` with `#ffffff` `on-accent` and `6.71:1` against `#ffffff` panels), `accent-hover: oklch(0.420 0.160 258)`, `accent-soft: oklch(0.945 0.022 255)` with `on-accent-soft: oklch(0.390 0.130 258)` (`8.30:1`).
  - Dark: `accent: oklch(0.740 0.135 250)` (`#63b0fc`, `8.33:1` with dark `on-accent: oklch(0.170 0.030 255)` `#06101c`, and `7.56:1–7.98:1` against dark panels), `accent-hover: oklch(0.790 0.125 250)`, `accent-soft: oklch(0.265 0.045 254)` with `on-accent-soft: oklch(0.830 0.080 248)` (`9.15:1`).
- **Ink Hierarchy**:
  - Primary ink clears **14.7:1–18.3:1** (AAA).
  - Secondary ink clears **10.1:1–11.1:1** (AAA).
  - Muted metadata ink clears **5.8:1–7.3:1** across primary, subtle, and recessed surfaces (comfortably above 4.5:1 AA).
- **Borders & Focus Rings**:
  - Structural divider border (`border`): quiet 1px hairline separating panes and rows.
  - Interactive field border (`border-strong`): **3.49:1–4.83:1** against panel surfaces (exceeding WCAG 1.4.11 `3:1` non-text contrast so form inputs are unmistakable without hover).
  - Focus indicator (`focus-ring`): `2px` solid `--color-accent` (`3px` on high-contrast/portal) with `2px` offset (or `-2px` inset inside flush virtualized rows and tab strips), clearing `> 6.7:1`.

### 5.4 Dynamic Schema Semantic Slots & Non-Color Differentiation (CVD-Safe)

To support runtime-customizable fields (#20) while guaranteeing color-vision-deficiency (protanopia, deuteranopia, tritanopia, monochromacy) accessibility:

1. **Ticket Lifecycle Statuses (5 Semantic Slots)**:
   Every status pill renders a **tinted background + 1px border + >= 7:1 foreground text + mandatory leading geometric SVG/Unicode glyph**:
   - `initial` (`is_initial = true`, or `new`/`draft`/`planned`): **Hollow circle** (`○`) · Slate-Info (`info-*` tokens).
   - `active` (open non-initial active work: `triaged`, `in_progress`, `submitted`, `scheduled`, `investigating`, `root_cause_identified`, `known_error`, `building`, `ready`, `deploying`, `is_reopen_target = true`, and any custom active open status): **Half-filled circle** (`◐`) · Cobalt Accent (`accent-soft` / `accent-border` / `on-accent-soft`).
   - `waiting` (`waiting_on_requester` / external hold): **Pause bars / clock** (`⏸`) · Warm Amber (`wait-*` tokens, hue `84`).
   - `resolved` (open completion states awaiting closure: `mitigated`, `resolved`, `completed`, `answered`, `fulfilled`, `deployed`): **Checkmark** (`✓`) · Emerald-Teal (`ok-*` tokens, hue `160` — blue-shifted green separated in both hue and chroma from red/amber).
   - `closed` (`is_closed = true`: `closed`, `cancelled`, `rejected`, `rolled_back`, and any custom closed status): **Slash-circle / dash** (`⊘`) · Muted Recessed Neutral (`surface-subtle` / `border` / `ink-muted`).

2. **Priority & Incident Severity (4 Ranked Tiers + Custom Fallback)**:
   To prevent "rainbow queue fatigue" where 50 rows all shout for attention, **only high-urgency exceptions wear chromatic fills**; routine `Medium` and `Low` rows stay neutral ink while every tier carries a distinct directional/geometric glyph:
   - **Tier 1 — Critical (`urgent`, `sev1`, `emergency`)**: **Filled diamond** (`◆`) · Crimson (`crit-*` tokens, hue `22`, `7.60:1` light / `8.83:1` dark) + stronger `1.5px` border.
   - **Tier 2 — High (`high`, `sev2`, `high` risk)**: **Upward triangle/chevron** (`▲`) · Burnt Orange (`high-*` tokens, hue `60`, `7.32:1` light / `9.10:1` dark).
   - **Tier 3 — Medium (`medium`, `sev3`, `normal`)**: **Horizontal bar** (`━`) · Quiet Neutral Surface (`surface-subtle` / `border` / `ink-secondary`).
   - **Tier 4 — Low (`low`, `sev4`, `standard`)**: **Downward triangle/chevron** (`▼`) · Muted Neutral (`surface` / `border` / `ink-muted`).
   - **Custom / Unmapped Option**: **Center dot** (`•`) · Quiet Neutral Surface (guarantees admin-added priority or select options always pass >= 6:1 contrast in light and dark mode).

3. **Six ITSM Ticket Types**:
   - Always identified by their **monospace prefix** (`INC-`, `CHG-`, `INQ-`, `PRB-`, `REL-`, `REQ-`) or explicit label — never by a colored dot alone.
   - Tinted type chips (`type-incident` crimson, `type-change_request` cobalt, `type-inquiry` sky-info, `type-problem` plum-violet `hue 305`, `type-release` emerald-teal, `type-request` warm-amber) use subtle low-chroma washes (`>= 7:1` foreground contrast in both themes).

4. **Comment Visibility (`public` vs. `internal`) & Sync States**:
   - `internal` comments in `/ops/*` render a **Lock glyph + `Internal` badge**, a `3px` warm-amber inline-start accent bar, and a theme-aware amber-tinted card surface (`wait-bg` / dark `oklch(0.235 0.035 82)`) — replacing light-only `#fffbeb`. Selecting `Internal` in the comment composer tints the composer frame immediately before submission.
   - Header sync status pill (`Connected`, `Syncing`, `Connecting`, `Offline Ready`) pairs explicit text with a distinct state glyph (solid dot, rotating sync arrow when active >200ms, hollow dashed ring when offline-ready) — never an unlabeled red/green LED.

### 5.5 Typography (`Inter` + `JetBrains Mono` + System CJK)

- **`--font-sans`**: `'Inter Variable', 'Inter', system-ui, -apple-system, 'Segoe UI', 'Hiragino Sans', 'Yu Gothic UI', 'Meiryo', 'Noto Sans CJK JP', sans-serif` (self-hosted Latin variable WOFF2, `font-display: swap`).
- **`--font-mono`**: `'JetBrains Mono Variable', 'JetBrains Mono', ui-monospace, 'SFMono-Regular', Consolas, monospace` (self-hosted Latin variable WOFF2 with slashed/dotted zero and distinct `1`/`l`/`I`).
- **Mandatory `font-variant-numeric: tabular-nums`** on all ticket keys (`INC-000142`), sidebar queue counters, pagination ranges, timestamps, Decision API confidence pills (`87%`), and user/audit tables so digits never jitter during live PowerSync updates.
- **CJK Legibility Rule**: Never load multi-megabyte CJK webfonts; rely on `lang` attribute + OS CJK fonts, and reset negative/positive `letter-spacing` to `0` under `:lang(ja), :lang(zh), :lang(ko)`.
- **Scale**:
  - Headings: `portal-h1` (`26px/34px`, `700`, `-0.015em`), `ops-h1` (`17px/22px`, `700`, `-0.01em` in compact header), `h2` (`20px/26px` detail/dialog title; `17px/22px` queue title), `h3` (`15px/20px`, `600`).
  - Body: `body-portal` (`15px/24px`, `400`; `16px` inside form inputs), `body-ops` (`14px/20px`, `400`), `list-compact` (`13px/18px`, `400`/`600`).
  - Labels & Metadata: `label-portal` (`14px/20px`, `600`), `label-ops` (`12.5px/16px`, `600`, sentence case — tracked uppercase reserved strictly for short sidebar section headers like `QUEUES` and fixed 3-letter prefix badges `ALL`/`ARC`/`USR`/`FLD`).
  - Monospace Data: `mono-key-lg` (`16px/20px`, `700`), `mono-key` (`13px/18px`, `600`), `mono-meta` (`12px/16px`, `500`), `badge` (`11.5px/16px`, `600`).

### 5.6 Layout, Component, and Motion Guidelines Covered in `DESIGN.md`

`DESIGN.md` will mirror the clarity and section flow of `a2flow`'s `DESIGN.md`, adapted strictly to `kinet`:

1. **YAML Frontmatter** (`name`, `themes`, `workspaces`, `colors.light`, `colors.dark`, `typography`, `rounded`, `spacing`, `surfaces`, `motion`).
2. **Brand & Visual Philosophy** ("Two Workspaces, One System": Precision Triage vs. Calm Guidance; Kinetic K logo usage in SVG/header/login; `data-theme` + `data-workspace` cascade; architectural bundle isolation rule).
3. **Color System** (`oklch()` palette rationale, sub-theme surface pairs, single cobalt interactive accent, semantic status/priority/severity/ticket-type/visibility triplets, and verified WCAG 2.1 contrast table).
4. **Typography** (`Inter` + `JetBrains Mono` pairing, dual-workspace type scale, `tabular-nums` rules, CJK fallback & tracking reset).
5. **Layout, Spacing & Responsive Behavior** (`100dvh` Workbench shell with 240px sidebar + tabbed canvas vs. centered `60rem` Portal flow; 4px/8px spacing rhythm; `@container` rules for `ticket-list` and responsive admin tables; `< 900px` single-column collapse; `pointer: coarse` 44px–52px touch targets).
6. **Surfaces, Shapes & Elevation** (Flat 1px hairline tiers in `ops` vs. warm elevated cards in `portal`; native `<dialog>` overlay + scrim rules; `popover="manual"` top-layer toast elevation; sharp vs. approachable border-radius mapping).
7. **Component Guidelines**:
   - *Shared Primitives (CSS-level)*: Buttons (Primary, Secondary, Ghost/Inline, Danger, Compact vs. Comfortable), Form Controls & Dynamic Schema Fields (`text`, `textarea`, `select`, `multi_select` fieldset, `number`, `datetime` ISO-8601 hint, tri-state `boolean`), Status/Priority/Type Badges, Alerts & Notices, Theme Toggle.
   - *Operator Workbench (`/ops/*`)*: App Header & Sync Status Badge, Ticket-Type Sidebar (`Queues`, `History`, `Administration`), Tabbed Workspace (`WorkspaceTabs` with pinned `Ticket List`, closable ticket tabs, `Alt+W` / middle-click / roving `tabindex`), Virtualized Ticket List (`@tanstack/react-virtual`, fixed row height budget, `j`/`k`/`Enter`/`/`/`c` keyboard workflow, active selection bar), Ticket Detail Form (`Overview` & `Audit History` tabs, inline optimistic fields, Decision API `SuggestionChip` & Suggested Links panel with tabular confidence percentage and `Accept`/`Dismiss`, Linked Tickets, Public vs. Internal Comments composer, Audit diff list), Command Palette (`Ctrl+K`/`Cmd+K`), Persistent Conflict & Sync Reject Toasts (`409` server-vs-client field diff display, focus restoration, modal suppression), Archive Search split/detail & Reopen flow, Admin Views (`Users` table + dialogs, `Ticket Fields & Options` two-column schema editor + schema audit log).
   - *Requester Portal (`/portal/*`) & Login (`/login`)*: Login card, Portal Header, My Tickets card list, New Request / Inquiry guided form (`requester_visible` dynamic fields), Portal Ticket Detail (public status banner, auto-resume `Waiting on Requester -> In Progress` reply notice, initial-state Cancel action, read-only facts grid, public-only comment thread).
8. **Accessibility & Legibility Rules** (WCAG 2.1 AA/AAA verification matrix, keyboard-first shortcut & focus-management map, CVD-safe non-color indicator matrix, screen-reader live regions & ARIA contracts).
9. **Motion & 0ms-Feel UX** ("Instant by default": `0ms` local SQLite transitions; `120ms–160ms` micro-transitions for hover, native `<dialog>`, tab width interpolation, and toast entrance; `200ms` delayed loading state for REST operations; strict `@media (prefers-reduced-motion: reduce)` collapse).
10. **Do's and Don'ts** (Concrete, enforceable rules and anti-patterns covering bundle boundaries, color/contrast, dynamic schema badges, density separation, and motion).

## 6. What Is Left to the Builder

- Final prose wording, markdown table layout, and ASCII wireframe sketches inside `DESIGN.md`, provided all token values, contrast guarantees, component behaviors, and architectural boundaries defined above are preserved.
