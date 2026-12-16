# kinet UI Modernization (Tailwind CSS v4 & shadcn/ui) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Migrate the entire `kinet-web` SPA (`/login`, `/portal/*`, and `/ops/*`) to Tailwind CSS v4 and shadcn/ui (Radix UI + `cmdk` + `lucide-react`) while preserving `DESIGN.md`'s dual-workspace OKLCH tokens, CVD accessibility, 0ms local-first responsiveness, keyboard shortcut contract, and Portal bundle isolation.

**Architecture:** Tailwind CSS v4 (`@tailwindcss/vite`) powers styling with `@theme inline` mapping `DESIGN.md`'s light/dark and `ops`/`portal` OKLCH variables onto shadcn/ui semantic tokens, mirrored onto `document.documentElement.dataset.workspace` so portaled Radix overlays inherit active workspace tokens. Reusable workspace-agnostic primitives live in `web/src/components/ui/` (strictly isolated from `web/src/ops/`, `@powersync/*`, and `@journeyapps/wa-sqlite`), while screens migrate wave-by-wave before legacy monolithic rules in `web/src/styles.css` are dismantled.

**Tech Stack:** React 19, TypeScript 5.8, Vite 6, Tailwind CSS v4 (`@tailwindcss/vite`, `tw-animate-css`), shadcn/ui (Radix UI primitives, `cmdk`, `class-variance-authority`, `clsx`, `tailwind-merge`, `lucide-react`), `@tanstack/react-virtual`, Vitest + React Testing Library + jsdom, Docusaurus (`website/`).

**Spec:** `docs/superpowers/specs/2026-12-16-shadcn-tailwind-ui-design.md`

## Global Constraints

- **Bundle isolation:** Never import anything from `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite` into `web/src/components/ui/`, `web/src/lib/`, `web/src/shared/`, `web/src/auth/`, or `web/src/portal/`. `npm run build` followed by `npm test -- --run` must pass `web/src/ops/__tests__/bundle-isolation.test.ts`.
- **Dual workspace tokens:** `ops` uses cool slate surfaces, flat `1px` hairlines, `--radius: 0.5rem`, `--control-height: 2.25rem` (`36px`), `--focus-ring-width: 2px`; `portal` (and `/login`) uses warm paper canvas, soft elevation shadow, `--radius: 0.75rem`, `--control-height: 2.75rem` (`44px`), `--focus-ring-width: 3px`.
- **Theme sync:** Support `html[data-theme="dark"]` AND `@media (prefers-color-scheme: dark)` pre-hydration fallback (including `--surfaces-portal-shadow-panel`, `--surfaces-shadow-toast`, `--surfaces-shadow-dialog`).
- **Fonts & assets:** Self-host `Inter Variable` and `JetBrains Mono Variable` WOFF2 from `web/src/assets/fonts/`; never load external CDN fonts or icon packs.
- **0ms local-first feel:** Zero animation/spinner/skeleton delay on local OPFS SQLite reads, queue switching, `j`/`k` row highlight, tab switching, or inline filter changes; network-bound REST loads keep `useDelayedPending(pending, 200)`.
- **CVD & accessibility:** Every status, priority, ticket-type, role, user-status, comment-visibility, and sync indicator pairs a monochrome `currentColor` `aria-hidden="true"` Lucide icon (or monospace prefix) with an explicit human label, plus a neutral fallback for admin-created custom options.
- **Code quality & lockfile:** Every exported component, hook, function, type, and interface in `web/src/` must carry JSDoc (`/** ... */`). Keep `web/package-lock.json` in sync for `npm ci` in `web/Dockerfile`. Follow `web/tsconfig.json` strict rules (`noUnusedLocals`, `noUnusedParameters`, `noUncheckedSideEffectImports`).
- **English documentation & bilingual manual:** All code comments, commit messages, and developer docs (`DESIGN.md`, `AGENTS.md`) must be written in English. Update both `website/docs/` (EN) and `website/i18n/ja/docusaurus-plugin-content-docs/current/` (JA) in sync and verify `cd website && npm run build`.

## Review Focus

1. **Radix `Select` empty-value sentinel leakage:** Radix `SelectItem` throws on `value=""`; selecting `"All"` / `"Unassigned"` / empty options must translate `SELECT_EMPTY_VALUE` (`"__empty__"`) cleanly back to `""` without leaking `"__empty__"` into SQLite queries, draft state, or REST parameters. *(Pinned in Task 2, verified in Tasks 5, 6, 8)*
2. **Radix Portal workspace theme desynchronization:** Portaled `Dialog`, `AlertDialog`, `Select`, `DropdownMenu`, `Tooltip`, and `CommandDialog` mount under `document.body`; navigating between `/login`, `/portal`, and `/ops` must keep `document.documentElement.dataset.workspace` synchronized so portaled overlays never render with missing or wrong workspace tokens. *(Pinned in Task 3, verified in Tasks 4, 5, 6)*
3. **Global keyboard shortcut misfires during open Radix overlays:** Single-key shortcuts (`c`, `/`, `j`, `k`, `Enter`) must be suppressed whenever focus is inside or any Radix `Dialog`, `AlertDialog`, `Select`, `DropdownMenu`, or `CommandDialog` is open—even if focus momentarily rests on `document.body`. *(Pinned in Task 6, verified in Task 7)*
4. **`ConflictToast` stacking vs. Radix modal lock & persistence:** Moving modals to Radix `z-50` while keeping `ConflictToast` at `fixed z-40` (removing `popover="manual"`) must prevent an unclickable toast from covering active modals while preserving persistent non-auto-dismissal, `aria-live="assertive"`, server-vs-client diff rendering, and focus handoff on Dismiss. *(Pinned in Task 7)*
5. **Custom schema option fallback & Portal bundle isolation:** Admin-created custom status/priority option keys must render with valid neutral badge styling in both light and dark modes without throwing or dropping labels, and `npm run build` must keep `PortalApp` and entry chunks strictly free of `OpsApp`, `powersync`, and `wa-sqlite`. *(Pinned in Tasks 3 & 9)*

---

## File Map

| Area | Files Created | Files Modified |
|---|---|---|
| Tooling & Theme | `web/components.json`, `web/src/lib/utils.ts`, `web/src/lib/__tests__/utils.test.ts`, `web/src/test-setup.ts` | `web/package.json`, `web/package-lock.json`, `web/tsconfig.json`, `web/vite.config.ts`, `web/src/styles.css` |
| Shared UI Primitives | `web/src/components/ui/{button,input,textarea,label,select,checkbox,switch,card,badge,alert,separator,skeleton,table,tabs,dialog,alert-dialog,dropdown-menu,tooltip,command}.tsx`, `web/src/components/ui/__tests__/ui-primitives.test.tsx` | — |
| Shared Domain | — | `web/src/shared/theme.ts`, `web/src/shared/DesignPrimitives.tsx`, `web/src/shared/__tests__/designPrimitives.test.tsx` |
| Auth & App Shell | — | `web/src/App.tsx`, `web/src/auth/LoginPage.tsx`, `web/src/auth/__tests__/auth-routing.test.tsx` |
| Requester Portal | — | `web/src/portal/PortalApp.tsx`, `web/src/portal/PortalTicketList.tsx`, `web/src/portal/PortalCreateTicket.tsx`, `web/src/portal/PortalTicketDetail.tsx`, `web/src/portal/__tests__/portal-ui.test.tsx` |
| Ops Core | — | `web/src/ops/ticketFieldMeta.ts`, `web/src/ops/OpsApp.tsx`, `web/src/ops/components/{TicketSidebar,WorkspaceTabs,TicketList,TicketDetailsFields,SuggestionChip,TicketDetail,CreateTicketModal,CommandPalette,ConflictToast}.tsx`, `web/src/ops/__tests__/{operator-ui,workbench,ticket-suggestions,dynamic-schema-ops}.test.tsx` |
| Ops Admin & Archive | — | `web/src/ops/components/{ArchiveSearchView,UserManagementView,UserManagementDialogs,FieldCustomizationView}.tsx`, `web/src/ops/__tests__/{user-management,field-customization}.test.tsx` |
| Documentation | — | `DESIGN.md`, `AGENTS.md`, `website/docs/guides/operator-workbench.md`, `website/docs/architecture/overview.md`, `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/operator-workbench.md`, `website/i18n/ja/docusaurus-plugin-content-docs/current/architecture/overview.md` |

---

### Task 1: Tooling, Tailwind CSS v4, Theme Token Foundation & Vitest Setup

**Files:**
- Modify: `web/package.json`, `web/package-lock.json`
- Modify: `web/tsconfig.json`, `web/vite.config.ts`
- Modify: `web/src/styles.css`
- Create: `web/components.json`
- Create: `web/src/lib/utils.ts`
- Create: `web/src/test-setup.ts`
- Test: `web/src/lib/__tests__/utils.test.ts`

**Interfaces:**
- Consumes: Existing `web/src/assets/fonts/*.woff2`, `web/src/styles.css` OKLCH palette values.
- Produces:
  - `@/*` -> `./src/*` path alias in TypeScript and Vite.
  - `cn(...inputs: ClassValue[]): string` in `web/src/lib/utils.ts`.
  - `SELECT_EMPTY_VALUE = '__empty__' as const`, `toSelectValue(value: string): string`, `fromSelectValue(value: string): string` in `web/src/lib/utils.ts`.
  - Tailwind v4 `@theme inline` tokens (`--color-background`, `--color-foreground`, `--color-card`, `--color-popover`, `--color-primary`, `--color-secondary`, `--color-muted`, `--color-accent`, `--color-destructive`, `--color-border`, `--color-input`, `--color-ring`, `--color-sidebar*`, `--radius-*`, `--font-sans`, `--font-mono`) and workspace-scoped `--control-height` / `--focus-ring-width` variables in `web/src/styles.css`.
  - jsdom polyfills (`ResizeObserver`, `hasPointerCapture`, `setPointerCapture`, `releasePointerCapture`, `scrollIntoView`) loaded via `web/src/test-setup.ts`.

- [ ] **Step 1: Install Tailwind CSS v4, shadcn/ui utilities, Lucide, `cmdk`, and Radix UI packages**

Run in `web/`:
```bash
npm install clsx tailwind-merge class-variance-authority lucide-react cmdk @radix-ui/react-dialog @radix-ui/react-alert-dialog @radix-ui/react-select @radix-ui/react-dropdown-menu @radix-ui/react-tabs @radix-ui/react-checkbox @radix-ui/react-switch @radix-ui/react-label @radix-ui/react-tooltip @radix-ui/react-separator @radix-ui/react-slot
npm install -D tailwindcss @tailwindcss/vite tw-animate-css
```
Expected: `web/package.json` and `web/package-lock.json` updated with zero peer-dependency failures.

- [ ] **Step 2: Configure `@/*` alias, `@tailwindcss/vite`, `test-setup.ts`, and `components.json`**

Update `web/tsconfig.json` to add `"baseUrl": "."` and `"paths": { "@/*": ["./src/*"] }`.
Update `web/vite.config.ts` to register `tailwindcss()` from `@tailwindcss/vite`, `resolve: { alias: { '@': path.resolve(__dirname, './src') } }`, and `test: { environment: 'jsdom', setupFiles: ['./src/test-setup.ts'] }`.
Create `web/components.json` configured for Vite (`"style": "new-york"`, `"rsc": false`, `"tsx": true`, `"tailwind": { "config": "", "css": "src/styles.css", "baseColor": "slate", "cssVariables": true }`, `"iconLibrary": "lucide"`, `"aliases": { "components": "@/components", "utils": "@/lib/utils", "ui": "@/components/ui", "lib": "@/lib", "hooks": "@/hooks" }`).
Create `web/src/test-setup.ts` installing safe idempotent jsdom polyfills for `ResizeObserver`, `Element.prototype.hasPointerCapture`, `Element.prototype.setPointerCapture`, `Element.prototype.releasePointerCapture`, and `Element.prototype.scrollIntoView`.

- [ ] **Step 3: Write the failing unit test for `cn` and Radix Select sentinel helpers**

Create `web/src/lib/__tests__/utils.test.ts`:
```ts
import { describe, expect, it } from 'vitest';
import { SELECT_EMPTY_VALUE, cn, fromSelectValue, toSelectValue } from '../utils';

describe('utils', () => {
  it('merges Tailwind classes with later conflicting utilities winning', () => {
    expect(cn('px-2 py-1 text-sm', 'px-4', false && 'hidden')).toBe('py-1 text-sm px-4');
  });

  it('round-trips empty strings through SELECT_EMPTY_VALUE without leaking the sentinel', () => {
    expect(SELECT_EMPTY_VALUE).not.toBe('');
    expect(toSelectValue('')).toBe(SELECT_EMPTY_VALUE);
    expect(fromSelectValue(SELECT_EMPTY_VALUE)).toBe('');
    expect(toSelectValue('urgent')).toBe('urgent');
    expect(fromSelectValue('urgent')).toBe('urgent');
  });
});
```

- [ ] **Step 4: Run test to verify it fails**

Run: `cd web && npx vitest run src/lib/__tests__/utils.test.ts`
Expected: FAIL (`Cannot find module '../utils'`).

- [ ] **Step 5: Implement `web/src/lib/utils.ts` and add Tailwind v4 + `@theme inline` token layer to `web/src/styles.css`**

Create `web/src/lib/utils.ts` exporting `cn`, `SELECT_EMPTY_VALUE = '__empty__'`, `toSelectValue`, and `fromSelectValue` with JSDoc comments.
Update the top of `web/src/styles.css` to:
- Import `@import "tailwindcss";` and `@import "tw-animate-css";` with `@custom-variant dark (&:where([data-theme=dark], [data-theme=dark] *));`.
- Define `@theme inline` mapping shadcn/ui semantic colors, radii, and font families (`--font-sans: 'Inter Variable', ...`, `--font-mono: 'JetBrains Mono Variable', ...`) to runtime CSS custom properties.
- Define workspace-scoped semantic variables on `[data-workspace="ops"]` and `[data-workspace="portal"]` (both light and dark + `@media (prefers-color-scheme: dark)` fallback) while keeping legacy rules temporarily intact so existing components remain styled until migrated.
- Ensure every `var(--...)` referenced in `styles.css` is defined (so `designPrimitives.test.tsx`'s token-integrity test stays green).

- [ ] **Step 6: Verify build and tests pass**

Run: `cd web && npm run build && npm test -- --run`
Expected: Build succeeds and all existing tests plus `src/lib/__tests__/utils.test.ts` PASS (including `bundle-isolation.test.ts` and `designPrimitives.test.tsx`).

- [ ] **Step 7: Commit**

```bash
git add web/package.json web/package-lock.json web/tsconfig.json web/vite.config.ts web/components.json web/src/test-setup.ts web/src/lib/utils.ts web/src/lib/__tests__/utils.test.ts web/src/styles.css
git commit -m "feat(web): set up Tailwind CSS v4, shadcn/ui tokens, and test polyfills"
```

---

### Task 2: Core shadcn/ui Primitives (`web/src/components/ui/`)

**Files:**
- Create: `web/src/components/ui/button.tsx`
- Create: `web/src/components/ui/input.tsx`
- Create: `web/src/components/ui/textarea.tsx`
- Create: `web/src/components/ui/label.tsx`
- Create: `web/src/components/ui/select.tsx`
- Create: `web/src/components/ui/checkbox.tsx`
- Create: `web/src/components/ui/switch.tsx`
- Create: `web/src/components/ui/card.tsx`
- Create: `web/src/components/ui/badge.tsx`
- Create: `web/src/components/ui/alert.tsx`
- Create: `web/src/components/ui/separator.tsx`
- Create: `web/src/components/ui/skeleton.tsx`
- Create: `web/src/components/ui/table.tsx`
- Create: `web/src/components/ui/tabs.tsx`
- Create: `web/src/components/ui/dialog.tsx`
- Create: `web/src/components/ui/alert-dialog.tsx`
- Create: `web/src/components/ui/dropdown-menu.tsx`
- Create: `web/src/components/ui/tooltip.tsx`
- Create: `web/src/components/ui/command.tsx`
- Test: `web/src/components/ui/__tests__/ui-primitives.test.tsx`

**Interfaces:**
- Consumes: `cn`, `SELECT_EMPTY_VALUE`, `toSelectValue`, `fromSelectValue` from `@/lib/utils`; Tailwind v4 tokens from `styles.css`.
- Produces: Standard shadcn/ui React 19 exports with JSDoc:
  - `Button`, `buttonVariants` (`variant`: `'default' | 'secondary' | 'outline' | 'ghost' | 'destructive' | 'link'`; `size`: `'default' | 'sm' | 'compact' | 'icon'`)
  - `Input`, `Textarea`, `Label`, `Checkbox`, `Switch`
  - `Select`, `SelectGroup`, `SelectValue`, `SelectTrigger`, `SelectContent`, `SelectLabel`, `SelectItem`, `SelectSeparator`
  - `Card`, `CardHeader`, `CardTitle`, `CardDescription`, `CardAction`, `CardContent`, `CardFooter`
  - `Badge`, `badgeVariants`
  - `Alert`, `AlertTitle`, `AlertDescription`
  - `Separator`, `Skeleton`
  - `Table`, `TableHeader`, `TableBody`, `TableFooter`, `TableHead`, `TableRow`, `TableCell`, `TableCaption`
  - `Tabs`, `TabsList`, `TabsTrigger`, `TabsContent`
  - `Dialog`, `DialogTrigger`, `DialogPortal`, `DialogClose`, `DialogOverlay`, `DialogContent`, `DialogHeader`, `DialogFooter`, `DialogTitle`, `DialogDescription`
  - `AlertDialog`, `AlertDialogTrigger`, `AlertDialogPortal`, `AlertDialogOverlay`, `AlertDialogContent`, `AlertDialogHeader`, `AlertDialogFooter`, `AlertDialogTitle`, `AlertDialogDescription`, `AlertDialogAction`, `AlertDialogCancel`
  - `DropdownMenu`, `DropdownMenuTrigger`, `DropdownMenuContent`, `DropdownMenuItem`, `DropdownMenuRadioGroup`, `DropdownMenuRadioItem`, `DropdownMenuLabel`, `DropdownMenuSeparator`
  - `TooltipProvider`, `Tooltip`, `TooltipTrigger`, `TooltipContent`
  - `Command`, `CommandDialog`, `CommandInput`, `CommandList`, `CommandEmpty`, `CommandGroup`, `CommandItem`, `CommandShortcut`, `CommandSeparator`

- [ ] **Step 1: Write the failing primitive test suite**

Create `web/src/components/ui/__tests__/ui-primitives.test.tsx` covering:
- `Button` renders variants (`default`, `destructive`, `outline`, `compact`) and supports `asChild` via Radix `Slot`.
- `Select` opens on click, selects an option, and handles `SELECT_EMPTY_VALUE` round-trip back to `''` without throwing.
- `Dialog` and `AlertDialog` render accessible `role="dialog"` / `role="alertdialog"` with `z-50` overlay classes and close on `Escape` / close button.
- `DropdownMenu` with `DropdownMenuRadioGroup` switches selected radio item and invokes `onValueChange`.
- `Tabs`, `Table`, `Card`, `Badge`, `Alert`, `Checkbox`, `Switch`, `Skeleton`, and `CommandDialog` render accessible ARIA roles without runtime errors in jsdom.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd web && npx vitest run src/components/ui/__tests__/ui-primitives.test.tsx`
Expected: FAIL (missing primitive modules).

- [ ] **Step 3: Implement all 19 primitives in `web/src/components/ui/`**

Implement each file following shadcn/ui Tailwind v4 conventions (`data-slot="..."`, `cn(...)`, `lucide-react` icons, React 19 `ref` prop support without `forwardRef` boilerplate where idiomatic), with:
- Default control height on `Button` (`default`), `Input`, and `SelectTrigger` driven by `h-[var(--control-height)]` (`36px` in `ops`, `44px` in `portal`), plus `compact` (`h-8`) and `sm` (`h-8`) variants.
- `DialogContent`, `AlertDialogContent`, `SelectContent`, `DropdownMenuContent`, `TooltipContent` layered at `z-50` with opaque surface tokens (never `backdrop-filter: blur()`), `--color-scrim` overlay on modals, and `duration-150` animations.
- Zero imports from `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite`.
- JSDoc comments on all exported components and prop types.

- [ ] **Step 4: Run tests and typecheck**

Run: `cd web && npx vitest run src/components/ui/__tests__/ui-primitives.test.tsx && npx tsc --noEmit`
Expected: PASS and zero TypeScript errors.

- [ ] **Step 5: Commit**

```bash
git add web/src/components/ui
git commit -m "feat(web): add core shadcn/ui primitive components"
```

---

### Task 3: Workspace Theme Synchronization & Shared Domain Primitives

**Files:**
- Modify: `web/src/shared/theme.ts`
- Modify: `web/src/shared/DesignPrimitives.tsx`
- Modify: `web/src/shared/__tests__/designPrimitives.test.tsx`

**Interfaces:**
- Consumes: `Badge`, `Button`, `DropdownMenu*` from `@/components/ui/*`; `lucide-react` icons; existing `ticketSchema.ts` & `types.ts`.
- Produces:
  - `WorkspaceId = 'ops' | 'portal'` and `useWorkspaceTheme(workspace: WorkspaceId): void` exported from `web/src/shared/theme.ts` (sets `document.documentElement.dataset.workspace = workspace` on mount/change so portaled Radix elements inherit active workspace tokens).
  - Updated `ThemeToggle` (shadcn `DropdownMenu` trigger button with `aria-label="Color theme"`, Lucide `Sun`/`Moon`/`Monitor`, and `DropdownMenuRadioGroup` options `System (Light/Dark)`, `Light`, `Dark`).
  - Updated `StatusPill`, `PriorityBadge`, `TicketTypeBadge`, `RoleBadge`, `UserStatusBadge` built on shadcn `Badge` + monochrome `aria-hidden="true"` Lucide icons + semantic OKLCH styles (including neutral fallback for unknown custom status/priority option keys).
  - Retained `KineticLogoMark`, `InternalLockIcon` (or Lucide `Lock` wrapper), `WaitingPauseIcon` (or Lucide `Pause` wrapper), `useDelayedPending`.

- [ ] **Step 1: Update `designPrimitives.test.tsx` with tests for `useWorkspaceTheme`, `DropdownMenu`-based `ThemeToggle`, Lucide `aria-hidden` icons, and custom option fallback**

Update `web/src/shared/__tests__/designPrimitives.test.tsx` to:
- Assert `useWorkspaceTheme('ops')` sets `document.documentElement.dataset.workspace === 'ops'` and switches to `'portal'` when re-rendered with `'portal'` (Review Focus #2).
- Assert `ThemeToggle` renders a button with `aria-label="Color theme"`, opens radio menu items (`System (Light)`, `Light`, `Dark`), persists `kinet.theme`, syncs `data-theme`, `<meta name="color-scheme">`, and cross-tab `storage` events.
- Assert `StatusPill`, `PriorityBadge` (including `'custom_p9'`), `TicketTypeBadge`, `RoleBadge`, and `UserStatusBadge` render exact accessible text labels separated from `svg[aria-hidden="true"]` Lucide icons with `data-status-slot` and `data-priority-tier` intact (Review Focus #5).

- [ ] **Step 2: Run test to verify it fails**

Run: `cd web && npx vitest run src/shared/__tests__/designPrimitives.test.tsx`
Expected: FAIL (`useWorkspaceTheme` missing; `ThemeToggle` still renders `<select>`).

- [ ] **Step 3: Implement `useWorkspaceTheme` in `web/src/shared/theme.ts` and upgrade `web/src/shared/DesignPrimitives.tsx`**

- Add `WorkspaceId` and `useWorkspaceTheme(workspace: WorkspaceId)` using `useLayoutEffect`/`useEffect` to set `document.documentElement.dataset.workspace = workspace`.
- Rewrite `ThemeToggle` using shadcn `DropdownMenu` + `DropdownMenuTrigger` (`Button variant="outline" size="sm"`) + `DropdownMenuRadioGroup` (`system` / `light` / `dark`), keeping exact `useThemePreference()` hook integration.
- Rewrite `StatusPill`, `PriorityBadge`, `TicketTypeBadge`, `RoleBadge`, and `UserStatusBadge` on top of shadcn `Badge` with Tailwind utilities referencing `kinet` OKLCH CSS variables and distinct monochrome Lucide icons (`Circle`, `CircleDot`, `Pause`, `Check`, `Ban` for status slots; `Diamond` / `AlertOctagon`, `ArrowUp`, `Minus`, `ArrowDown`, `Dot` for priority tiers; `Check` / `Ban` for user active/inactive). Keep `data-status-slot` and `data-priority-tier` attributes and neutral fallback for custom keys.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd web && npx vitest run src/shared/__tests__/designPrimitives.test.tsx && npx tsc --noEmit`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/shared/theme.ts web/src/shared/DesignPrimitives.tsx web/src/shared/__tests__/designPrimitives.test.tsx
git commit -m "feat(web): add workspace root theme sync and upgrade DesignPrimitives to shadcn/ui"
```

---

### Task 4: App Shell & Authentication (`App.tsx`, `LoginPage.tsx`)

**Files:**
- Modify: `web/src/App.tsx`
- Modify: `web/src/auth/LoginPage.tsx`
- Modify: `web/src/auth/__tests__/auth-routing.test.tsx`

**Interfaces:**
- Consumes: `useWorkspaceTheme` from `@/shared/theme`; `KineticLogoMark`, `ThemeToggle` from `@/shared/DesignPrimitives`; `Card*`, `Input`, `Label`, `Button`, `Alert*` from `@/components/ui/*`; `Loader2`, `Eye`, `EyeOff`, `AlertCircle` from `lucide-react`.
- Produces: Accessible Tailwind/shadcn `SessionLoading` shell and `LoginPage` mounting on `portal` workspace with `document.documentElement.dataset.workspace = 'portal'`.

- [ ] **Step 1: Update `auth-routing.test.tsx` for upgraded `LoginPage` and workspace sync**

Update `web/src/auth/__tests__/auth-routing.test.tsx`:
- Update the `ThemeToggle` query from `getByRole('combobox', { name: /color theme/i })` to `getByRole('button', { name: /color theme/i })`.
- Assert `document.documentElement.dataset.workspace` is `'portal'` on `/login` and transitions to `'ops'` when an operator loads `/ops` (Review Focus #2).
- Retain all existing assertions on `email`/`password` inputs, `autocomplete`, `Show password` / `Hide password` toggle (`aria-pressed`, `aria-controls`), validation focus movement, `role="alert"` error display, and demo account quick-fill buttons.

- [ ] **Step 2: Run test to verify current failures**

Run: `cd web && npx vitest run src/auth/__tests__/auth-routing.test.tsx`
Expected: FAIL on updated `ThemeToggle` role / `documentElement.dataset.workspace`.

- [ ] **Step 3: Migrate `web/src/App.tsx` (`SessionLoading`) and `web/src/auth/LoginPage.tsx`**

- In `App.tsx`, have `SessionLoading` call `useWorkspaceTheme('portal')` and render a calm centered stack with `KineticLogoMark`, wordmark, and accessible `Loader2` (`role="status"`, `aria-label={label}`).
- In `LoginPage.tsx`, call `useWorkspaceTheme('portal')`, render a centered `Card` (`w-full max-w-[26rem]`) on `bg-background`, pair `Label` + `Input` (`aria-invalid`, `aria-describedby`), inline password visibility toggle `Button` (`variant="ghost"` with `Eye`/`EyeOff`), `Alert` (`variant="destructive"`, `role="alert"`) for sign-in failures, full-width primary `Button`, and styled `Button` (`variant="outline"`) demo quick-fill buttons when `/demo.json` loads.

- [ ] **Step 4: Run tests and verify pass**

Run: `cd web && npx vitest run src/auth/__tests__/auth-routing.test.tsx && npx tsc --noEmit`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/App.tsx web/src/auth/LoginPage.tsx web/src/auth/__tests__/auth-routing.test.tsx
git commit -m "feat(web): migrate App loading shell and LoginPage to shadcn/ui"
```

---

### Task 5: Requester Portal (`PortalApp`, `PortalTicketList`, `PortalCreateTicket`, `PortalTicketDetail`)

**Files:**
- Modify: `web/src/portal/PortalApp.tsx`
- Modify: `web/src/portal/PortalTicketList.tsx`
- Modify: `web/src/portal/PortalCreateTicket.tsx`
- Modify: `web/src/portal/PortalTicketDetail.tsx`
- Modify: `web/src/portal/__tests__/portal-ui.test.tsx`

**Interfaces:**
- Consumes: `useWorkspaceTheme` from `@/shared/theme`; `KineticLogoMark`, `RoleBadge`, `ThemeToggle`, `StatusPill`, `PriorityBadge`, `TicketTypeBadge`, `useDelayedPending` from `@/shared/DesignPrimitives`; `Button`, `Card*`, `Input`, `Textarea`, `Label`, `Select*`, `Checkbox`, `Alert*`, `Skeleton`, `Separator` from `@/components/ui/*`; `toSelectValue`/`fromSelectValue` from `@/lib/utils`.
- Produces: Complete Tailwind v4 + shadcn/ui Requester Portal strictly free of PowerSync/WA-SQLite imports.

- [ ] **Step 1: Update `portal-ui.test.tsx` for shadcn `Select` / `Checkbox` / `ThemeToggle` interactions and sentinel round-trip**

Update `web/src/portal/__tests__/portal-ui.test.tsx`:
- Add a concise test helper `selectRadixOption(labelRegex, optionLabel)` to interact with Radix `Select` triggers/options in `PortalCreateTicket` (for `Ticket Type`, `Priority`, and dynamic `select` detail fields, including clearing/selecting the empty sentinel option back to `""` — Review Focus #1).
- Assert `document.documentElement.dataset.workspace === 'portal'` when `PortalApp` mounts (Review Focus #2).
- Preserve every functional assertion: ticket list cards, delayed loading, empty state, schema-driven creation, requester-only field filtering, public-only comment thread, `waiting_on_requester` auto-resume banner & notice, closed notice, and conditional `Cancel Ticket` button.

- [ ] **Step 2: Run test to verify failures against pre-migration portal views**

Run: `cd web && npx vitest run src/portal/__tests__/portal-ui.test.tsx`
Expected: FAIL on Radix `Select` / `ThemeToggle` / `documentElement.dataset.workspace` assertions.

- [ ] **Step 3: Migrate `PortalApp.tsx`, `PortalTicketList.tsx`, `PortalCreateTicket.tsx`, and `PortalTicketDetail.tsx`**

- **`PortalApp.tsx`**: Call `useWorkspaceTheme('portal')`, keep `.skip-link` -> `#portal-main` (`tabIndex={-1}`), style sticky `<header>` with `KineticLogoMark`, `RoleBadge`, user identity, `ThemeToggle`, `Sign Out` `Button`, and `.portal-page-intro` typography.
- **`PortalTicketList.tsx`**: Render `Card` panel, toolbar with `tabular-nums` ticket count and `New Request / Inquiry` primary `Button`, `Alert` (`role="alert"`) with `Retry` button, delayed `Skeleton` rows (via `useDelayedPending`), empty state card, and full-width interactive ticket row buttons with hover elevation & border accent.
- **`PortalCreateTicket.tsx`**: Render `Card` (`max-w-[44rem]`), 2-column `Ticket Type` & `Priority` shadcn `Select`s, `Input`/`Textarea` with inline validation, dynamic `<fieldset>` rendering active `requester_visible` schema fields using shadcn `Input`/`Textarea`/`Select` (with `toSelectValue`/`fromSelectValue` sentinel)/`Checkbox`, error `Alert`, and footer `Button`s.
- **`PortalTicketDetail.tsx`**: Render top toolbar (`Back to My Tickets` with `ArrowLeft`, conditional `Cancel Ticket` `Button variant="destructive"`), metadata `Card` with key/badges/title/description and clean `<dl>` grid, public comment `Card` list, `waiting_on_requester` info `Alert`, polite `role="status"` confirmation `Alert`, reply `Textarea` + `Button`, and closed notice `Alert`.

- [ ] **Step 4: Run build and verify Portal UI + bundle isolation tests pass**

Run: `cd web && npm run build && npx vitest run src/portal/__tests__/portal-ui.test.tsx src/ops/__tests__/bundle-isolation.test.ts`
Expected: PASS — Portal UI tests and bundle-isolation checks both green (zero `powersync` / `wa-sqlite` / `OpsApp` references reachable from `PortalApp`).

- [ ] **Step 5: Commit**

```bash
git add web/src/portal/PortalApp.tsx web/src/portal/PortalTicketList.tsx web/src/portal/PortalCreateTicket.tsx web/src/portal/PortalTicketDetail.tsx web/src/portal/__tests__/portal-ui.test.tsx
git commit -m "feat(web): migrate Requester Portal to shadcn/ui and Tailwind CSS v4"
```

---

### Task 6: Operator Workbench Shell, Sidebar, Tabs, Virtualized Ticket List & Shortcut Guard

**Files:**
- Modify: `web/src/ops/ticketFieldMeta.ts`
- Modify: `web/src/ops/OpsApp.tsx`
- Modify: `web/src/ops/components/TicketSidebar.tsx`
- Modify: `web/src/ops/components/WorkspaceTabs.tsx`
- Modify: `web/src/ops/components/TicketList.tsx`
- Modify: `web/src/ops/__tests__/operator-ui.test.tsx`
- Modify: `web/src/ops/__tests__/workbench.test.tsx`

**Interfaces:**
- Consumes: `useWorkspaceTheme` from `@/shared/theme`; `KineticLogoMark`, `RoleBadge`, `ThemeToggle`, `StatusPill`, `PriorityBadge`, `TicketTypeBadge`, `useDelayedPending` from `@/shared/DesignPrimitives`; `Button`, `Input`, `Select*`, `Separator`, `Badge`, `TooltipProvider` from `@/components/ui/*`; `toSelectValue`/`fromSelectValue` from `@/lib/utils`; `@tanstack/react-virtual`.
- Produces:
  - `hasOpenModalOverlay(): boolean` and updated `isEditableKeyboardTarget(target: EventTarget | null): boolean` in `web/src/ops/ticketFieldMeta.ts` recognizing Radix `[role="dialog"]`, `[role="alertdialog"]`, `[role="listbox"]`, `[role="menu"]`, `[data-slot="dialog-content"]`, `[data-slot="select-content"]`, `[data-slot="dropdown-menu-content"]` alongside `INPUT`/`TEXTAREA`/`SELECT`/`contentEditable`/`dialog[open]`.
  - Migrated `OpsApp`, `TicketSidebar`, `WorkspaceTabs`, and `TicketList`.

- [ ] **Step 1: Add failing tests for Radix overlay keyboard shortcut suppression, workspace sync, and `TicketList` Radix filter selects**

In `web/src/ops/__tests__/operator-ui.test.tsx` and `web/src/ops/__tests__/workbench.test.tsx`:
- Add a unit test asserting `isEditableKeyboardTarget` returns `true` for elements inside `[role="dialog"]`, `[role="alertdialog"]`, `[role="listbox"]`, and `[role="menu"]`, and `hasOpenModalOverlay()` returns `true` when an element with `role="dialog"` or `role="alertdialog"` is mounted even if focus is on `document.body` (Review Focus #3).
- Add a workbench test verifying pressing `c`, `/`, or `j` while a `[role="dialog"]` is open does NOT fire workbench shortcuts or change highlighted ticket row, and verifying `document.documentElement.dataset.workspace === 'ops'` on mount (Review Focus #2 & #3).
- Update `TicketList` filter interactions in tests from `fireEvent.change` on `<select>` to Radix `Select` selection, including resetting a filter back to `"All"` (`'all'` / `''`) without leaking `SELECT_EMPTY_VALUE` (Review Focus #1).

- [ ] **Step 2: Run tests to verify failures**

Run: `cd web && npx vitest run src/ops/__tests__/operator-ui.test.tsx src/ops/__tests__/workbench.test.tsx`
Expected: FAIL on new guard assertions and Radix `Select` filter queries.

- [ ] **Step 3: Implement shortcut guard and migrate `OpsApp`, `TicketSidebar`, `WorkspaceTabs`, and `TicketList`**

- **`ticketFieldMeta.ts`**: Export `hasOpenModalOverlay(): boolean` and update `isEditableKeyboardTarget(target)`.
- **`OpsApp.tsx`**: Call `useWorkspaceTheme('ops')`, wrap shell in `TooltipProvider`, guard global `c` / `/` shortcuts with `!hasOpenModalOverlay()`, style header bar with `KineticLogoMark`, `RoleBadge`, Lucide sync-status pill (`CheckCircle2` Connected, `RefreshCw` Syncing, `Loader2` Connecting, `CloudOff` Offline Ready — with `aria-hidden="true"` icons and explicit labels), `Commands` trigger `Button` with `<kbd>Ctrl+K</kbd>`, `+ New Ticket` primary `Button`, `ThemeToggle`, and `Sign Out` `Button`.
- **`TicketSidebar.tsx`**: Style `<aside>` and `<nav>` with `Queues`, `History`, and admin `Administration` groups separated by `Separator`, consistent nav buttons with `3px` active left accent bar (`aria-current="page"`), monospace prefix badges, and `tabular-nums` live counts.
- **`WorkspaceTabs.tsx`**: Retain exact WAI-ARIA roving `tabindex`, `ArrowLeft`/`ArrowRight`/`Home`/`End`, `Delete`/`Backspace`, middle-click close, and `focusRequest` logic; replace legacy classes with Tailwind styling, `3px` active bottom accent bar, inset focus rings (no clipping), and Lucide `X` close buttons.
- **`TicketList.tsx`**: Retain `@tanstack/react-virtual` `76px` fixed row height, `j`/`k`/`Enter` navigation (guarded by `!hasOpenModalOverlay()`), and `@container` row grid; upgrade filter bar to shadcn `Input` (with `Search` icon and `/` hint), shadcn `Select` dropdowns (Type, Status, Priority, Assignee), and `Clear` `Button`; style rows with instant `0ms` selection bar and crisp badges.

- [ ] **Step 4: Run tests to verify pass**

Run: `cd web && npx vitest run src/ops/__tests__/operator-ui.test.tsx src/ops/__tests__/workbench.test.tsx && npx tsc --noEmit`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/ops/ticketFieldMeta.ts web/src/ops/OpsApp.tsx web/src/ops/components/TicketSidebar.tsx web/src/ops/components/WorkspaceTabs.tsx web/src/ops/components/TicketList.tsx web/src/ops/__tests__/operator-ui.test.tsx web/src/ops/__tests__/workbench.test.tsx
git commit -m "feat(web): migrate Operator Workbench shell, sidebar, tabs, and ticket list"
```

---

### Task 7: Operator Ticket Detail, Dynamic Fields, Suggestions, Create Modal, Command Palette & Conflict Toast

**Files:**
- Modify: `web/src/ops/components/SuggestionChip.tsx`
- Modify: `web/src/ops/components/TicketDetailsFields.tsx`
- Modify: `web/src/ops/components/TicketDetail.tsx`
- Modify: `web/src/ops/components/CreateTicketModal.tsx`
- Modify: `web/src/ops/components/CommandPalette.tsx`
- Modify: `web/src/ops/components/ConflictToast.tsx`
- Modify: `web/src/ops/__tests__/operator-ui.test.tsx`
- Modify: `web/src/ops/__tests__/workbench.test.tsx`
- Modify: `web/src/ops/__tests__/ticket-suggestions.test.tsx`
- Modify: `web/src/ops/__tests__/dynamic-schema-ops.test.tsx`

**Interfaces:**
- Consumes: `Button`, `Input`, `Textarea`, `Label`, `Select*`, `Checkbox`, `Switch`, `Card*`, `Badge`, `Alert*`, `Dialog*`, `Command*`, `Separator`, `Skeleton` from `@/components/ui/*`; `toSelectValue`/`fromSelectValue` from `@/lib/utils`; `hasOpenModalOverlay` from `../ticketFieldMeta`.
- Produces: Migrated `SuggestionChip`, `TicketDetailsFields`, `TicketDetail`, `CreateTicketModal` (Radix `Dialog`), `CommandPalette` (shadcn `CommandDialog` / `cmdk`), and `ConflictToast` (`fixed z-40` persistent alert tray without `popover="manual"`).

- [ ] **Step 1: Update tests for Radix `Dialog`/`Select`, `CommandDialog`, and `ConflictToast` `z-40` layering**

Update `operator-ui.test.tsx`, `workbench.test.tsx`, `ticket-suggestions.test.tsx`, and `dynamic-schema-ops.test.tsx`:
- Update `CreateTicketModal`, `TicketDetail`, and `TicketDetailsFields` tests to drive Radix `Select` / `Checkbox` / `Dialog` controls.
- Verify `CommandPalette` opens via `Ctrl+K` / `Cmd+K`, renders `cmdk` groups (actions + synced ticket candidates), supports arrow/Enter/Escape navigation, and suppresses background workbench shortcuts while open (Review Focus #3).
- Verify `ConflictToast` renders without `popover="manual"`, carries `z-40` positioning (below `z-50` Radix modals), stays persistent across timers (never auto-dismisses), renders server vs. client conflict diffs, and transfers focus on `Dismiss` (Review Focus #4).

- [ ] **Step 2: Run tests to verify failures**

Run: `cd web && npx vitest run src/ops/__tests__/operator-ui.test.tsx src/ops/__tests__/workbench.test.tsx src/ops/__tests__/ticket-suggestions.test.tsx src/ops/__tests__/dynamic-schema-ops.test.tsx`
Expected: FAIL on migrated dialog/select/command/toast assertions.

- [ ] **Step 3: Migrate `SuggestionChip`, `TicketDetailsFields`, `TicketDetail`, `CreateTicketModal`, `CommandPalette`, and `ConflictToast`**

- **`SuggestionChip.tsx`**: Compact accent-soft inline banner with Lucide `Sparkles` icon (`aria-hidden="true"`), `tabular-nums` confidence %, and compact `Accept` (`Check`) / `Dismiss` (`X`) `Button`s.
- **`TicketDetailsFields.tsx`**: Render all 7 field kinds (`text`, `textarea`, `select`, `multi_select`, `number`, `datetime`, `boolean`) using shadcn `Input`, `Textarea`, `Select` (with `toSelectValue`/`fromSelectValue`), `Checkbox`, `Label`, and `Badge` (`Inactive`) while keeping `SuggestionChip` inline and preserving disabled/inactive historical value retention.
- **`TicketDetail.tsx`**: Upgrade header metadata (`Status`, `Priority`, `Assignee`, `Title`, `Description`, `Reopen`), Linked Tickets (link-type `Select`, search `Input`, candidate results, unlink `Button`s, `Suggested Links`), mode-reactive Comment Composer (`Public` `Globe` vs. `Internal` `Lock` switcher with amber `--color-internal-border` frame), Comment Cards + inline editor, and on-demand Audit History (`Skeleton` + recessed monospace diffs), keeping 0ms optimistic local SQLite mutations.
- **`CreateTicketModal.tsx`**: Replace native `<dialog>` with shadcn `Dialog` (`DialogContent`, `DialogHeader`, `DialogTitle`, `DialogFooter`), shadcn `Select`/`Input`/`Textarea`/`Checkbox`, `Alert` (`role="alert"`), and Title input focus on open.
- **`CommandPalette.tsx`**: Replace native `<dialog>` and manual listbox with shadcn `CommandDialog` (`shouldFilter={false}` on `Command` so local SQLite `querySyncedTicketCandidates` + action filtering stays 0ms and deterministic), retaining `Ctrl+K`/`Cmd+K` toggle and all action/ticket callbacks.
- **`ConflictToast.tsx`**: Remove `popover="manual"` and `showPopover`/`hidePopover` calls; render fixed viewport region (`fixed right-4 bottom-4 z-40 ...`, `role="region"`, `aria-label="Sync notifications"`, `aria-live="assertive"`), styling each item with shadcn `Card`/`Alert` tokens, Lucide `AlertTriangle` icon, monospace field conflict diffs (`Server value` vs `Your edit`), compact `Dismiss` `Button` (`data-toast-dismiss="true"`), and existing focus handoff.

- [ ] **Step 4: Run tests to verify pass**

Run: `cd web && npx vitest run src/ops/__tests__/operator-ui.test.tsx src/ops/__tests__/workbench.test.tsx src/ops/__tests__/ticket-suggestions.test.tsx src/ops/__tests__/dynamic-schema-ops.test.tsx && npx tsc --noEmit`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/ops/components/SuggestionChip.tsx web/src/ops/components/TicketDetailsFields.tsx web/src/ops/components/TicketDetail.tsx web/src/ops/components/CreateTicketModal.tsx web/src/ops/components/CommandPalette.tsx web/src/ops/components/ConflictToast.tsx web/src/ops/__tests__/operator-ui.test.tsx web/src/ops/__tests__/workbench.test.tsx web/src/ops/__tests__/ticket-suggestions.test.tsx web/src/ops/__tests__/dynamic-schema-ops.test.tsx
git commit -m "feat(web): migrate Operator TicketDetail, CreateModal, CommandPalette, and ConflictToast"
```

---

### Task 8: Operator Secondary & Admin Views (`ArchiveSearchView`, `UserManagement*`, `FieldCustomizationView`)

**Files:**
- Modify: `web/src/ops/components/ArchiveSearchView.tsx`
- Modify: `web/src/ops/components/UserManagementView.tsx`
- Modify: `web/src/ops/components/UserManagementDialogs.tsx`
- Modify: `web/src/ops/components/FieldCustomizationView.tsx`
- Modify: `web/src/ops/ticketFieldMeta.ts` (remove unused `syncModalDialogOpen`)
- Modify: `web/src/ops/__tests__/user-management.test.tsx`
- Modify: `web/src/ops/__tests__/field-customization.test.tsx`
- Modify: `web/src/ops/__tests__/operator-ui.test.tsx` (ArchiveSearchView tests)

**Interfaces:**
- Consumes: `Button`, `Input`, `Textarea`, `Label`, `Select*`, `Checkbox`, `Card*`, `Badge`, `Alert*`, `Table*`, `Tabs*`, `Dialog*`, `AlertDialog*`, `Skeleton`, `Separator` from `@/components/ui/*`; `toSelectValue`/`fromSelectValue` from `@/lib/utils`.
- Produces: Migrated `ArchiveSearchView`, `UserManagementView`, `UserManagementDialogs`, and `FieldCustomizationView`; cleanup of `syncModalDialogOpen`.

- [ ] **Step 1: Update tests for Radix `Select`/`Dialog`/`AlertDialog`/`Tabs` across Archive, User Management, and Field Customization**

Update `user-management.test.tsx`, `field-customization.test.tsx`, and `ArchiveSearchView` cases in `operator-ui.test.tsx`:
- Drive Radix `Select` filters/forms (including resetting Role/Status/Type filters back to empty sentinel -> `""`, verifying `SELECT_EMPTY_VALUE` never appears in API query params — Review Focus #1).
- Update `UserManagementDialogs` assertions for Radix `Dialog` / `AlertDialog` (including busy-state close guard and self-revocation warning `Alert`).
- Keep `FieldCustomizationView`'s existing inline create/edit form and direct Deactivate/Reactivate/Delete button test flows intact while updating `Tabs` and `Select` interactions.

- [ ] **Step 2: Run tests to verify failures**

Run: `cd web && npx vitest run src/ops/__tests__/user-management.test.tsx src/ops/__tests__/field-customization.test.tsx src/ops/__tests__/operator-ui.test.tsx`
Expected: FAIL on migrated control queries.

- [ ] **Step 3: Migrate `ArchiveSearchView`, `UserManagementView`, `UserManagementDialogs`, `FieldCustomizationView`, and remove `syncModalDialogOpen`**

- **`ArchiveSearchView.tsx`**: Upgrade search `<form>` (`Input`, shadcn `Select` for Type/Status/Priority/Assignee, `Checkbox` for `Include archived`, `Button` Search/Reset), delayed `Skeleton`, error `Alert`, result rows + pagination bar, and read-only `TicketDetail` preview pane.
- **`UserManagementView.tsx`**: Upgrade filter bar (`Input`, `Select`, `Button`s), sticky-header shadcn `Table` with monospace emails, `(You)` `Badge`, `RoleBadge`, `UserStatusBadge`, row action `Button`s, and pagination bar.
- **`UserManagementDialogs.tsx`**: Replace `UserDialogFrame`'s native `<dialog>` with shadcn `Dialog` (for `CreateUserDialog`, `EditUserDialog`, `ResetPasswordDialog`) and shadcn `AlertDialog` (for `ToggleUserActiveDialog`), preserving `busy` close prevention (`onInteractOutside`/`onEscapeKeyDown` prevented while `busy`), field validation, and self-session-revocation warning `Alert`.
- **`FieldCustomizationView.tsx`**: Preserve existing inline collapsible **Add Custom Field** and per-field **Edit** forms in the left column, right-column option management (`Initial`, `Reopen Target`, `Closed` flags), and direct **Deactivate / Reactivate** / **Delete** buttons; upgrade scope selector buttons, `Fields`/`Schema Audit Log` shadcn `Tabs`, two-column `Card` layout, Lucide `ArrowUp`/`ArrowDown` reorder buttons, shadcn inputs/selects/checkboxes/alerts, and `Schema Audit Log` diff cards.
- **`ticketFieldMeta.ts`**: Remove now-unused `syncModalDialogOpen` (verify zero references across `web/src/`).

- [ ] **Step 4: Run tests and typecheck**

Run: `cd web && npx vitest run src/ops/__tests__/user-management.test.tsx src/ops/__tests__/field-customization.test.tsx src/ops/__tests__/operator-ui.test.tsx && npx tsc --noEmit`
Expected: PASS and zero unused-symbol warnings.

- [ ] **Step 5: Commit**

```bash
git add web/src/ops/ticketFieldMeta.ts web/src/ops/components/ArchiveSearchView.tsx web/src/ops/components/UserManagementView.tsx web/src/ops/components/UserManagementDialogs.tsx web/src/ops/components/FieldCustomizationView.tsx web/src/ops/__tests__/user-management.test.tsx web/src/ops/__tests__/field-customization.test.tsx web/src/ops/__tests__/operator-ui.test.tsx
git commit -m "feat(web): migrate ArchiveSearch, UserManagement, and FieldCustomization to shadcn/ui"
```

---

### Task 9: Dismantle Legacy `styles.css` & Verify Full Token + Bundle Integrity

**Files:**
- Modify: `web/src/styles.css`
- Modify: `web/src/shared/__tests__/designPrimitives.test.tsx` (if token-integrity regex needs updating for Tailwind v4 syntax)

**Interfaces:**
- Consumes: All migrated TSX components in `web/src/`.
- Produces: Lean `web/src/styles.css` containing only `@font-face`, Tailwind v4 imports & `@custom-variant dark`, `@theme inline` + light/dark/workspace OKLCH tokens & shadows, `@layer base` defaults & `prefers-reduced-motion` collapse, `.skip-link`, and `@container` virtualized row helpers.

- [ ] **Step 1: Audit `web/src/` for any lingering legacy CSS classes**

Search `web/src/**/*.tsx` for obsolete class prefixes (`ops-`, `portal-`, `shell-panel`, `auth-card`, `btn-primary`, `btn-secondary`, `form-alert`, `theme-toggle`) and replace any remaining stragglers with Tailwind utilities or shadcn primitives.

- [ ] **Step 2: Strip legacy monolithic component rules from `web/src/styles.css`**

Remove all obsolete legacy component rules from `web/src/styles.css` (reducing it from ~3,100 lines to the concise token + base + `@container` foundation). Keep:
- `@font-face` (`Inter Variable`, `JetBrains Mono Variable`)
- `@import "tailwindcss";` and `@import "tw-animate-css";`
- `@custom-variant dark (&:where([data-theme=dark], [data-theme=dark] *));`
- `@theme inline` semantic token aliases
- `:root`, `html[data-theme="dark"]`, `@media (prefers-color-scheme: dark)` (including `--surfaces-portal-shadow-panel`, `--surfaces-shadow-toast`, `--surfaces-shadow-dialog`), `[data-workspace="ops"]`, and `[data-workspace="portal"]` variable definitions
- `@layer base` defaults, focus-visible / tabular-nums helpers, global `@media (prefers-reduced-motion: reduce)` collapse, `.skip-link`, and virtualized `TicketList` `@container` rules.

- [ ] **Step 3: Run full production build and full Vitest suite**

Run: `cd web && npm run build && npm test -- --run`
Expected:
- `tsc --noEmit && vite build` succeeds cleanly.
- Every single Vitest suite PASSES, including `designPrimitives.test.tsx` (zero dangling `var(...)` references + dark fallback shadows) and `bundle-isolation.test.ts` (strict zero-WASM / zero-PowerSync boundary for `PortalApp` and entry chunk — Review Focus #5).

- [ ] **Step 4: Commit**

```bash
git add web/src/styles.css web/src/shared/__tests__/designPrimitives.test.tsx
git commit -m "refactor(web): remove legacy monolithic styles.css rules after Tailwind v4 migration"
```

---

### Task 10: Synchronize Developer Docs & Bilingual Manual (`DESIGN.md`, `AGENTS.md`, `website/`)

**Files:**
- Modify: `DESIGN.md`
- Modify: `AGENTS.md`
- Modify: `website/docs/guides/operator-workbench.md`
- Modify: `website/docs/architecture/overview.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/operator-workbench.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/architecture/overview.md`

**Interfaces:**
- Consumes: Final implemented architecture, package versions, and Lucide sync status indicators.
- Produces: Synchronized developer documentation and bilingual EN/JA Docusaurus manual verified by `website` build.

- [ ] **Step 1: Update `DESIGN.md` and `AGENTS.md`**

- **`DESIGN.md`**: Update architecture/styling sections to document Tailwind CSS v4 (`@tailwindcss/vite`, `@theme inline`), shadcn/ui (`web/src/components/ui/` on Radix UI + `cmdk`) + `lucide-react` icons, `document.documentElement.dataset.workspace` propagation for portaled overlays, `z-40` persistent `ConflictToast` below `z-50` Radix modals (replacing `<dialog>` / `popover="manual"` references), and `DropdownMenu`-based `ThemeToggle`.
- **`AGENTS.md`**: Update Repository Layout / Toolchain / Design System sections to reflect Tailwind CSS v4, shadcn/ui (`web/src/components/ui/`), and `lucide-react`.

- [ ] **Step 2: Update bilingual manual pages (`en` & `ja`)**

- Update `website/docs/guides/operator-workbench.md` and `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/operator-workbench.md` so the **Sync status badge** table describes the icon-paired status labels (`Connected`, `Syncing`, `Connecting`, `Offline Ready`) accurately without referencing obsolete literal Unicode glyphs (`●`, `↻`, `◌`, `◇`), keeping matching `{#anchor}` slugs.
- Update `website/docs/architecture/overview.md` and `website/i18n/ja/docusaurus-plugin-content-docs/current/architecture/overview.md` if needed so frontend technology descriptions stay accurate without leaking internal developer plumbing.

- [ ] **Step 3: Run full verification across `web/` and `website/`**

Run:
```bash
cd web && npm run build && npm test -- --run
cd ../website && npm run build
```
Expected: Both `web/` production build + all Vitest suites and multi-locale Docusaurus `website/` build (`en` & `ja`) succeed with zero errors or broken links.

- [ ] **Step 4: Commit**

```bash
git add DESIGN.md AGENTS.md website/docs/guides/operator-workbench.md website/docs/architecture/overview.md website/i18n/ja/docusaurus-plugin-content-docs/current/guides/operator-workbench.md website/i18n/ja/docusaurus-plugin-content-docs/current/architecture/overview.md
git commit -m "docs: update DESIGN.md, AGENTS.md, and bilingual manual for shadcn/ui and Tailwind v4"
```
