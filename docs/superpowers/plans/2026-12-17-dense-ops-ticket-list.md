# Dense Operator Workbench Ticket Lists Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Increase list density in the Operator Workbench (`TicketList` and `ArchiveSearchView`) so operators see ~16–18 tickets per screen on desktop while preserving responsive layout, accessibility, and touch target sizing.

**Architecture:** `TicketList` switches from a fixed `76px` row height and 4-row filter header to a 2-row compact header/toolbar (`h-8` controls) and responsive virtualized rows (`40px` single-line at `@min-[46rem]/ticket-list`, `56px` 2-line below `46rem`) measured dynamically via `@tanstack/react-virtual`'s `measureElement` with a jsdom-safe fallback. `ArchiveSearchView` compresses its filter card, pagination bar, and result rows from 3 lines to 2 compact lines while keeping `PortalTicketList` unchanged.

**Tech Stack:** React 19, TypeScript, Tailwind CSS v4, shadcn/ui + Radix UI, `@tanstack/react-virtual`, Vitest + Testing Library.

**Spec:** `docs/superpowers/specs/2026-12-17-dense-ops-ticket-list-design.md`

## Global Constraints

- Work exclusively inside worktree `.worktrees/dense-ops-ticket-list` (`feat/dense-ops-ticket-list`).
- All documentation, code comments, and commit messages must be written in English.
- Preserve zero-WASM bundle isolation (`web/src/ops/` must never be imported from `components/ui/`, `lib/`, `portal/`, `auth/`, or `shared/`).
- Keep `PortalTicketList.tsx` untouched.
- Preserve all semantic badges (`TicketTypeBadge`, `PriorityBadge`, `StatusPill`), accessible `<Label htmlFor>` bindings, keyboard shortcuts (`j`/`k`/`Enter`/`/`/`c`), and `>= 44px` coarse-pointer targets (`@media (pointer: coarse)`).
- Run `npm run build` before `npm test -- --run` inside `web/` so `bundle-isolation.test.ts` verifies the fresh production bundle.

## Review Focus

- **jsdom zero-height measurement fallback:** `measureElement` receives `0px` from `getBoundingClientRect()` in jsdom and must fall back to the responsive `estimateSize` (`40px` wide / `56px` narrow) rather than collapsing row spacing to `0px`.
- **Single ticket count with or without `viewTitle`:** `TicketList` must display the live ticket count exactly once when `viewTitle` is present and still display count + shortcut legend cleanly when `viewTitle` is omitted.
- **Filter combobox accessibility with visually hidden labels:** Switching `TicketList` filter labels to `sr-only` must preserve `getByRole('combobox', { name: /^(type|status|priority|assignee)$/i })` and `hideTypeFilter={true}` behavior.
- **Intrinsic row sizing & coarse-pointer target floor:** Virtualized `<li>` items must omit fixed inline `blockSize` so narrow/scaled rows never clip, and row buttons/compact inputs must declare `[@media(pointer:coarse)]:min-h-11` / `[@media(pointer:coarse)]:h-[var(--control-height)]`.
- **Compact 2-line `ArchiveSearchView` row integrity:** Long titles must truncate cleanly on line 1 beside `ticket_key` and timestamp while keeping `TicketTypeBadge`, `PriorityBadge`, `StatusPill`, and `Archived` badge intact on line 2.

---

### Task 1: Densify `TicketList`, Sync Design Tokens, and Update `DESIGN.md`

**Files:**
- Modify: `web/src/ops/components/TicketList.tsx`
- Modify: `web/src/styles.css:145-165`
- Modify: `DESIGN.md:195-215`, `DESIGN.md:365-408`
- Test: `web/src/ops/__tests__/operator-ui.test.tsx`

**Interfaces:**
- Consumes: `SelectTrigger size="compact"` from `web/src/components/ui/select.tsx`, `TicketListProps` in `web/src/ops/components/TicketList.tsx`.
- Produces: Exported `TicketList` component (unchanged props interface) with responsive dense virtualized rows (`40px` wide / `56px` narrow), dynamic `measureElement`, and compact 2-row header/filter bar; CSS token `--space-ops-row-height: 2.5rem`.

- [ ] **Step 1: Write the failing tests for dense `TicketList` in `web/src/ops/__tests__/operator-ui.test.tsx`**

Add a test in `describe('Operator Workspace UI components', ...)` verifying:
1. With `viewTitle="All Tickets"` and 2 tickets, `screen.getAllByText('2 tickets')` has length `1` (duplicate ticket count removed), and with `viewTitle` omitted it still renders `2 tickets` and `j / k navigate`.
2. Filter `SelectTrigger` elements carry `data-size="compact"` while all comboboxes remain queryable by accessible name (`/^type$/i`, `/^status$/i`, `/^priority$/i`, `/^assignee$/i`).
3. Virtualized `<li>` rows do NOT set an inline `blockSize` style, the second row's `translateY(...)` offset equals `40px` (jsdom fallback to wide dense estimate `40px`), and each row button includes `min-h-10` and `[@media(pointer:coarse)]:min-h-11`.
4. Existing scroll viewport classes (`min-h-0`, `max-[900px]:min-h-64`, not `min-h-64`) remain intact.

- [ ] **Step 2: Run the new `TicketList` test to verify it fails**

Run (from `.worktrees/dense-ops-ticket-list/web`): `npx vitest run src/ops/__tests__/operator-ui.test.tsx -t "dense TicketList"`
Expected: FAIL (duplicate `2 tickets`, `data-size` is `default`, inline `blockSize` set to `76px`, offset is `76px`).

- [ ] **Step 3: Update `web/src/ops/components/TicketList.tsx`**

Implement:
- Constants `ROW_HEIGHT_WIDE_PX = 40`, `ROW_HEIGHT_NARROW_PX = 56`, `WIDE_CONTAINER_REM = 46`.
- Track `isWideContainer` state (default `true`, matching `initialRect.width = 760`) updated inside `observeElementRect` against `WIDE_CONTAINER_REM * rootFontSizePx` (calling `virtualizer.measure()` when the mode flips).
- Configure `useVirtualizer` with:
  - `estimateSize: () => (isWideContainer ? ROW_HEIGHT_WIDE_PX : ROW_HEIGHT_NARROW_PX)`
  - `measureElement`: read `Math.round(element.getBoundingClientRect().height)`; if `> 0` return it, otherwise return the current responsive estimate so jsdom renders cleanly.
- Compact header & filter container (`px-3 py-2 gap-1.5 border-b border-border`):
  - Row 1: flex row (`flex-wrap items-center justify-between gap-x-3 gap-y-1`): left side shows `viewTitle` (`h2`, `text-sm font-bold leading-5`) when present + single tabular ticket count (`{tickets.length} {tickets.length === 1 ? 'ticket' : 'tickets'}`); right side shows shortcut hint (`j / k navigate · Enter open · / search · c new`).
  - Row 2: flex wrap toolbar (`flex flex-wrap items-center gap-1.5`):
    - Search wrapper (`relative min-w-[12rem] flex-1`) with compact `Input` (`h-8 text-[0.8125rem] ps-7.5 pe-8 [@media(pointer:coarse)]:h-[var(--control-height)]`) and `size-3.5` `Search` icon.
    - Filter selects (`Type` when `!hideTypeFilter`, `Status`, `Priority`, `Assignee`) each paired with `<Label htmlFor="..." className="sr-only">` and `<SelectTrigger size="compact" className="w-auto min-w-[7.5rem] max-w-[11rem] [@media(pointer:coarse)]:h-[var(--control-height)]">`.
    - `Clear` button (`variant="outline" size="compact"` with `[@media(pointer:coarse)]:h-[var(--control-height)]`) when `hasActiveFilters`.
- Dense virtualized list rows:
  - `<li ref={virtualizer.measureElement} key={ticket.id} data-index={virtualRow.index} className="absolute inset-x-0 top-0" style={{ transform: \`translateY(\${virtualRow.start}px)\` }}>` (no inline `blockSize`).
  - Row `<button>` (5-track single-row wide / 2-row narrow layout via `@container/ticket-list` + `@min-[46rem]/ticket-list:contents`, zero duplicate DOM):
    - Preserve `aria-pressed={isSelected}`, `border-s-[3px]` selection rail, focus-visible inset ring, and forced-colors outline.
    - Classes: `grid w-full min-h-[3.5rem] cursor-pointer grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-2 gap-y-1 border-0 border-s-[3px] border-b border-b-border px-3 py-1.5 text-start [@media(pointer:coarse)]:min-h-11 @min-[46rem]/ticket-list:min-h-10 @min-[46rem]/ticket-list:grid-cols-[minmax(5rem,auto)_minmax(9.5rem,11.5rem)_minmax(0,1fr)_auto_auto] @min-[46rem]/ticket-list:gap-x-2.5 @min-[46rem]/ticket-list:gap-y-0 @min-[46rem]/ticket-list:py-1`.
    - Child 1 (`ticket_key`): `col-start-1 row-start-1 shrink-0 font-mono text-xs leading-4 font-semibold whitespace-nowrap text-primary tabular-nums`.
    - Child 2 (`title`): `col-start-2 row-start-1 min-w-0 truncate text-[0.8125rem] leading-[1.35] font-semibold text-foreground @min-[46rem]/ticket-list:col-start-3` (with `title={ticket.title}`).
    - Child 3 (`<time>`): `col-start-3 row-start-1 shrink-0 font-mono text-xs font-medium whitespace-nowrap text-muted-foreground tabular-nums @min-[46rem]/ticket-list:col-start-5`.
    - Child 4 (narrow row-2 container: `col-span-3 row-start-2 flex flex-wrap items-center justify-between gap-x-2 gap-y-1 @min-[46rem]/ticket-list:contents`):
      - Sub-group A (`TicketTypeBadge` + `PriorityBadge`): `flex min-w-0 flex-nowrap items-center gap-1.5 overflow-clip @min-[46rem]/ticket-list:col-start-2 @min-[46rem]/ticket-list:row-start-1`.
      - Sub-group B (`StatusPill` + truncated `assigneeName`): `flex min-w-0 items-center justify-end gap-2 text-xs leading-4 text-muted-foreground @min-[46rem]/ticket-list:col-start-4 @min-[46rem]/ticket-list:row-start-1 @min-[46rem]/ticket-list:gap-2.5` (with `assigneeName` using `max-w-28 truncate whitespace-nowrap @min-[46rem]/ticket-list:max-w-32`).

- [ ] **Step 4: Sync `--space-ops-row-height` in `web/src/styles.css` and `DESIGN.md`**

Update:
- `web/src/styles.css`: `--space-ops-row-height: 2.5rem;` (was `4.5rem`).
- `DESIGN.md`: `ops-row-height: 2.5rem` in frontmatter, update the Operator Workbench ASCII diagram (showing the 2-row compact header + dense single-line ticket rows), and update the container-query section (`DESIGN.md` around L404) describing the 2-line narrow / `40px` single-line wide dense layout with dynamic virtualizer measurement.

- [ ] **Step 5: Run `TicketList` tests and full frontend checks to verify Task 1 passes**

Run (from `.worktrees/dense-ops-ticket-list/web`):
`npx vitest run src/ops/__tests__/operator-ui.test.tsx src/ops/__tests__/dynamic-schema-ops.test.tsx src/ops/__tests__/workbench.test.tsx`
Expected: PASS (0 failures).

- [ ] **Step 6: Commit Task 1**

```bash
git add docs/superpowers/specs/2026-12-17-dense-ops-ticket-list-design.md docs/superpowers/plans/2026-12-17-dense-ops-ticket-list.md web/src/ops/components/TicketList.tsx web/src/styles.css DESIGN.md web/src/ops/__tests__/operator-ui.test.tsx
git commit -m "feat(ops): densify TicketList rows and filter toolbar"
```

---

### Task 2: Densify `ArchiveSearchView` Results List and Filter Controls

**Files:**
- Modify: `web/src/ops/components/ArchiveSearchView.tsx`
- Test: `web/src/ops/__tests__/operator-ui.test.tsx`

**Interfaces:**
- Consumes: `SelectTrigger size="compact"` from `web/src/components/ui/select.tsx`, `ArchiveSearchViewProps` in `web/src/ops/components/ArchiveSearchView.tsx`.
- Produces: Exported `ArchiveSearchView` component (unchanged props interface) with compact filter card, compact pagination bar, expanded scroll viewport (`max-h-[72dvh]`), and 2-line compact result rows.

- [ ] **Step 1: Write the failing test for compact `ArchiveSearchView` rows and controls in `web/src/ops/__tests__/operator-ui.test.tsx`**

Add a test rendering `ArchiveSearchView` with an archived ticket carrying a long title, verifying:
1. All 4 filter `SelectTrigger` elements use `data-size="compact"`.
2. Result rows render as 2 compact rows inside each `<button>` (line 1 containing `ticket_key`, truncated `title`, and `<time>`; line 2 containing `TicketTypeBadge`, `PriorityBadge`, `StatusPill`, and the `Archived` badge) with `py-1.5` and `[@media(pointer:coarse)]:min-h-11`.
3. The results scroll container uses `max-h-[72dvh]`.

- [ ] **Step 2: Run the new `ArchiveSearchView` test to verify it fails**

Run (from `.worktrees/dense-ops-ticket-list/web`): `npx vitest run src/ops/__tests__/operator-ui.test.tsx -t "compact ArchiveSearchView"`
Expected: FAIL (`data-size` is `default`, `py-2.5` instead of `py-1.5`, 3 child divs instead of 2, `max-h-[65dvh]`).

- [ ] **Step 3: Update `web/src/ops/components/ArchiveSearchView.tsx`**

Implement:
- Outer section gap: `gap-2.5` (was `gap-3.5`).
- Filter `Card`: `gap-2 p-3` (was `gap-3 p-4`), heading `text-base leading-[1.3] font-bold tracking-[-0.01em] text-foreground`, form `gap-2`, compact search `Input` (`h-8 text-[0.8125rem] ps-7.5 [@media(pointer:coarse)]:h-[var(--control-height)]`), `SelectTrigger size="compact"` with `[@media(pointer:coarse)]:h-[var(--control-height)]` on Type/Status/Priority/Assignee, checkbox wrapper `h-8 [@media(pointer:coarse)]:h-[var(--control-height)]`.
- Master-detail grid gap: `gap-2.5` (was `gap-3.5`).
- Results pagination bar: `px-3 py-1.5` (was `px-3.5 py-2.5`).
- Results scroll container: `min-h-48 max-h-[72dvh] overflow-y-auto overscroll-contain` (was `max-h-[65dvh]`), compact 2-line skeleton placeholders matching new row density.
- Result row `<button>`:
  - `flex w-full cursor-pointer flex-col gap-1 border-0 border-s-[3px] px-3 py-1.5 text-start transition-colors duration-[var(--motion-duration-fast)] [@media(pointer:coarse)]:min-h-11 ...`
  - Line 1 (`flex min-w-0 items-center gap-2`): `ticket_key` (`shrink-0 font-mono text-xs font-semibold text-primary tabular-nums`), `title` (`min-w-0 flex-1 truncate text-[0.8125rem] leading-[1.35] font-semibold text-foreground`, with `title={item.title}`), and `<time>` (`shrink-0 font-mono text-xs font-medium text-muted-foreground tabular-nums`).
  - Line 2 (`flex flex-wrap items-center gap-1.5`): `TicketTypeBadge`, `PriorityBadge`, `StatusPill`, and optional `Archived` badge.

- [ ] **Step 4: Run `ArchiveSearchView` tests and full frontend build + test suite**

Run (from `.worktrees/dense-ops-ticket-list/web`):
```bash
npm run build
npm test -- --run
```
Expected: `tsc --noEmit` passes, `vite build` succeeds, all Vitest suites (including `bundle-isolation.test.ts`, `operator-ui.test.tsx`, `dynamic-schema-ops.test.tsx`, `workbench.test.tsx`, `portal-ui.test.tsx`) PASS with 0 failures.

- [ ] **Step 5: Commit Task 2**

```bash
git add web/src/ops/components/ArchiveSearchView.tsx web/src/ops/__tests__/operator-ui.test.tsx
git commit -m "feat(ops): densify ArchiveSearchView results and filters"
```
