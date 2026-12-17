# Dense Operator Workbench Ticket Lists Design

**Date:** 2026-12-17  
**Branch / Worktree:** `feat/dense-ops-ticket-list` (`.worktrees/dense-ops-ticket-list`)  
**Size:** Small change

## Intent & Why

Operators triage long active queues and search historical archives in the Operator Workbench (`/ops/*`). Today, each row in `TicketList` is fixed at `76px` (`ROW_HEIGHT_PX = 76`, `ops-row-height: 4.5rem`) even on desktop widths where row content collapses to a single horizontal line (~24px tall), and the filter header stacks four rows (~180px) with a duplicated ticket count. On a typical 900px-tall desktop viewport, only 7–8 tickets are visible at once. Making the Operator Workbench list views denser doubles visible scan capacity (~16–18 tickets per screen) while preserving readability, keyboard workflows (`j`/`k`/`Enter`/`/`), and responsive/touch accessibility.

## Goals, Non-Goals & Anti-Goals

- **Goals**
  - Increase visible ticket density in `TicketList` to ~`40px` (`2.5rem`) single-line rows on wide containers (`@min-[46rem]/ticket-list`) and compact 2-line rows (~`56px`) on narrow containers (`< 46rem`).
  - Compress the `TicketList` header/filter bar from ~180px to ~88px by merging the title, single ticket count, and shortcut hint into one compact top line and placing the search input and compact (`h-8`) filter selects on one inline toolbar row (wrapping cleanly on narrow containers).
  - Compact `ArchiveSearchView` search result rows from 3 stacked lines (~86px) to 2 tight lines (~52px) and trim vertical padding in its filter card and pagination header.
  - Keep `DESIGN.md` (`ops-row-height` and workbench list layout description) and `web/src/styles.css` (`--space-ops-row-height`) synchronized with the implementation.
- **Non-Goals**
  - Modifying the Requester Portal (`PortalTicketList.tsx`), which intentionally follows the spacious "Calm Guidance" design philosophy.
  - Adding a user-facing density switcher or `localStorage` density preference.
  - Changing backend APIs, PowerSync queries, sorting/filtering behavior, or manual site feature descriptions.
- **Anti-Goals**
  - Clipping or truncating content on narrow viewports (`< 46rem`), under OS text scaling, or on touch devices (`@media (pointer: coarse)` where interactive targets must remain `>= 44px`).
  - Removing accessible `<Label htmlFor>` associations on filter selects or breaking `getByRole('combobox', { name: ... })` contracts.

## Constraints

- Maintain strict zero-WASM bundle isolation (`web/src/ops/` never imported outside `ops/`).
- Preserve all semantic badges (`TicketTypeBadge`, `PriorityBadge`, `StatusPill`) with contrast-verified tokens and Lucide icons.
- Follow `form-factor-adaptation` and `css-layout` guidance: use `@container/ticket-list` for layout reflow, `min-block-size` instead of rigid `block-size` on text rows, `overflow-clip` where only clipping is intended, and `>= 44px` minimum target height under `@media (pointer: coarse)`.
- Keep jsdom virtualization tests working reliably when `getBoundingClientRect()` returns `0x0`.

## Approaches Considered

1. **Default dense responsive layout with dynamic virtualizer measurement (Selected)**
   - **Summary:** Adopt compact `40px` single-line desktop rows and compact 2-line narrow rows in `TicketList`, measured dynamically by `@tanstack/react-virtual`'s `measureElement` with a responsive `estimateSize` fallback; consolidate the `TicketList` filter bar to 2 tight rows using `h-8` compact controls (`sr-only` labels on desktop inline selects); tighten `ArchiveSearchView` rows to 2 compact lines and compact filter spacing.
   - **Trade-offs:** Requires careful virtualizer measurement setup (with jsdom fallback) and updating design tokens/tests, but delivers maximum information density by default without extra chrome or layout breakage on narrow/touch viewports.
2. **Comfortable / Compact density toggle**
   - **Summary:** Keep `76px` as default and add a toolbar toggle persisted in `localStorage`.
   - **Trade-offs:** Adds toolbar clutter, extra state, and two layout modes to maintain and test when the operator explicitly wants denser lists by default.
3. **Hardcode `ROW_HEIGHT_PX = 40` everywhere (Rejected)**
   - **Summary:** Shrink the fixed virtualizer height without dynamic measurement or narrow-layout compaction.
   - **Trade-offs:** Clips stacked content below `46rem`, breaks under text scaling, and violates `44px` coarse-pointer touch targets.

## Decided Design Details

- **`TicketList` (`web/src/ops/components/TicketList.tsx`)**
  - **Header & Filter Bar:** Reduce outer padding (`px-3 py-2`, `gap-2`). Row 1 displays queue `viewTitle` (when provided), a single live ticket count badge/readout (removing the duplicate count), and the muted monospace shortcut legend (`j / k navigate · Enter open · / search · c new`). Row 2 places the compact search input (`h-8`, `[@media(pointer:coarse)]:h-[var(--control-height)]`) alongside compact `SelectTrigger size="compact"` filters (Type when shown, Status, Priority, Assignee) and the `Clear` button, wrapping cleanly via flexbox/grid on narrow containers while retaining `sr-only` `<Label htmlFor>` associations.
  - **Dense Virtualized Rows:**
    - Wide (`@min-[46rem]/ticket-list`): Single-line 3-track grid (`minmax(13.5rem, 16rem) minmax(0, 1fr) auto`), `min-h-10` (`40px`), `px-3 py-1.5`, `gap-3`, compact `text-[0.8125rem]` (`13px`) row title (`font-semibold truncate`), fixed-alignment right metadata (`StatusPill`, constrained-width truncated assignee, tabular relative timestamp).
    - Narrow (`< 46rem`): Compact 2-line flex column (`min-h-[3.5rem]`, `px-3 py-1.5`, `gap-1`): Line 1 has `ticket_key` + `title` (truncated) + relative timestamp; Line 2 has `TicketTypeBadge` + `PriorityBadge` + `StatusPill` + assignee.
    - Coarse pointer (`@media (pointer: coarse)`): Rows expand to at least `min-h-11` (`44px`) and filter controls respect `--control-height` (`52px`).
    - Virtualizer: Use responsive `estimateSize` (`40` wide / `56` narrow, checked via container width) + `measureElement` (guarding jsdom `0px` measurement so `estimateSize` is used cleanly in unit tests) and remove fixed `blockSize` style on `<li>` so each row's intrinsic height drives measurement without clipping.
- **`ArchiveSearchView` (`web/src/ops/components/ArchiveSearchView.tsx`)**
  - Tighten filter card padding (`p-3`, `gap-2`) and use `size="compact"` triggers (`h-8`) and compact search input.
  - Compact each result row from 3 lines to 2 lines (`px-3 py-1.5 gap-1`): Line 1 shows `ticket_key` + truncated `title` + relative timestamp; Line 2 shows `TicketTypeBadge`, `PriorityBadge`, `StatusPill`, and optional `Archived` badge.
  - Tighten the pagination bar (`px-3 py-1.5`) and expand the results scroll viewport (`max-h-[72dvh]`) so more historical tickets fit at once.
- **Design System Tokens (`web/src/styles.css`, `DESIGN.md`)**
  - Update `--space-ops-row-height` / `ops-row-height` from `4.5rem` to `2.5rem` (`40px`) and update the Workbench layout diagram and container-query prose in `DESIGN.md`.

## Left to the Builder

- Exact column widths and badge micro-padding (`py-0` / `text-[0.6875rem]` vs existing `DomainBadgeShell` sizing — reuse existing domain badges first unless vertical height exceeds `40px` rows).
- Ensuring `operator-ui.test.tsx`, `workbench.test.tsx`, and `bundle-isolation.test.ts` pass cleanly after DOM/virtualizer updates, plus adding regression tests covering dense list rendering and filter accessibility.
