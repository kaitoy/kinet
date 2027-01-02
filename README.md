# kinet

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/img/logo-dark.svg" />
  <img src="assets/img/logo.svg" alt="kinet" width="220" />
</picture>

**kinet is a zero-latency, local-first ITSM ticket management platform built with Rust, PowerSync, PostgreSQL, and React.** It eliminates the network round-trip tax of traditional enterprise service desks: IT operators query, filter, sort, and update active tickets directly against an in-browser OPFS SQLite database with 0ms perceived latency, while end-user requesters interact through a lightweight, strictly isolated REST-only portal.

🚀 **[Try the live demo](https://kinet-demo.kaitoy.xyz)** · 📖 **[Read the manual](https://kaitoy.github.io/kinet/)** ([日本語](https://kaitoy.github.io/kinet/ja/))

## Live demo

A public demo environment is running at **<https://kinet-demo.kaitoy.xyz>**.

Open the sign-in page and click **Create an account** to create your own temporary tenant with full administrator access—from there you can try the **Operator Workbench (`/ops`)**, add requester accounts to test the zero-WASM **Requester Portal (`/portal`)**, and customize ticket fields and queues.

- **Daily reset:** Temporary tenants and visitor data automatically reset every day at **03:00 JST** (`18:00 UTC`). Please do not enter sensitive or personal information.
- **Tenant subdomains:** Wildcard DNS and TLS are enabled so your tenant can also be accessed directly at `https://<tenant>.kinet-demo.kaitoy.xyz/login` without typing a tenant name.
- **Deploy your own:** The demo runs on AWS Free Tier (single EC2 instance with Docker Compose + CloudFront) using the CloudFormation stack in [infra/aws/README.md](infra/aws/README.md).

## Features

| | |
|---|---|
| **[0ms local-first Operator Workbench](https://kaitoy.github.io/kinet/docs/guides/operator-workbench)** | Powered by PowerSync Web SDK and WA-SQLite on OPFS (Origin Private File System), active tickets stay synced locally in the browser. Virtualized ticket lists (`@tanstack/react-virtual`), instant filters, keyboard navigation, and a command palette respond without waiting on the network. |
| **[6 ITSM ticket types](https://kaitoy.github.io/kinet/docs/concepts/ticket-types)** | First-class support for `Incident` (`INC-`), `Change Request` (`CHG-`), `Inquiry` (`INQ-`), `Problem` (`PRB-`), `Release` (`REL-`), and `Request` (`REQ-`), each with validated status workflows, type-specific `details` JSONB schemas, and cross-ticket traceability links (`caused_by`, `resolved_by`, `included_in`, `duplicates`, `related_to`). |
| **[Real-time multi-operator sync & audit trail](https://kaitoy.github.io/kinet/docs/concepts/sync-and-conflicts)** | Optimistic local writes queue through `POST /api/v1/sync/upload` and stream across connected operators via PostgreSQL logical replication. Disjoint concurrent edits auto-merge cleanly; same-field collisions return `409 Conflict` with toast feedback, and every mutation is recorded in append-only `ticket_audit_logs`. |
| **[100k+ ticket archive search & reopen](https://kaitoy.github.io/kinet/docs/guides/archive-search)** | A daily background scheduler archives tickets closed for more than 90 days (`ARCHIVE_AFTER_DAYS`) to keep local OPFS databases fast and bounded. Full-history `pg_trgm` search queries all 100k+ tickets on PostgreSQL, and reopening an archived ticket immediately streams it back into active sync. |
| **[Ticket & comment attachments](https://kaitoy.github.io/kinet/docs/guides/tickets#attaching-files)** | Drag-and-drop, file-picker, and clipboard-screenshot uploads to tickets and comments, stored in S3-compatible object storage (AWS S3, Cloudflare R2, MinIO). Files are `public` or `internal`, streamed through `kinet-api` with per-request authorization, and only their metadata syncs to OPFS. |
| **[Strict role separation & zero-WASM Requester Portal](https://kaitoy.github.io/kinet/docs/guides/requester-portal)** | Route-level code splitting keeps `/portal/*` completely free of `@powersync/web` and SQLite WASM. Requesters use lightweight REST endpoints restricted to their own `Inquiry` and `Request` tickets and `public` comments only, with automatic shadow-requester ticket linking by email on first sign-in. |
| **[Automation rules](https://kaitoy.github.io/kinet/docs/guides/automation)** | Administrators define when/if/then rules that assign, update, and comment on tickets, close stale ones, update linked tickets, and notify people. They run in the background under the same validation and approval gates as manual edits, with loop protection, dry runs on real tickets, and an execution log. |
| **[API keys for scripts](https://kaitoy.github.io/kinet/docs/guides/integrations)** | Administrators issue scoped, revocable API keys with which scripts and monitoring tools read, create, update, and comment on tickets as a service account. |
| **[Alert ingestion](https://kaitoy.github.io/kinet/docs/guides/integrations#alerts)** | Prometheus Alertmanager, Grafana, Datadog, and any tool that can post JSON open `Incident` tickets, deduplicated by fingerprint and annotated or moved when the alert is resolved. |
| **[MCP server for AI agents](https://kaitoy.github.io/kinet/docs/guides/ai-agents)** | Claude Code, Claude, and other MCP clients connect to `/mcp` with OAuth 2.1 and search, create, update, link, and comment on tickets and read and upload attachments as the signed-in user, and react to the user's notifications in real time, under the same permissions, approval gates, and audit trail as the web app. |
| **[HA-ready & extensible auth boundary](https://kaitoy.github.io/kinet/docs/architecture/authentication)** | Stateless Rust API nodes, PostgreSQL 17 logical replication, and a dedicated PowerSync bucket storage database keep scaling clean. Local Argon2id authentication issues short-lived RS256 JWTs verified via `/.well-known/jwks.json`, designed so an external OIDC IdP (such as Keycloak) can be plugged in without changing PowerSync rules or domain authorization. |

## Architecture

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/img/readme-architecture-dark.svg" />
  <img src="assets/img/readme-architecture.svg" alt="kinet system architecture diagram showing single-origin Nginx proxy routing the Operator Workbench (OPFS SQLite WASM + PowerSync SDK) and zero-WASM Requester Portal to kinet-api (Rust/Axum) and PowerSync Service backed by PostgreSQL 17 logical replication and isolated bucket storage." />
</picture>

kinet splits read and write paths (CQRS) behind a single-origin Nginx reverse proxy (`kinet-web`):

- **Single-origin role-split SPA**: `kinet-web` serves static assets and lazily splits `/ops/*` (Operator Workbench) from `/portal/*` (Requester Portal). Operators download the PowerSync Web SDK and WA-SQLite WASM; requesters never download WASM or open a sync stream. Nginx proxies `/api/*`, `/.well-known/*`, `/healthz`, and `/readyz` to `kinet-api:8080`, and proxies `/powersync/*` to `powersync:8080` with response buffering disabled for NDJSON/WebSocket streaming.
- **CQRS writes & authoritative validation**: Operator mutations commit optimistically to local OPFS SQLite and upload via `POST /api/v1/sync/upload`. `kinet-api` validates RS256 JWTs, role permissions, ticket-type workflows, and field-level versions inside a PostgreSQL transaction while appending to `ticket_audit_logs`.
- **Real-time WAL replication & 90-day active window**: PostgreSQL 17 (`wal_level=logical`) streams committed changes from the `powersync` publication to PowerSync Service, which stores bucket state in a dedicated PostgreSQL instance (`postgres-powersync-storage`). Sync rules (`infra/powersync/sync-rules.yaml`) verify `kinet_role IN ('operator', 'admin')` via JWKS and replicate only active (`is_archived = false`) rows. Older closed tickets remain searchable via `GET /api/v1/tickets/search` and can be reopened back into the active window at any time.

See the [architecture overview](https://kaitoy.github.io/kinet/docs/architecture/overview) for details on high-availability deployment and conflict resolution.

## Quick start

The entire local stack — PostgreSQL 17 (`postgres`), isolated PowerSync storage (`postgres-powersync-storage`), `kinet-api`, `powersync`, and `kinet-web` — starts with [docker-compose.yml](docker-compose.yml):

```bash
docker compose up --build -d
```

Wait for all services to report healthy (`docker compose ps`). On startup, `kinet-api` automatically runs database migrations (`crates/kinet-api/migrations/`) and generates an ephemeral RS256 signing keypair when `JWT_PRIVATE_KEY_PEM` is unset.

### 1. Seed the initial administrator account

No user accounts are hardcoded in migrations. Create the first administrator using the built-in `seed-admin` CLI subcommand (use `seed-operator` if you need to seed a non-admin operator account directly from the CLI):

```bash
docker compose exec kinet-api kinet-api seed-admin \
  --email admin@kinet.local \
  --name "Kinet Admin" \
  --password "change-me-local-pw"
```

### 2. Open the application

| URL | Purpose |
|---|---|
| **<http://localhost:3000>** | Single-origin web app (redirects to `/login`, then `/ops` for admins and operators, or `/portal` for requesters) |
| **<http://localhost:8080/healthz>** | Direct `kinet-api` liveness probe (`/readyz` checks PostgreSQL readiness) |
| **<http://localhost:8080/.well-known/jwks.json>** | Public RS256 JWKS endpoint consumed by PowerSync |

Sign in at **<http://localhost:3000/login>** with the tenant name `default` and the administrator credentials you seeded above to open the **Operator Workbench** (`/ops`).

To create and manage additional `admin`, `operator`, and `requester` accounts (requesters sign into `/portal`), open the **Users** screen under **Administration** in the Operator Workbench sidebar or call the `/api/v1/users` REST API (`GET /api/v1/users`, `POST /api/v1/users`, `PATCH /api/v1/users/{id}`, `POST /api/v1/users/{id}/reset-password`; see [scripts/e2e-verify.mjs](scripts/e2e-verify.mjs) for a full example).

### 3. Run the end-to-end verification script (optional)

With the Compose stack running and an administrator seeded (defaults: `admin@kinet.local` / `kinet-e2e-admin-pw`; optionally pass `KINET_OPERATOR_EMAIL` / `KINET_OPERATOR_PASSWORD` to also test a pre-seeded operator), you can verify health probes, RS256 JWKS, admin user management (`/api/v1/users` RBAC, updates, password resets & session revocation), live PowerSync streaming, disjoint merge + `409` conflict handling, shadow-requester linking, requester isolation, archive search/reopen, and zero-WASM portal bundle isolation in one command:

```bash
KINET_ADMIN_EMAIL=admin@kinet.local \
KINET_ADMIN_PASSWORD=change-me-local-pw \
node scripts/e2e-verify.mjs
```

### Key environment variables

Defaults in [docker-compose.yml](docker-compose.yml) are intended for local development only. For non-local deployments, override database credentials and configure persistent RS256 keys:

| Variable | Default (Compose / `kinet-api`) | Description |
|---|---|---|
| `POSTGRES_PASSWORD` | `kinet` | Primary PostgreSQL password in Compose (propagated to `postgres`, `kinet-api`, and `powersync`) |
| `POWERSYNC_STORAGE_PASSWORD` | `powersync` | PowerSync storage PostgreSQL password in Compose (propagated to `postgres-powersync-storage` and `powersync`) |
| `DATABASE_URL` | `postgres://kinet:${POSTGRES_PASSWORD:-kinet}@postgres:5432/kinet` | PostgreSQL connection URL (required by `kinet-api`; overridden in Compose via `KINET_DATABASE_URL`) |
| `JWT_PRIVATE_KEY_PEM` | *(unset — ephemeral dev keypair)* | PKCS#8 PEM private key for RS256 JWT signing; required across restarts and multi-node deployments |
| `JWT_PUBLIC_KEY_PEM` | *(derived from private key)* | Optional PEM public key sanity-checked against `JWT_PRIVATE_KEY_PEM` |
| `JWT_SECONDARY_PUBLIC_KEY_PEM` | *(unset)* | Previous RS256 public key published alongside the active key in JWKS for zero-downtime key rotation |
| `JWT_ISSUER` | `kinet-api` | `iss` claim in issued JWTs |
| `JWT_ACCESS_TTL_SECS` | `900` | Access token lifetime in seconds (`1`–`900`) |
| `REFRESH_TTL_DAYS` | `30` | Refresh cookie lifetime in days (`>= 1`) |
| `ARCHIVE_AFTER_DAYS` | `90` | Days after closing before a ticket and its comments/links are archived out of active sync (`>= 1`) |
| `COOKIE_SECURE` | `false` | Set `true` when serving behind HTTPS |
| `APP_BASE_URL` | *(unset)* | Main public address; tenants are its subdomains, and links in emails point to it |
| `SIGNUP_ENABLED` | `false` | Let visitors [create their own tenant](https://kaitoy.github.io/kinet/docs/concepts/tenants#sign-up); also needs `APP_BASE_URL` and SMTP settings |
| `MAX_TENANTS` | *(unset — no limit)* | Most tenants the deployment may hold, including `default` |
| `CORS_ALLOWED_ORIGINS` | `http://localhost:3000,http://localhost:5173` | Comma-separated allowed origins (wildcard `*` is rejected because credentials are enabled) |
| `STORAGE_BUCKET` / `STORAGE_ENDPOINT` / `STORAGE_REGION` / `STORAGE_ACCESS_KEY_ID` / `STORAGE_SECRET_ACCESS_KEY` | Bundled local `object-storage` service in Compose; *(unset — attachments disabled)* in `kinet-api` | S3-compatible attachment storage; see the [configuration reference](https://kaitoy.github.io/kinet/docs/operations/configuration#attachment-storage-optional) |
| `ATTACHMENT_MAX_BYTES` | `26214400` (25 MiB) | Maximum attachment size |
| `KINET_WEB_PORT` / `KINET_API_PORT` / `POWERSYNC_PORT` / `POSTGRES_PORT` | `3000` / `8080` / `8081` / `5432` | Loopback (`127.0.0.1`) host port bindings for Docker Compose services |

## Documentation

The full user, operator, and architecture manual is published at **<https://kaitoy.github.io/kinet/>** ([日本語](https://kaitoy.github.io/kinet/ja/)).

| Section | What it covers |
|---|---|
| [Introduction](https://kaitoy.github.io/kinet/docs/intro) | Why kinet exists, local-first ITSM goals, and core capabilities |
| [Quick start](https://kaitoy.github.io/kinet/docs/getting-started/quick-start) | Running with Docker Compose, seeding accounts, and local development setup |
| [Concepts](https://kaitoy.github.io/kinet/docs/concepts/ticket-types) | 6 ITSM ticket types, workflows, roles, shadow requesters, and conflict resolution |
| [Guides](https://kaitoy.github.io/kinet/docs/guides/operator-workbench) | Operator Workbench, Requester Portal, archive search & reopen, and user provisioning |
| [Architecture](https://kaitoy.github.io/kinet/docs/architecture/overview) | CQRS sync flow, PowerSync bucket design, JWKS auth boundary, and future OIDC integration |
| [Operations](https://kaitoy.github.io/kinet/docs/operations/deployment) | Configuration reference, RS256 key rotation, PostgreSQL 17 HA failover, and scaling PowerSync |
| [AWS Free Tier Demo](infra/aws/README.md) | Automated CloudFormation + Docker Compose deployment and teardown on AWS EC2 (including PostgreSQL 17) and CloudFront |

## License

See the repository's license terms for details.

## Contributing

```text
kinet/
├── crates/kinet-api/  # Rust (Axum 0.8 + SQLx 0.8) API, migrations, and CLI
├── web/               # React 19 + TypeScript + Vite SPA (Operator Workbench & Requester Portal)
├── infra/             # Nginx reverse proxy, PostgreSQL logical replication init, PowerSync configs
├── scripts/           # Full-stack E2E verification script (e2e-verify.mjs)
└── docs/              # Architecture and Phase 1 design specifications
```

### Toolchain setup

- **Rust** (stable toolchain, Edition 2021) for `crates/kinet-api`
- **Node.js 26** and **pnpm** (managed via `mise` using [mise.toml](mise.toml)) for `web/`, `website/`, and `scripts/e2e-verify.mjs`
- **Docker** with Docker Compose v2 for running PostgreSQL 17, PowerSync, and integration tests

Install `node` and `pnpm` via `mise` and install frontend dependencies once from `web/`:

```bash
mise install
cd web && pnpm install --frozen-lockfile
```

### Running tests

**Backend (`crates/kinet-api`)**

```bash
# Fast unit tests (no database required)
cd crates/kinet-api && cargo test --lib

# Full suite including #[sqlx::test] PostgreSQL integration tests
# (requires a running PostgreSQL 17 instance, e.g. `docker compose up -d postgres`)
cd crates/kinet-api && DATABASE_URL=postgres://kinet:kinet@localhost:5432/kinet cargo test
```

**Frontend (`web/`)**

```bash
# Vitest + React Testing Library + portal bundle-isolation checks
cd web && pnpm run build && pnpm test --run
```

**Local dev servers (without rebuilding Docker images)**

Start the backing services (`postgres`, `postgres-powersync-storage`, `powersync`), run `cargo run` in `crates/kinet-api` (`:8080`), and run `pnpm run dev` in `web/` (`:5173`, which proxies `/api`, `/.well-known`, and `/powersync` automatically via [web/vite.config.ts](web/vite.config.ts)).
