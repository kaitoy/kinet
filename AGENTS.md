# kinet

A fast, local-first ITSM ticket management application built with a Rust (`Axum` + `SQLx`) backend API, PostgreSQL + PowerSync real-time synchronization, and a single-origin React/TypeScript SPA (`kinet-web`) with role-based code splitting. [README.md](README.md) provides the user-facing overview (features, architecture, quick start). Developer-facing specifications and design documentation live under [docs/](docs/) and [DESIGN.md](DESIGN.md).

## Repository layout

```text
kinet/
├── crates/
│   ├── kinet-api/          # Rust API server (Axum, SQLx, RS256 JWT/JWKS, sync upload, portal, archive search)
│   └── resend-smtp-bridge/ # Lightweight Rust SMTP-to-Resend HTTPS bridge sidecar for IPv6-only AWS deployments
├── web/               # Single-origin React 19 + TypeScript + Tailwind CSS v4 + Vite SPA (pnpm)
│   └── src/
│       ├── auth/      # Login UI and AuthContext session provider
│       ├── components/
│       │   └── ui/    # Shared shadcn/ui primitives (Radix UI + cmdk, zero PowerSync/WASM imports)
│       ├── lib/       # Shared UI helpers (cn, Radix Select empty-value sentinels)
│       ├── ops/       # /ops/* Operator Workbench (PowerSync + WA-SQLite WASM/OPFS)
│       ├── platform/  # /platform/* super admin workspace (REST-only, zero WASM)
│       ├── portal/    # /portal/* Requester Portal (lightweight REST-only, zero WASM)
│       └── shared/    # Shared API client, domain types, schema helpers, DesignPrimitives, theme hooks
├── infra/             # Container and service configuration (nginx/, postgres/, powersync/)
├── scripts/           # Verification and automation scripts (e2e-verify.mjs)
├── docs/              # Developer-facing design specs and implementation plans
├── website/           # User and operator manual site (Docusaurus -> GitHub Pages, when present)
├── mise.toml          # Local development toolchain pins (Node.js, pnpm)
└── docker-compose.yml # Local full-stack development and E2E compose stack
```

## Language convention

All documentation, code comments, commit messages, pull request descriptions, and GitHub issues must be written in **English**.

The only exception is `website/i18n/ja/`, which holds Japanese translations of the user/operator manual. (Historical design and plan documents already checked in under `docs/superpowers/` may remain as-is, but all new documentation must be written in English.)

## Toolchain versions

Current pinned toolchains and container base images across the repository:

| Component | Current pin | Source file(s) |
|---|---|---|
| Rust | `rust:1-bookworm` builder (`debian:bookworm-slim` runtime), `edition = "2021"` | `crates/kinet-api/Dockerfile`, `crates/kinet-api/Cargo.toml`, `crates/resend-smtp-bridge/Dockerfile`, `crates/resend-smtp-bridge/Cargo.toml` |
| Node.js | `node:26-alpine` builder, `26.14.0` locally via `mise` (`@types/node ^26.6.12`) | `mise.toml`, `web/Dockerfile`, `web/package.json`, `.github/workflows/pages.yml`, `infra/aws/bootstrap.sh`, `infra/aws/demo-reset.sh` |
| Frontend package manager | `pnpm` (`12.26.0`, managed locally via `mise` and in Docker via `ghcr.io/pnpm/pnpm:12.26.0-alpine`; `pnpm install --frozen-lockfile` with `web/pnpm-lock.yaml` and `website/pnpm-lock.yaml`) | `mise.toml`, `web/Dockerfile`, `web/package.json`, `web/pnpm-lock.yaml`, `web/pnpm-workspace.yaml`, `website/package.json`, `website/pnpm-lock.yaml`, `website/pnpm-workspace.yaml`, `.github/workflows/pages.yml` |
| Frontend styling | Tailwind CSS v4 (`tailwindcss ^4.3.5`, `@tailwindcss/vite ^4.3.5`, `tw-animate-css ^1.5.0`) | `web/package.json`, `web/vite.config.ts`, `web/src/styles.css` |
| Frontend UI & icons | shadcn/ui (`new-york` style), Radix UI primitives (`@radix-ui/react-*`), `cmdk ^1.1.1`, `class-variance-authority ^0.7.1`, `clsx ^2.1.1`, `tailwind-merge ^3.7.3`, `lucide-react ^1.92.0` | `web/package.json`, `web/pnpm-lock.yaml`, `web/components.json` |
| Nginx | `nginx:alpine` runtime | `web/Dockerfile`, `infra/nginx/default.conf` |
| PostgreSQL | `postgres:17` (`wal_level=logical` on primary) | `docker-compose.yml` (`postgres`, `postgres-powersync-storage`), `infra/aws/docker-compose.yml` (`postgres`, `db-init`) |
| PowerSync | `journeyapps/powersync-service:latest` (`@powersync/web ^2.7.1`, `@powersync/react ^2.3.0`, `@journeyapps/wa-sqlite ^2.0.10`) | `docker-compose.yml`, `infra/aws/docker-compose.yml`, `web/package.json` |
| Attachment object storage | `object_store` crate (`aws` feature) in `kinet-api`; `adobe/s3mock:latest` as the local S3-compatible dev service (MinIO no longer publishes public images) | `crates/kinet-api/Cargo.toml`, `docker-compose.yml` (`object-storage`) |

Treat the root `mise.toml` as the single source of truth for `mise`-managed local development toolchains (`node`, `pnpm`), and run `mise install` after cloning or modifying it.

When bumping any toolchain or runtime image version, update every file that pins the same tool in the **same change**:

| Tool / runtime | Files to update together |
|---|---|
| Rust | `crates/kinet-api/Dockerfile` (`rust:...` builder tag), `crates/kinet-api/Cargo.toml` (`edition` / `rust-version` if set), `crates/resend-smtp-bridge/Dockerfile`, `crates/resend-smtp-bridge/Cargo.toml`, `mise.toml` (when pinned), and CI workflows (when present) |
| Node.js | `mise.toml`, `web/Dockerfile` (`node:...` builder tag), `web/package.json` (`@types/node` / `engines` if set), `website/package.json` (when present), `.github/workflows/pages.yml`, `infra/aws/bootstrap.sh`, and `infra/aws/demo-reset.sh` |
| pnpm / dependencies | `mise.toml`, `web/Dockerfile` (`ghcr.io/pnpm/pnpm:...` stage tag), `web/package.json` (`packageManager`), `web/pnpm-lock.yaml`, `web/pnpm-workspace.yaml` (required by `pnpm install --frozen-lockfile` in `web/Dockerfile`), `web/components.json` (when UI library settings change), `website/package.json`, `website/pnpm-lock.yaml`, `website/pnpm-workspace.yaml`, and `.github/workflows/pages.yml` |
| PostgreSQL | `docker-compose.yml` (both `postgres` and `postgres-powersync-storage` image tags), `infra/aws/docker-compose.yml` (`postgres` and `db-init` image tags), and `infra/postgres/init-replication.sql` / `infra/aws/db-init.sql` if logical replication settings change |
| PowerSync | `docker-compose.yml` (`powersync` image tag), `infra/aws/docker-compose.yml`, `infra/powersync/powersync.yaml`, `infra/aws/powersync.yaml`, `infra/powersync/sync-rules.yaml`, and compatible `@powersync/web` / `@powersync/react` / `@journeyapps/wa-sqlite` versions in `web/package.json` and `web/pnpm-lock.yaml` |
| Nginx | `web/Dockerfile` (`nginx:...` runtime tag) and `infra/nginx/default.conf` |

## Documentation comments

When adding or modifying any public/exported symbol, write and maintain its documentation comment in the same change:

- **Rust (`crates/kinet-api/`)** — use `///` doc comments on public modules, structs, enums, traits, and functions, and `//!` module-level doc comments where appropriate.
- **TypeScript (`web/`)** — use JSDoc (`/** ... */`) on exported components, hooks, functions, types, and interfaces.

A change that adds or modifies a public or exported symbol without updating its documentation comment is not considered done.

## Linting, formatting, and type checks

Run all applicable static checks and fix every warning or error before committing:

### Backend (`crates/kinet-api/`)

```bash
cd crates/kinet-api
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

### Frontend (`web/`)

```bash
cd web
pnpm exec tsc --noEmit
pnpm run build
```

Notes:
- `web/tsconfig.json` enforces `strict`, `noUnusedLocals`, `noUnusedParameters`, `noFallthroughCasesInSwitch`, and `noUncheckedSideEffectImports`.
- `pnpm run build` runs `tsc --noEmit && vite build` and writes the production bundle to `web/dist/` (which is also inspected by the bundle-isolation test).
- Follow existing frontend formatting conventions (2-space indentation, single quotes in TypeScript, semicolons, trailing commas). When a dedicated frontend linter/formatter (e.g., Biome, ESLint, or Prettier) is configured in `web/package.json`, run its check script and resolve all findings before committing.

## Design system & UI consistency

Colors, typography, spacing, surfaces, and component styles are defined in [DESIGN.md](DESIGN.md) and implemented using Tailwind CSS v4 (`@tailwindcss/vite`, `@theme inline`, `@custom-variant dark`) with OKLCH workspace tokens in `web/src/styles.css`, shadcn/ui primitives in `web/src/components/ui/`, utility helpers in `web/src/lib/utils.ts`, and domain primitives in `web/src/shared/DesignPrimitives.tsx`. Consult [DESIGN.md](DESIGN.md) whenever adding or modifying UI.

### Shared components and tokens

- Pages and views sharing structural elements (alerts, buttons, cards, badges, dialogs, alert-dialogs, dropdown menus, selects, tabs, tables, switches, checkboxes, skeletons, tooltips) must reuse `web/src/components/ui/`, `web/src/shared/DesignPrimitives.tsx`, and Tailwind v4 semantic tokens (`--color-*`, `--radius-*`, `bg-card`, `text-foreground`, `border-border`) — never duplicate markup, reintroduce legacy monolithic CSS rules, or fall back to native `<dialog>` / `<progress>` elements or raw Unicode status glyphs.
- Every workspace and auth root (`OpsWorkspaceShell`, `PortalApp`, `LoginPage`, `SessionLoading`) must call `useWorkspaceTheme('ops' | 'portal')` (`web/src/shared/theme.ts`) so portaled Radix UI overlays mounted under `document.body` inherit the active workspace's tokens.
- Keep `ConflictToast` (`fixed z-40`) strictly below `z-50` Radix overlays and suppressed when modal dialogs (`CreateTicketModal`, `CommandPalette`) are open.
- If no suitable shared primitive or token exists yet, extend `web/src/components/ui/` or `web/src/shared/DesignPrimitives.tsx` rather than copying markup.

### Architectural UI boundaries (CRITICAL)

`kinet-web` serves strictly separated workspaces from a single origin via route-level `React.lazy` code splitting in `web/src/App.tsx`:

- **Operator Workbench (`/ops/*`, `web/src/ops/`)**: 0ms local-first experience backed by PowerSync Web SDK + WA-SQLite (WASM + OPFS) and optimistic local mutations. Routine list, filter, sort, detail, and status transitions must read/write locally without network-blocking spinners.
- **Requester Portal (`/portal/*`, `web/src/portal/`)**: Lightweight, REST-only UI with **zero WASM and zero PowerSync overhead**. Never import anything from `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite` into `web/src/components/ui/`, `web/src/lib/`, `web/src/portal/`, `web/src/auth/`, or `web/src/shared/`. The same rule covers **Platform Administration** (`/platform/*`, `web/src/platform/`). This boundary is automatically enforced by `web/src/ops/__tests__/bundle-isolation.test.ts`.

### Tenant isolation (CRITICAL)

- Every query on business data filters by the caller's `tenant_id` (from `AdminUser` / `OperatorUser` / `RequesterUser`), and an ID of another tenant yields `404`. Match emails only within one tenant.
- New business tables carry `tenant_id NOT NULL` without a default, with composite foreign keys `(tenant_id, …)`. Synced tables also need `tenant_id = bucket.tenant_id` in `infra/powersync/sync-rules.yaml`.
- A super admin browsing a tenant is read-only: the extractors reject their non-`GET` requests, and the workbench hides controls with `EditOnly` (`web/src/ops/readOnly.tsx`).
- Cover new endpoints in `crates/kinet-api/tests/tenancy_test.rs`.

## List endpoints

Every `GET` that returns a collection must be paged, filtered and sorted the same way:

- Build it with `fetch_page` and a `ListColumn` table (`crates/kinet-api/src/query.rs`), document it with `PageParams`, and return `Page<T>` (`{ items, total, limit, offset }`).
- Parameters: `limit` (1 to 1000, default 20), `offset`, `s=-created_at,name` to sort, and repeatable `q=field:op:value` to filter. Do not add `sort_by`, `sort_dir` or one-off filter parameters.
- In `web/`, build the query with `buildListQuery` (`web/src/shared/listQuery.ts`). Screens showing a page must sort and filter through the API, not over the loaded rows.
- `list_endpoints_share_paging_filter_and_sort_parameters` in `crates/kinet-api/src/openapi.rs` enforces this. Exempt an endpoint there only when its size is fixed, and give the reason.

## Keeping tests in sync

Whenever modifying API routes, request/response schemas, sync rules, Tailwind tokens, shared UI primitives, DOM structure, or bundle boundaries, update every affected unit, component, and integration test **in the same change**.

Run the test suites before marking any change done:

### Backend (`crates/kinet-api/`)

```bash
cd crates/kinet-api
cargo test
```

- Integration tests under `crates/kinet-api/tests/` use `#[sqlx::test(migrations = "./migrations")]` and require a reachable PostgreSQL instance via `DATABASE_URL` (for example, `docker compose up -d postgres`).
- Run `cargo test --lib` for fast unit-only checks when iterating without a database, then run full `cargo test` with PostgreSQL before finishing backend changes.

### Frontend (`web/`)

```bash
cd web
pnpm run build
pnpm test --run
```

- Always run `pnpm run build` before `pnpm test --run` when modifying frontend code or build config: `web/src/ops/__tests__/bundle-isolation.test.ts` inspects `web/dist/assets/` to verify that `PortalApp` and the entry chunk never statically reference `OpsApp`, `powersync`, or `wa-sqlite`.

### Full-stack E2E verification

When changing Dockerfiles, Nginx proxy rules, PowerSync configuration, or cross-service flows, verify the complete Docker Compose stack:

```bash
docker compose up -d --build
node scripts/e2e-verify.mjs
```

All tests must pass. A change is not complete while tests are failing.

## Keeping the manual site & API contract in sync

### User/operator manual vs. developer documentation

Keep a strict audience boundary between the Docusaurus manual site (`website/docs/`) and in-repository developer documentation:

| Audience | Content | Lives in |
|---|---|---|
| **Users & operators** (using or operating `kinet`) | Feature guides, UI workflows, deployment/operations guides, configuration reference | `website/docs/` (English) and `website/i18n/ja/docusaurus-plugin-content-docs/current/` (Japanese) |
| **Developers & contributors** (building `kinet`) | Repository conventions, toolchain & test setup, design system, architecture specs, implementation plans | `AGENTS.md`, `DESIGN.md`, `docs/`, `README.md` |

On manual pages under `website/docs/`, describe what the reader sees and does (UI labels, screen names, observable behavior, operator configuration) rather than internal implementation details (Rust module names, internal database columns, or developer-only plumbing).

### Keeping the manual site up to date (`en` & `ja`)

Whenever a change introduces any of the following, update the manual site in the **same change** (once `website/` is present):

- **New or changed user-visible feature** — any capability added or altered in the Operator Workbench or Requester Portal
- **Architecture change** — modifications to how services, sync, auth, or storage interact
- **Technology stack change** — adding, removing, or replacing a framework, runtime, database, or major dependency

Bilingual manual rules:
- Update both the English original (`website/docs/`) and the Japanese translation (`website/i18n/ja/docusaurus-plugin-content-docs/current/`) in the same change so locales never drift.
- Use relative `.md` links for cross-page references so Docusaurus resolves them per locale and catches broken links at build time.
- Add explicit `{#anchor}` heading IDs on translated headings matching the English slug so cross-page anchor links work identically in Japanese.
- Verify the manual build succeeds across locales before finishing (e.g., `cd website && pnpm run build`).

### Keeping the OpenAPI spec & generated TypeScript API bindings in sync

When OpenAPI export (`crates/kinet-api/openapi.json`) and TypeScript client generation (`web/src/generated/api/`) are configured in the repository, never hand-edit generated files. Whenever backend routes, parameters, or request/response schemas change, update the contract in the **same change**:

1. **Regenerate the OpenAPI specification** from `crates/kinet-api` to update `crates/kinet-api/openapi.json` (via the configured OpenAPI export command in `crates/kinet-api`).
2. **Regenerate the TypeScript bindings** in `web/src/generated/api/` from `crates/kinet-api/openapi.json` (via the generator script in `web/package.json`).
3. **Update frontend API callers** in `web/src/shared/api.ts` (and any affected `ops/` or `portal/` modules) if generated operation names or schema types changed.
4. **Verify compilation and tests**:

```bash
cd web
pnpm run build
pnpm test --run
```

(Until OpenAPI code generation is enabled, keep the hand-written request/response contracts in `web/src/shared/types.ts` and `web/src/shared/api.ts` strictly synchronized with the Rust handlers in `crates/kinet-api/src/`.)
