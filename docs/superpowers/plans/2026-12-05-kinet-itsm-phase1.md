# kinet Phase 1 (Core ITSM) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build kinet Phase 1 — a sub-millisecond perceived-latency ITSM ticket management web app supporting 6 ticket types (Incident, Change Request, Inquiry, Problem, Release, Request) for concurrent IT operators and a lightweight portal for general requesters.

**Architecture:** CQRS with PowerSync (Self-Hosted) streaming active PostgreSQL 17+ tables via logical replication into each operator browser's SQLite WASM + OPFS store, while a stateless Rust (Axum + SQLx) API acts as the RS256 JWT/JWKS auth broker, command validator (field-level auto-merge + `409` optimistic locking + audit logging), 100k-ticket archive search engine, and REST-only requester portal. Single-origin TypeScript SPA (`kinet-web`) uses route/role-based lazy code splitting so general requesters never load `@powersync/web` or SQLite WASM.

**Tech Stack:** Rust 2021 (`axum`, `sqlx`, `tokio`, `jsonwebtoken`, `argon2`, `uuid` v7, `serde`, `tower-http`, `tracing`), PostgreSQL 17+ (`wal_level=logical`, `pg_trgm`), PowerSync Service + `@powersync/web` (OPFS SQLite WASM), Vite + React 19 + TypeScript + `@tanstack/react-virtual`, Docker Compose.

**Spec:** `docs/superpowers/specs/2026-12-05-kinet-itsm-design.md`

## Global Constraints

- **6 Ticket Types (`ticket_type`) & Key Prefixes:** `incident` (`INC-`), `change_request` (`CHG-`), `inquiry` (`INQ-`), `problem` (`PRB-`), `release` (`REL-`), `request` (`REQ-`). `ticket_type` is immutable after creation.
- **Database Engine:** PostgreSQL 17+ with `wal_level=logical` and logical replication slot `failover = true` readiness; PowerSync Bucket Storage uses a separate PostgreSQL instance.
- **PowerSync Primary Keys:** Every synced table (`users`, `tickets`, `ticket_comments`, `ticket_links`) MUST have a single `id UUID PRIMARY KEY` (client-generated UUIDv7 for optimistic creation). No composite primary keys on synced tables.
- **Auth & JWKS:** Rust API signs RS256 JWTs (`sub`, `iss`, `aud: ["kinet-api", "kinet-powersync"]`, `kinet_role: "operator" | "requester"`, `exp <= 15m`), serves `GET /.well-known/jwks.json`, and stores Argon2id hashes in non-synced `user_credentials` (never in synced `users`).
- **Role Boundaries:** `operator` accesses all 6 types, internal/public comments, links, archive search, and audit logs. `requester` accesses ONLY `inquiry` / `request` where `requester_id = sub` and `visibility = 'public'` comments via lightweight REST (never loads PowerSync WASM).
- **Immutability & Deletion:** Hard `DELETE` is forbidden on `tickets` and `ticket_comments` (only `ticket_links` supports `DELETE`). `ticket_comments.visibility` (`public` | `internal`) is immutable after creation.
- **O(1) Sync Bucket & Archiving:** Single `operator_active` bucket filtering `is_archived = false`; tickets closed > 90 days are archived transactionally via PG Advisory Lock daily job.
- **Phase 1 Deliverables:** App source, `Dockerfile`s, PowerSync config, SQL migrations, and local `docker compose` (no production IaC, no legacy migration pipeline, no Keycloak live integration yet).

## Review Focus

1. **Shadow requester email normalization & multi-ticket auto-linking:** An operator creates multiple tickets with mixed-case/padded email `" Alice@Example.COM "` before Alice exists; when Alice registers/logs in as `"alice@example.com"`, all matching tickets with `requester_id IS NULL` link atomically to her new `user.id`. *(Pinned in Task 3)*
2. **PowerSync upload queue poison-pill prevention:** When `uploadData` receives `400`, `403`, `405`, or `409`, it completes/discards the rejected batch and surfaces a conflict/error toast so subsequent valid queued mutations are never wedged. *(Pinned in Task 8)*
3. **Concurrent `PATCH` on `details` JSONB vs top-level columns:** Two operators editing `priority` and `details.severity` (or two distinct keys inside `details`) concurrently auto-merge cleanly, whereas editing the same key inside `details` concurrently returns `409 Conflict` with authoritative values. *(Pinned in Task 2 & Task 4)*
4. **Cross-endpoint isolation for `requester` role & `internal` comments:** A `requester` JWT requesting an Incident, another user's Inquiry, `/api/v1/tickets/search`, `/api/v1/sync/upload`, or reading a ticket containing `internal` comments MUST receive `403`/`404` or have `internal` comments stripped on every path. *(Pinned in Task 6)*
5. **Partial-archive link retention & full-context reopen:** Archiving Ticket A (>90d closed) while linked Ticket B is still open MUST leave `ticket_links.is_archived = false` until both endpoints are archived; reopening an archived ticket MUST restore `is_archived = false` on the ticket, its comments, and its links in one transaction. *(Pinned in Task 5)*

---

## File Structure Map

```text
kinet/
├── docker-compose.yml                          # Local stack: pg17, pg-powersync-storage, powersync, kinet-api, kinet-web
├── infra/
│   ├── postgres/init-replication.sql           # Publication powersync + pg_trgm extension
│   ├── powersync/powersync.yaml                # PowerSync service config (PG source, storage PG, JWKS URI)
│   ├── powersync/sync-rules.yaml               # O(1) operator_active bucket definition
│   └── nginx/default.conf                      # SPA fallback + non-buffering reverse proxy for API & PowerSync
├── crates/kinet-api/
│   ├── Cargo.toml
│   ├── Dockerfile
│   ├── migrations/
│   │   ├── 0001_users_and_auth.sql             # users, user_credentials, user_identities, refresh_tokens
│   │   └── 0002_tickets_core.sql               # tickets, ticket_comments, ticket_links, ticket_audit_logs, sequences, indexes
│   └── src/
│       ├── main.rs                             # Server startup, CLI seed subcommand, graceful shutdown
│       ├── lib.rs                              # Router assembly (AppState, build_router) for integration tests
│       ├── config.rs                           # Env config (DB URL, RS256 keypair, archive days, CORS)
│       ├── error.rs                            # Unified ApiError -> HTTP status & JSON envelope
│       ├── domain/
│       │   ├── mod.rs
│       │   ├── ticket.rs                       # TicketType, Priority, Status enums, transition/reopen rules, details validation
│       │   ├── link.rs                         # LinkType enum & validation
│       │   ├── comment.rs                      # CommentVisibility enum & immutability rules
│       │   └── conflict.rs                     # Field-level + JSONB-key 3-way merge & 409 conflict detector
│       ├── auth/
│       │   ├── mod.rs
│       │   ├── jwt.rs                          # RS256 signer/verifier, JWKS builder, Claims struct
│       │   ├── password.rs                     # Argon2id hash & verify
│       │   ├── middleware.rs                   # Axum AuthUser extractor & role guards
│       │   └── routes.rs                       # /.well-known/jwks.json, /auth/{login,refresh,logout,me}, /admin/users
│       ├── sync/
│       │   ├── mod.rs
│       │   └── upload.rs                       # POST /api/v1/sync/upload (PUT/PATCH/DELETE + audit log + sequence keys)
│       ├── tickets/
│       │   ├── mod.rs
│       │   ├── search.rs                       # GET /api/v1/tickets/search, GET /tickets/{id}, GET /tickets/{id}/audit-logs
│       │   ├── reopen.rs                       # POST /api/v1/tickets/{id}/reopen
│       │   └── archive_job.rs                  # Daily archive job (PG advisory lock, 90d closed -> is_archived=true)
│       └── portal/
│           ├── mod.rs
│           └── routes.rs                       # /api/v1/portal/tickets* (requester-only REST)
│   └── tests/
│       ├── common/mod.rs                       # Test DB harness, test router, token helpers
│       ├── auth_test.rs
│       ├── sync_upload_test.rs
│       ├── archive_search_test.rs
│       └── portal_test.rs
└── web/
    ├── package.json
    ├── tsconfig.json
    ├── vite.config.ts                          # Manual chunking ensuring @powersync/web never enters portal chunk
    ├── Dockerfile
    ├── index.html
    └── src/
        ├── main.tsx
        ├── App.tsx                             # Role-aware router with React.lazy(/ops/*) and React.lazy(/portal/*)
        ├── auth/
        │   ├── AuthContext.tsx                 # Access token in memory, silent refresh, login/logout
        │   └── LoginPage.tsx
        ├── shared/
        │   ├── api.ts                          # Typed fetch wrapper with Bearer header & refresh retry
        │   ├── types.ts                        # Shared TS types for 6 ticket types, statuses, details, links
        │   └── uuid.ts                         # Client-side UUIDv7 generator
        ├── ops/
        │   ├── OpsApp.tsx                      # Lazy-loaded operator root wrapping PowerSyncProvider
        │   ├── sync/
        │   │   ├── schema.ts                   # PowerSync SQLite AppSchema (tickets, ticket_comments, ticket_links, users)
        │   │   ├── connector.ts                # KinetPowerSyncConnector (fetchCredentials + uploadData + conflict events)
        │   │   ├── queries.ts                  # Reactive local SQLite hooks (useTickets, useTicketDetail, useUsers)
        │   │   └── mutations.ts                # Optimistic local SQLite writes (create/update/comment/link)
        │   ├── components/
        │   │   ├── TicketList.tsx              # Virtualized 0ms list + instant filter bar + j/k navigation
        │   │   ├── TicketDetail.tsx            # Type-specific details, inline status/priority/assignee, links, comments, audit tab
        │   │   ├── CreateTicketModal.tsx       # 6-type form + shadow requester email/name input
        │   │   ├── ArchiveSearchView.tsx       # 100k PG search + archive detail + reopen button
        │   │   ├── CommandPalette.tsx          # Ctrl+K / Cmd+K quick actions & jump
        │   │   └── ConflictToast.tsx           # Toast for 409 conflicts & rejected mutations
        │   └── __tests__/
        │       ├── connector.test.ts
        │       └── bundle-isolation.test.ts
        └── portal/
            ├── PortalApp.tsx                   # Lazy-loaded lightweight REST portal (zero WASM)
            ├── PortalTicketList.tsx
            ├── PortalCreateTicket.tsx
            └── PortalTicketDetail.tsx          # Public comments only, reply box, cancel button for `new`
```

---

### Task 1: Workspace Scaffold, Local Docker Compose & PostgreSQL Migrations

**Issue Title:** `[1/11] Workspace scaffold, Docker Compose (PG17 + PowerSync) & DB migrations`

**Files:**
- Create: `docker-compose.yml`
- Create: `infra/postgres/init-replication.sql`
- Create: `infra/powersync/powersync.yaml`
- Create: `infra/powersync/sync-rules.yaml`
- Create: `crates/kinet-api/Cargo.toml`
- Create: `crates/kinet-api/src/config.rs`
- Create: `crates/kinet-api/src/error.rs`
- Create: `crates/kinet-api/src/lib.rs`
- Create: `crates/kinet-api/src/main.rs`
- Create: `crates/kinet-api/migrations/0001_users_and_auth.sql`
- Create: `crates/kinet-api/migrations/0002_tickets_core.sql`
- Test: `crates/kinet-api/tests/migration_test.rs`

**Interfaces:**
- Produces:
  - PostgreSQL schema: `users`, `user_credentials`, `user_identities`, `refresh_tokens`, `tickets`, `ticket_comments`, `ticket_links`, `ticket_audit_logs`, plus per-type sequences `ticket_seq_{incident,change_request,inquiry,problem,release,request}` and publication `powersync`.
  - `Config::from_env() -> Result<Config, ConfigError>` in `crates/kinet-api/src/config.rs`.
  - `ApiError` enum (`Unauthorized`, `Forbidden`, `NotFound`, `Validation(String)`, `MethodNotAllowed(String)`, `Conflict { fields: Vec<FieldConflict> }`, `Internal(anyhow::Error)`) implementing `axum::response::IntoResponse`.
  - `AppState` and `build_router(state: AppState) -> axum::Router` with `GET /healthz` and `GET /readyz`.

- [ ] **Step 1: Write the failing migration & healthcheck test**

```rust
// crates/kinet-api/tests/migration_test.rs
#[sqlx::test(migrations = "./migrations")]
async fn migrations_create_schema_sequences_and_constraints(pool: sqlx::PgPool) {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT tablename FROM pg_tables WHERE schemaname = 'public' ORDER BY tablename"
    ).fetch_all(&pool).await.unwrap();
    for expected in [
        "refresh_tokens", "ticket_audit_logs", "ticket_comments",
        "ticket_links", "tickets", "user_credentials", "user_identities", "users",
    ] {
        assert!(tables.contains(&expected.to_string()), "missing table {expected}");
    }

    // Verify CHECK constraint: requester_id IS NOT NULL OR requester_email IS NOT NULL
    let err = sqlx::query(
        "INSERT INTO tickets (id, ticket_key, ticket_type, title, status, created_at, updated_at)
         VALUES (gen_random_uuid(), 'INC-1', 'incident', 't', 'new', now(), now())"
    ).execute(&pool).await.unwrap_err();
    assert!(err.to_string().contains("tickets_requester_check"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --test migration_test`
Expected: FAIL (Cargo crate / migrations not yet present)

- [ ] **Step 3: Create `docker-compose.yml`, `infra/postgres/init-replication.sql`, `infra/powersync/{powersync.yaml,sync-rules.yaml}`**
  - Configure `postgres` with `postgres:17`, `command: ["postgres", "-c", "wal_level=logical", "-c", "max_replication_slots=10", "-c", "max_wal_senders=10"]`, and `init-replication.sql` enabling `pg_trgm` and creating `CREATE PUBLICATION powersync FOR TABLE users, tickets, ticket_comments, ticket_links;`.
  - Configure `postgres-powersync-storage` as a separate `postgres:17` container.
  - Configure `powersync` (`journeyapps/powersync-service:latest`) pointing `jwks_uri` to `http://kinet-api:8080/.well-known/jwks.json`, `audience: ["kinet-powersync"]`, and mounting `sync-rules.yaml` with the single `operator_active` bucket (`WHERE auth.parameters()->>'kinet_role' = 'operator'`, `WHERE is_archived = false`).

- [ ] **Step 4: Create `crates/kinet-api` crate, SQL migrations (`0001_users_and_auth.sql`, `0002_tickets_core.sql`), `config.rs`, `error.rs`, `lib.rs`, `main.rs`**
  - Implement all tables, constraints (`tickets_requester_check`, `UNIQUE (source_ticket_id, target_ticket_id, link_type)`), per-type sequences, and indexes from Spec Section 6.2.
  - Implement `GET /healthz` (200 OK) and `GET /readyz` (`SELECT 1` on pool).

- [ ] **Step 5: Start local PG via `docker compose up -d postgres` and run migration test**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --test migration_test`
Expected: PASS

- [ ] **Step 6: Commit**

```bash
git add docker-compose.yml infra/ crates/kinet-api/
git commit -m "feat: scaffold kinet workspace, docker compose, and postgres migrations"
```

---

### Task 2: Rust Domain Core (6 Ticket Types, Workflows, `details` Validation & Conflict Engine)

**Issue Title:** `[2/11] Rust domain core: 6 ticket types, status workflows, details validation & conflict merge engine`

**Files:**
- Create: `crates/kinet-api/src/domain/mod.rs`
- Create: `crates/kinet-api/src/domain/ticket.rs`
- Create: `crates/kinet-api/src/domain/link.rs`
- Create: `crates/kinet-api/src/domain/comment.rs`
- Create: `crates/kinet-api/src/domain/conflict.rs`
- Modify: `crates/kinet-api/src/lib.rs` (export `pub mod domain;`)

**Interfaces:**
- Produces:
  - `TicketType` (`Incident`, `ChangeRequest`, `Inquiry`, `Problem`, `Release`, `Request`) with `as_str()`, `key_prefix()`, `sequence_name()`, `default_initial_status()`, `reopen_target_status()`, `is_closed_status(&str) -> bool`, `validate_status(&str) -> Result<(), DomainError>`, `validate_details(&serde_json::Value) -> Result<(), DomainError>`.
  - `Priority` (`Urgent`, `High`, `Medium`, `Low`).
  - `LinkType` (`CausedBy`, `ResolvedBy`, `IncludedIn`, `Duplicates`, `RelatedTo`).
  - `CommentVisibility` (`Public`, `Internal`).
  - `resolve_ticket_patch(current: &TicketSnapshot, expected_version: i32, patch: &TicketPatch, previous: &serde_json::Map<String, Value>) -> Result<MergeOutcome, Vec<FieldConflict>>` supporting both top-level columns and key-level merging inside `details` JSONB.

- [ ] **Step 1: Write failing unit tests in `domain/ticket.rs` and `domain/conflict.rs`**

```rust
#[test]
fn validates_status_and_details_per_ticket_type() {
    assert!(TicketType::Incident.validate_status("mitigated").is_ok());
    assert!(TicketType::Incident.validate_status("deployed").is_err());
    assert_eq!(TicketType::Problem.reopen_target_status(), "investigating");
    assert_eq!(TicketType::ChangeRequest.reopen_target_status(), "draft");
    assert_eq!(TicketType::Release.reopen_target_status(), "planned");
    assert!(TicketType::Incident.validate_details(&json!({"severity": "sev1"})).is_ok());
    assert!(TicketType::Incident.validate_details(&json!({"severity": "sev9"})).is_err());
}

// Review Focus #3: Concurrent PATCH on details JSONB vs top-level fields
#[test]
fn auto_merges_disjoint_top_level_and_details_keys_but_conflicts_on_same_key() {
    // Disjoint: server changed priority to "high" (v2), client (at v1) edits details.severity from "sev2" -> "sev1"
    let outcome = resolve_ticket_patch(&current_v2_high_sev2, 1, &patch_sev1, &prev_sev2);
    assert!(outcome.is_ok());

    // Disjoint inside details: server changed details.affected_service, client edits details.severity
    let outcome_inner = resolve_ticket_patch(&current_v2_service_changed, 1, &patch_sev1, &prev_sev2);
    assert!(outcome_inner.is_ok());

    // Same-key collision inside details: server already changed details.severity to "sev3", client had prev "sev2"
    let conflict = resolve_ticket_patch(&current_v2_sev3, 1, &patch_sev1, &prev_sev2).unwrap_err();
    assert_eq!(conflict[0].field, "details.severity");
    assert_eq!(conflict[0].server_value, json!("sev3"));
}
```

- [ ] **Step 2: Run unit tests to verify they fail**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml domain::`
Expected: FAIL (module not found)

- [ ] **Step 3: Implement `domain/{mod,ticket,link,comment,conflict}.rs`**
  - Encode exact Open/Closed statuses, fixed enums (`severity`, `change_type`, `risk_level`, `channel`), and free-text string fields from Spec Section 5.1.
  - Implement `resolve_ticket_patch` so version mismatch checks each patched top-level column (and each patched key within `details` JSONB) against `previous`: if all touched keys still equal `previous`, return `MergeOutcome::Merged(merged_fields)`; otherwise return `Err(conflicts)` listing each colliding field with `server_value` and `client_value`.

- [ ] **Step 4: Run unit tests to verify they pass**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml domain::`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/domain/ crates/kinet-api/src/lib.rs
git commit -m "feat: add ITSM domain models, status workflows, and field-level conflict engine"
```

---

### Task 3: Rust Local Auth Broker, RS256 JWKS, Refresh Rotation & Shadow Requester Auto-Linking

**Issue Title:** `[3/11] Rust local auth broker: RS256 JWT/JWKS, Argon2id, refresh rotation & shadow requester auto-linking`

**Files:**
- Create: `crates/kinet-api/src/auth/mod.rs`
- Create: `crates/kinet-api/src/auth/jwt.rs`
- Create: `crates/kinet-api/src/auth/password.rs`
- Create: `crates/kinet-api/src/auth/middleware.rs`
- Create: `crates/kinet-api/src/auth/routes.rs`
- Modify: `crates/kinet-api/src/lib.rs` (wire auth routes + `JwtService` into `AppState`)
- Modify: `crates/kinet-api/src/main.rs` (add `kinet-api seed-operator --email ... --name ... --password ...` subcommand)
- Create: `crates/kinet-api/tests/common/mod.rs`
- Create: `crates/kinet-api/tests/auth_test.rs`

**Interfaces:**
- Consumes: `AppState`, `ApiError`, `users` / `user_credentials` / `refresh_tokens` / `tickets` tables (Task 1).
- Produces:
  - `Role` (`Operator`, `Requester`).
  - `AuthUser { pub user_id: Uuid, pub role: Role }` Axum `FromRequestParts` extractor + `OperatorUser(pub AuthUser)` and `RequesterUser(pub AuthUser)` guard extractors.
  - `JwtService::issue_access_token(user_id: Uuid, role: Role) -> Result<String, ApiError>`, `verify_access_token(&str) -> Result<AuthUser, ApiError>`, `jwks_json() -> serde_json::Value`.
  - Endpoints: `GET /.well-known/jwks.json`, `POST /api/v1/auth/login`, `POST /api/v1/auth/refresh`, `POST /api/v1/auth/logout`, `GET /api/v1/auth/me`, `POST /api/v1/admin/users`.

- [ ] **Step 1: Write failing integration tests in `crates/kinet-api/tests/auth_test.rs`**

```rust
#[sqlx::test(migrations = "./migrations")]
async fn login_issues_rs256_jwt_verifiable_by_jwks_and_rotates_refresh_cookie(pool: sqlx::PgPool) {
    // Seed operator -> POST /api/v1/auth/login -> assert 200, Set-Cookie refresh token,
    // verify access_token against GET /.well-known/jwks.json with aud=["kinet-api","kinet-powersync"]
    // and kinet_role="operator", then POST /api/v1/auth/refresh rotates cookie and revokes old token.
}

// Review Focus #1: Shadow requester email normalization & multi-ticket auto-linking
#[sqlx::test(migrations = "./migrations")]
async fn first_login_auto_links_all_shadow_requester_tickets_case_insensitively(pool: sqlx::PgPool) {
    // Insert 2 shadow tickets with requester_id = NULL and requester_email = " Alice@Example.COM " / "alice@example.com"
    // Create local requester user "alice@example.com" -> POST /api/v1/auth/login as "ALICE@example.com"
    // Assert BOTH tickets now have requester_id = alice.id and are visible on /auth/me user scope.
}
```

- [ ] **Step 2: Run integration tests to verify they fail**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --test auth_test`
Expected: FAIL

- [ ] **Step 3: Implement `auth/{jwt,password,middleware,routes}.rs` and CLI `seed-operator`**
  - Generate/load RS256 PEM keys (`kid` header included in JWT & JWKS response; support optional secondary public key for zero-downtime key rotation).
  - Hash passwords with `argon2` (Argon2id) into `user_credentials`.
  - On `POST /api/v1/auth/login` (and `POST /api/v1/admin/users` when creating a user), trim and lowercase email, and run `UPDATE tickets SET requester_id = $1, updated_at = NOW() WHERE requester_id IS NULL AND lower(trim(requester_email)) = lower(trim($2))` inside the login/provisioning transaction.
  - Set refresh token as `HttpOnly; SameSite=Lax; Path=/api/v1/auth` cookie (plus `Secure` when configured), storing SHA-256 hash in `refresh_tokens`.

- [ ] **Step 4: Run integration tests to verify they pass**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --test auth_test`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/
git commit -m "feat: implement local auth broker, RS256 JWKS, refresh rotation, and shadow requester linking"
```

---

### Task 4: PowerSync Upload Command API (`POST /api/v1/sync/upload`)

**Issue Title:** `[4/11] Rust PowerSync upload command API (PUT/PATCH/DELETE, sequence keys, conflict merge & audit logs)`

**Files:**
- Create: `crates/kinet-api/src/sync/mod.rs`
- Create: `crates/kinet-api/src/sync/upload.rs`
- Modify: `crates/kinet-api/src/lib.rs` (mount `/api/v1/sync/upload`)
- Create: `crates/kinet-api/tests/sync_upload_test.rs`

**Interfaces:**
- Consumes: `OperatorUser` (Task 3), `domain::{ticket, link, comment, conflict}` (Task 2), `tickets` / `ticket_comments` / `ticket_links` / `ticket_audit_logs` tables & sequences (Task 1).
- Produces:
  - `POST /api/v1/sync/upload` accepting `{ "transaction_id": Option<i64>, "ops": Vec<CrudOp> }` where `CrudOp { op: "PUT" | "PATCH" | "DELETE", table: String, id: Uuid, data: Option<Map<String, Value>>, previous: Option<Map<String, Value>>, expected_version: Option<i32> }`.
  - Returns `200 OK` on success (with server-assigned `ticket_key`s map), `400` on invalid status/`details`/ticket_type change/visibility change, `403` on non-operator or editing another author's comment, `405` on `DELETE` of `tickets` or `ticket_comments`, `409` with `{ "error": "conflict", "conflicts": [...] }` on same-field collision.

- [ ] **Step 1: Write failing integration tests in `crates/kinet-api/tests/sync_upload_test.rs`**

```rust
#[sqlx::test(migrations = "./migrations")]
async fn put_ticket_assigns_sequence_key_is_idempotent_and_writes_audit_log(pool: sqlx::PgPool) {
    // PUT incident with client UUIDv7 (including shadow requester_email, requester_id=None) -> 200, ticket_key="INC-1"
    // Replay exact same PUT UUIDv7 -> 200 idempotent, still 1 row & 1 audit log
}

#[sqlx::test(migrations = "./migrations")]
async fn patch_auto_merges_disjoint_fields_and_returns_409_on_same_field_collision(pool: sqlx::PgPool) {
    // Review Focus #3 integration test:
    // Op A patches priority -> 200 (v2)
    // Op B (expected_version=1, previous={details.severity:"sev2"}) patches details.severity="sev1" -> 200 (v3, both kept!)
    // Op C (expected_version=1, previous={details.severity:"sev2"}) patches details.severity="sev3" -> 409 Conflict with server_value="sev1"
}

#[sqlx::test(migrations = "./migrations")]
async fn enforces_immutability_and_delete_rules(pool: sqlx::PgPool) {
    // DELETE tickets -> 405; DELETE ticket_comments -> 405; DELETE ticket_links -> 200 + link_removed audit log
    // PATCH tickets changing ticket_type -> 400
    // PATCH ticket_comments changing visibility -> 400; editing other user's comment -> 403; editing own body -> 200 + audit log
}
```

- [ ] **Step 2: Run integration tests to verify they fail**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --test sync_upload_test`
Expected: FAIL

- [ ] **Step 3: Implement `crates/kinet-api/src/sync/upload.rs`**
  - Execute the entire batch inside a single PostgreSQL transaction (`sqlx::Transaction`).
  - For `tickets` `PUT`: validate `ticket_type`, `status`, `priority`, `details`, and requester check (`requester_id.is_some() || requester_email.is_some()`); normalize `requester_email` (`trim().to_lowercase()`); check idempotency by `id`; allocate `ticket_key = format!("{}{}", tt.key_prefix(), nextval(tt.sequence_name()))`; insert ticket + `created` audit log.
  - For `tickets` `PATCH`: reject `ticket_type` mutation (`400`); lock row with `SELECT ... FOR UPDATE`; call `domain::conflict::resolve_ticket_patch`; validate resulting status & `details`; set/clear `closed_at` when crossing Open↔Closed boundary; increment `version = version + 1`; append `updated`/`status_changed`/`reopened` audit log with `diffs`.
  - For `ticket_comments`: `PUT` sets `author_id = operator.user_id`; `PATCH` verifies `author_id == operator.user_id` (`403` otherwise) and rejects `visibility` change (`400`), records `comment_edited` audit log.
  - For `ticket_links`: `PUT` validates `LinkType` and non-self-link; `DELETE` deletes by `id` and records `link_removed` audit log.

- [ ] **Step 4: Run integration tests to verify they pass**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --test sync_upload_test`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/sync/ crates/kinet-api/src/lib.rs crates/kinet-api/tests/sync_upload_test.rs
git commit -m "feat: add PowerSync upload command endpoint with conflict resolution and audit logging"
```

---

### Task 5: Operator On-Demand API (100k Archive Search, Detail, Audit Logs, Reopen) & Daily Archive Worker

**Issue Title:** `[5/11] Operator on-demand API (archive search, detail, audit logs, reopen) & 90-day archive worker`

**Files:**
- Create: `crates/kinet-api/src/tickets/mod.rs`
- Create: `crates/kinet-api/src/tickets/search.rs`
- Create: `crates/kinet-api/src/tickets/reopen.rs`
- Create: `crates/kinet-api/src/tickets/archive_job.rs`
- Modify: `crates/kinet-api/src/lib.rs` (mount `/api/v1/tickets/*`)
- Modify: `crates/kinet-api/src/main.rs` (spawn daily archive scheduler task)
- Create: `crates/kinet-api/tests/archive_search_test.rs`

**Interfaces:**
- Consumes: `OperatorUser` (Task 3), `TicketType::reopen_target_status` (Task 2), PostgreSQL tables & `pg_trgm` index (Task 1).
- Produces:
  - `GET /api/v1/tickets/search?q=&ticket_type=&status=&priority=&include_archived=true&limit=50&offset=0`
  - `GET /api/v1/tickets/{id}` (full ticket + comments + links, including archived)
  - `GET /api/v1/tickets/{id}/audit-logs` (ordered descending by `created_at`)
  - `POST /api/v1/tickets/{id}/reopen` (transitions Closed -> `reopen_target_status()`, sets `closed_at = NULL`, `is_archived = false` on ticket, comments, and connected links in one transaction + writes `reopened` audit log)
  - `pub async fn run_archive_sweep(pool: &PgPool, retention_days: i64) -> Result<ArchiveStats, sqlx::Error>` guarded by `pg_try_advisory_xact_lock`.

- [ ] **Step 1: Write failing integration tests in `crates/kinet-api/tests/archive_search_test.rs`**

```rust
// Review Focus #5: Partial-archive link retention & full-context reopen
#[sqlx::test(migrations = "./migrations")]
async fn archive_sweep_keeps_link_active_while_one_endpoint_open_and_reopen_restores_all(pool: sqlx::PgPool) {
    // Ticket A closed 95 days ago (with 1 comment), Ticket B open, Link A -> B
    // Run run_archive_sweep(&pool, 90)
    // Assert: Ticket A is_archived=true, A's comment is_archived=true, Link A->B is_archived=false!
    // Close Ticket B 95 days ago, run run_archive_sweep(&pool, 90) -> now Link A->B is_archived=true!
    // POST /api/v1/tickets/{A}/reopen -> Assert Ticket A is_archived=false, status="in_progress", closed_at=NULL,
    // A's comment is_archived=false, Link A->B is_archived=false, audit log has "reopened".
}

#[sqlx::test(migrations = "./migrations")]
async fn search_finds_archived_tickets_by_keyword_type_and_status(pool: sqlx::PgPool) {
    // Seed archived & active tickets -> GET /api/v1/tickets/search?q=database&include_archived=true -> returns archived match
}
```

- [ ] **Step 2: Run integration tests to verify they fail**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --test archive_search_test`
Expected: FAIL

- [ ] **Step 3: Implement `tickets/{search,reopen,archive_job}.rs` and wire scheduler in `main.rs`**
  - In `run_archive_sweep`: acquire `pg_try_advisory_xact_lock(0x6b696e65745f6172)` inside a transaction; mark tickets with `is_archived = false AND closed_at < NOW() - make_interval(days => $1)` as `is_archived = true`; mark their comments as `is_archived = true`; mark `ticket_links` as `is_archived = true` **only where both `source_ticket_id` and `target_ticket_id` have `is_archived = true`**.
  - In `reopen`: lock ticket `FOR UPDATE`, verify current status is Closed (`400` if already Open), update ticket (`status = reopen_target_status`, `closed_at = NULL`, `is_archived = false`, `version = version + 1`), un-archive its `ticket_comments` and any `ticket_links` touching `{id}`, and append `reopened` audit log.

- [ ] **Step 4: Run integration tests to verify they pass**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --test archive_search_test`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/tickets/ crates/kinet-api/src/lib.rs crates/kinet-api/src/main.rs crates/kinet-api/tests/archive_search_test.rs
git commit -m "feat: add archive search, audit logs, reopen API, and 90-day archive job"
```

---

### Task 6: Requester Portal REST API (`/api/v1/portal/*`) & Strict Isolation Tests

**Issue Title:** `[6/11] Rust requester portal REST API with strict role & internal-comment isolation`

**Files:**
- Create: `crates/kinet-api/src/portal/mod.rs`
- Create: `crates/kinet-api/src/portal/routes.rs`
- Modify: `crates/kinet-api/src/lib.rs` (mount `/api/v1/portal/*`)
- Create: `crates/kinet-api/tests/portal_test.rs`

**Interfaces:**
- Consumes: `AuthUser` / `RequesterUser` (Task 3), `TicketType` (Task 2), `tickets` / `ticket_comments` / `ticket_audit_logs` tables (Task 1).
- Produces:
  - `GET /api/v1/portal/tickets` (own `inquiry` / `request` tickets ordered by `created_at DESC`)
  - `POST /api/v1/portal/tickets` (`ticket_type` MUST be `inquiry` or `request`; `400` for other 4 types; sets `requester_id = auth.user_id`, `status = "new"`)
  - `GET /api/v1/portal/tickets/{id}` (own `inquiry`/`request` + ONLY `visibility = 'public'` comments; `404` otherwise)
  - `POST /api/v1/portal/tickets/{id}/comments` (always `visibility = 'public'`; if ticket status is `waiting_on_requester`, atomically transitions to `in_progress`, increments `version`, and logs `status_changed`)
  - `POST /api/v1/portal/tickets/{id}/cancel` (allowed ONLY when status is `new`; sets `status = 'cancelled'`, `closed_at = NOW()`, increments `version`, logs `status_changed`; `409`/`400` if already `in_progress`+)

- [ ] **Step 1: Write failing integration tests in `crates/kinet-api/tests/portal_test.rs`**

```rust
#[sqlx::test(migrations = "./migrations")]
async fn requester_lifecycle_create_reply_auto_resume_and_cancel_new_only(pool: sqlx::PgPool) {
    // POST /portal/tickets (inquiry) -> 201 (INQ-1, status="new")
    // Operator moves ticket to waiting_on_requester -> Requester posts comment -> status auto-transitions to "in_progress"!
    // Requester tries POST /portal/tickets/{id}/cancel while in_progress -> 400
    // Requester creates 2nd ticket (request, status="new") -> POST /cancel -> 200, status="cancelled"
}

// Review Focus #4: Cross-endpoint isolation for requester role & internal comments
#[sqlx::test(migrations = "./migrations")]
async fn requester_cannot_access_other_users_non_portal_types_ops_apis_or_internal_comments(pool: sqlx::PgPool) {
    // Seed: Alice's Inquiry (with 1 public + 1 internal comment), Alice's Incident (filed by ops), Bob's Inquiry
    // GET /portal/tickets/{alice_inquiry} as Alice -> 200, comments.len()==1 (only public, NO internal!)
    // GET /portal/tickets/{alice_incident} as Alice -> 404
    // GET /portal/tickets/{bob_inquiry} as Alice -> 404
    // POST /portal/tickets with ticket_type="incident" as Alice -> 400
    // GET /api/v1/tickets/search as Alice -> 403
    // POST /api/v1/sync/upload as Alice -> 403
}
```

- [ ] **Step 2: Run integration tests to verify they fail**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --test portal_test`
Expected: FAIL

- [ ] **Step 3: Implement `crates/kinet-api/src/portal/routes.rs`**
  - Enforce `requester_id = auth.user_id AND ticket_type IN ('inquiry', 'request')` on every query.
  - Filter `ticket_comments` with `AND visibility = 'public'` in SQL (never fetch internal comments into portal handlers).

- [ ] **Step 4: Run integration tests to verify they pass**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --test portal_test`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/portal/ crates/kinet-api/src/lib.rs crates/kinet-api/tests/portal_test.rs
git commit -m "feat: add requester portal REST API with strict isolation and auto-resume"
```

---

### Task 7: Frontend Shell, Auth Context & Role-Based Code Splitting (`web/`)

**Issue Title:** `[7/11] Frontend scaffold (Vite + React + TS), auth context & role-based bundle splitting`

**Files:**
- Create: `web/package.json`
- Create: `web/tsconfig.json`
- Create: `web/vite.config.ts`
- Create: `web/index.html`
- Create: `web/src/main.tsx`
- Create: `web/src/App.tsx`
- Create: `web/src/shared/types.ts`
- Create: `web/src/shared/api.ts`
- Create: `web/src/shared/uuid.ts`
- Create: `web/src/auth/AuthContext.tsx`
- Create: `web/src/auth/LoginPage.tsx`
- Create: `web/src/ops/OpsApp.tsx` (initial shell placeholder)
- Create: `web/src/portal/PortalApp.tsx` (initial shell placeholder)
- Test: `web/src/ops/__tests__/bundle-isolation.test.ts`

**Interfaces:**
- Consumes: Rust auth endpoints (`/api/v1/auth/{login,refresh,logout,me}`) from Task 3.
- Produces:
  - `useAuth() -> { user: CurrentUser | null, accessToken: string | null, login, logout, ensureFreshToken: () => Promise<string> }`
  - `apiFetch<T>(path: string, init?: RequestInit) -> Promise<T>` (auto-attaches Bearer token and retries once on `401` after silent refresh)
  - `generateUuidV7() -> string`
  - Shared TS types matching Rust domain (`TicketType`, `Priority`, `LinkType`, `CommentVisibility`, `TicketRecord`, `TicketDetailsByType`).
  - Route guards: `operator` -> `/ops/*` (lazy-loads `OpsApp`); `requester` -> `/portal/*` (lazy-loads `PortalApp`).

- [ ] **Step 1: Write failing unit/build test verifying UUIDv7 ordering and portal chunk isolation**

```ts
// web/src/ops/__tests__/bundle-isolation.test.ts
import { describe, it, expect } from 'vitest';
import { generateUuidV7 } from '../../shared/uuid';
import fs from 'node:fs';
import path from 'node:path';

describe('uuidv7 and bundle isolation', () => {
  it('generates monotonic valid UUIDv7 strings', () => {
    const a = generateUuidV7();
    const b = generateUuidV7();
    expect(a).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
    expect(b >= a).toBe(true);
  });

  it('portal build chunk does not reference powersync or wa-sqlite', () => {
    const distDir = path.resolve(__dirname, '../../../dist/assets');
    const portalFiles = fs.readdirSync(distDir).filter((f) => f.includes('PortalApp') && f.endsWith('.js'));
    expect(portalFiles.length).toBeGreaterThan(0);
    for (const file of portalFiles) {
      const content = fs.readFileSync(path.join(distDir, file), 'utf8');
      expect(content).not.toContain('powersync');
      expect(content).not.toContain('wa-sqlite');
    }
  });
});
```

- [ ] **Step 2: Scaffold `web/` and run test to verify it fails before build**

Run: `npm --prefix web test -- --run`
Expected: FAIL

- [ ] **Step 3: Implement `web/` shell, `AuthContext`, `LoginPage`, `apiFetch`, `uuid.ts`, `types.ts`, and `vite.config.ts` with explicit lazy splitting**
  - Store access token strictly in JS memory (never `localStorage`); call `POST /api/v1/auth/refresh` on boot to restore session via HttpOnly cookie.
  - Use `React.lazy(() => import('./ops/OpsApp'))` and `React.lazy(() => import('./portal/PortalApp'))` so `/portal/*` never pulls `@powersync/web`.

- [ ] **Step 4: Build production bundle and run test**

Run: `npm --prefix web run build` then `npm --prefix web test -- --run`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add web/
git commit -m "feat: scaffold TypeScript SPA with auth context and role-based code splitting"
```

---

### Task 8: Operator PowerSync Local-First Data Layer (OPFS SQLite + `uploadData` Connector)

**Issue Title:** `[8/11] Operator PowerSync local-first data layer (OPFS SQLite schema, uploadData & conflict handling)`

**Files:**
- Create: `web/src/ops/sync/schema.ts`
- Create: `web/src/ops/sync/connector.ts`
- Create: `web/src/ops/sync/queries.ts`
- Create: `web/src/ops/sync/mutations.ts`
- Modify: `web/src/ops/OpsApp.tsx` (initialize singleton `PowerSyncDatabase` with OPFS + `PowerSyncContext.Provider`)
- Test: `web/src/ops/__tests__/connector.test.ts`

**Interfaces:**
- Consumes: `useAuth().ensureFreshToken` (Task 7), `POST /api/v1/sync/upload` (Task 4), `generateUuidV7` (Task 7), PowerSync `sync-rules.yaml` columns (Task 1).
- Produces:
  - `AppSchema` (`tickets`, `ticket_comments`, `ticket_links`, `users` with `trackPrevious: true` enabled on `tickets` and `ticket_comments`).
  - `KinetPowerSyncConnector` implementing `PowerSyncBackendConnector` (`fetchCredentials`, `uploadData`) plus `onSyncError` callback emitting typed `SyncRejectEvent { status, message, conflicts? }`.
  - Reactive hooks: `useActiveTickets(filters)`, `useTicketDetail(id)`, `useUsersDirectory()`.
  - Optimistic mutations: `createTicketOptimistic`, `updateTicketOptimistic`, `addCommentOptimistic`, `editCommentOptimistic`, `addLinkOptimistic`, `deleteLinkOptimistic`.

- [ ] **Step 1: Write failing unit tests in `web/src/ops/__tests__/connector.test.ts`**

```ts
// Review Focus #2: PowerSync upload queue poison-pill prevention
it('completes rejected 409/400/403/405 transactions, emits conflict event, and proceeds to next valid batch', async () => {
  // Mock db.getNextCrudTransaction() returning tx1 (server returns 409 conflict) then tx2 (server returns 200)
  // Verify tx1.complete() WAS called (not stuck!), onSyncError received 409 conflict payload,
  // and subsequent uploadData call processes tx2 cleanly.
});

it('throws on 503/network error without completing transaction so PowerSync retries with backoff', async () => {
  // Mock 503 -> expect(connector.uploadData(db)).rejects.toThrow(); expect(tx.complete).not.toHaveBeenCalled();
});
```

- [ ] **Step 2: Run unit test to verify it fails**

Run: `npm --prefix web test -- --run src/ops/__tests__/connector.test.ts`
Expected: FAIL

- [ ] **Step 3: Implement `web/src/ops/sync/{schema,connector,queries,mutations}.ts` and wire into `OpsApp.tsx`**
  - Configure `@powersync/web` with OPFS VFS (`WASQLiteOpenFactory` / OPFS worker) and single shared instance per browser tab group.
  - Enable `trackPrevious: true` on `tickets` and `ticket_comments` tables in `AppSchema` so `CrudEntry.previousValues` is automatically populated and sent to `/api/v1/sync/upload` alongside `expected_version`.
  - Ensure `uploadData` completes (`await tx.complete()`) on `400`/`403`/`405`/`409` while throwing on `5xx`/network errors.

- [ ] **Step 4: Run tests and verify portal bundle still has zero PowerSync references**

Run: `npm --prefix web run build` then `npm --prefix web test -- --run`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add web/src/ops/
git commit -m "feat: add PowerSync OPFS SQLite schema, upload connector, and optimistic mutations"
```

---

### Task 9: Operator Workspace UI (0ms Virtualized List, 6-Type Detail, Archive Search & Keyboard UX)

**Issue Title:** `[9/11] Operator workspace UI: 0ms virtualized list, 6-type detail, archive search & Ctrl+K shortcuts`

**Files:**
- Create: `web/src/ops/components/TicketList.tsx`
- Create: `web/src/ops/components/TicketDetail.tsx`
- Create: `web/src/ops/components/CreateTicketModal.tsx`
- Create: `web/src/ops/components/ArchiveSearchView.tsx`
- Create: `web/src/ops/components/CommandPalette.tsx`
- Create: `web/src/ops/components/ConflictToast.tsx`
- Modify: `web/src/ops/OpsApp.tsx` (wire full operator workspace, routes, keyboard bindings, conflict toast)
- Test: `web/src/ops/__tests__/operator-ui.test.tsx`

**Interfaces:**
- Consumes: PowerSync hooks & optimistic mutations (Task 8), on-demand Rust APIs (`/api/v1/tickets/{search,{id},{id}/audit-logs,{id}/reopen}`) (Task 5), `shared/types.ts` (Task 7).
- Produces: Complete operator SPA at `/ops/*` with 0ms local list/filter/detail/edit, 6-type creation (including shadow requester email/name), ticket links add/delete, public/internal comments (immutable visibility badge), on-demand audit history tab, 100k archive search + reopen action, `Ctrl+K` command palette, and `j`/`k` list navigation.

- [ ] **Step 1: Write failing component tests in `web/src/ops/__tests__/operator-ui.test.tsx`**

```tsx
it('renders type-specific details fields and disables visibility toggle on existing comments', () => {
  // Mount TicketDetail for an Incident -> asserts severity/affected_service fields render
  // Asserts existing internal comment allows body edit for author but has no visibility switcher
});

it('allows creating a ticket with shadow requester email when user is not registered', () => {
  // Mount CreateTicketModal -> select Inquiry -> enter requester_email & requester_name -> submit
  // Asserts createTicketOptimistic called with requester_id: null, requester_email normalized
});
```

- [ ] **Step 2: Run component tests to verify they fail**

Run: `npm --prefix web test -- --run src/ops/__tests__/operator-ui.test.tsx`
Expected: FAIL

- [ ] **Step 3: Implement operator components and wire into `OpsApp.tsx`**
  - Use `@tanstack/react-virtual` in `TicketList.tsx` for smooth 60fps scrolling over 10k–20k synced local SQLite rows.
  - Display temporary key placeholder (`INC-...`) for newly created optimistic tickets until `ticket_key` arrives via PowerSync.
  - Wire `ConflictToast.tsx` to `KinetPowerSyncConnector.onSyncError`.
  - Wire `ArchiveSearchView.tsx` to `GET /api/v1/tickets/search`, `GET /api/v1/tickets/{id}`, and `POST /api/v1/tickets/{id}/reopen`.

- [ ] **Step 4: Run tests and TypeScript typecheck**

Run: `npm --prefix web run build` then `npm --prefix web test -- --run`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add web/src/ops/
git commit -m "feat: build 0ms operator workspace UI, archive search, and keyboard shortcuts"
```

---

### Task 10: Lightweight Requester Portal UI (`/portal/*`)

**Issue Title:** `[10/11] Lightweight requester portal UI (REST-only, zero WASM)`

**Files:**
- Create: `web/src/portal/PortalTicketList.tsx`
- Create: `web/src/portal/PortalCreateTicket.tsx`
- Create: `web/src/portal/PortalTicketDetail.tsx`
- Modify: `web/src/portal/PortalApp.tsx`
- Test: `web/src/portal/__tests__/portal-ui.test.tsx`

**Interfaces:**
- Consumes: `apiFetch` (Task 7), Rust Portal REST API (`/api/v1/portal/tickets*`) (Task 6).
- Produces: Complete requester portal at `/portal/*` allowing Inquiry & Request submission, viewing own tickets + public comments, replying (with UI feedback when `waiting_on_requester` resumes to `in_progress`), and cancelling `new` tickets.

- [ ] **Step 1: Write failing component tests in `web/src/portal/__tests__/portal-ui.test.tsx`**

```tsx
it('shows Cancel button only for status=new and restricts creation to inquiry or request', () => {
  // Mount PortalCreateTicket -> only "inquiry" and "request" options exist
  // Mount PortalTicketDetail with status="new" -> Cancel button visible; with status="in_progress" -> Cancel button hidden
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `npm --prefix web test -- --run src/portal/__tests__/portal-ui.test.tsx`
Expected: FAIL

- [ ] **Step 3: Implement `PortalTicketList`, `PortalCreateTicket`, `PortalTicketDetail`, and `PortalApp`**
  - Zero imports from `web/src/ops/` or `@powersync/web`.

- [ ] **Step 4: Build bundle and run all frontend tests (including bundle isolation check)**

Run: `npm --prefix web run build` then `npm --prefix web test -- --run`
Expected: PASS (portal bundle confirmed free of PowerSync / WASM)

- [ ] **Step 5: Commit**

```bash
git add web/src/portal/
git commit -m "feat: implement lightweight REST-only requester portal UI"
```

---

### Task 11: Production Dockerfiles, Nginx Streaming Proxy & Full-Stack E2E Verification

**Issue Title:** `[11/11] Production Dockerfiles, Nginx non-buffering proxy & full-stack E2E verification`

**Files:**
- Create: `crates/kinet-api/Dockerfile`
- Create: `web/Dockerfile`
- Create: `infra/nginx/default.conf`
- Modify: `docker-compose.yml` (wire `kinet-api` and `kinet-web` build targets + healthchecks)
- Create: `scripts/e2e-verify.mjs` (full-stack automated verification script against live `docker compose`)

**Interfaces:**
- Consumes: All backend (Tasks 1–6) and frontend (Tasks 7–10) deliverables.
- Produces: Reproducible multi-stage `Dockerfile`s, non-buffering PowerSync reverse-proxy config (`proxy_buffering off;`), and an executable E2E verification suite proving the full stack works end-to-end.

- [ ] **Step 1: Write E2E verification script `scripts/e2e-verify.mjs`**
  - Verify against running `docker compose` stack:
    1. `GET /healthz`, `GET /readyz`, `GET /.well-known/jwks.json` return `200`.
    2. PowerSync accepts kinet RS256 JWT and streams `operator_active` bucket to an operator client.
    3. Disjoint-field concurrent edit auto-merges; same-field concurrent edit returns `409 Conflict` and reconciles cleanly.
    4. Shadow-requester ticket filed by operator auto-links when requester logs in and becomes visible on `/api/v1/portal/tickets`.
    5. Requester cannot read `internal` comments, non-portal ticket types, or operator APIs.
    6. Archived ticket is searchable via `/api/v1/tickets/search` and returns to PowerSync active bucket after `/reopen`.

- [ ] **Step 2: Create `crates/kinet-api/Dockerfile`, `web/Dockerfile`, `infra/nginx/default.conf`, and finalize `docker-compose.yml`**
  - Multi-stage Rust release build (`rust:1-slim` -> `debian:bookworm-slim` non-root user).
  - Multi-stage Vite build -> `nginx:alpine` with `proxy_buffering off; proxy_http_version 1.1;` on `/powersync/` route and SPA `try_files` fallback.

- [ ] **Step 3: Boot full stack via `docker compose up --build -d` and run `node scripts/e2e-verify.mjs`**

Run: `docker compose up --build -d` then `node scripts/e2e-verify.mjs`
Expected: All 6 E2E assertions PASS with exit code 0

- [ ] **Step 4: Commit**

```bash
git add crates/kinet-api/Dockerfile web/Dockerfile infra/nginx/default.conf docker-compose.yml scripts/e2e-verify.mjs
git commit -m "chore: add production Dockerfiles, Nginx proxy, and full-stack E2E verification"
```
