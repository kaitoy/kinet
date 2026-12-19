# Chunked Multipart Attachment Uploads (Up to 1 GiB) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Enable single-origin, RBAC-enforced chunked multipart attachment uploads up to 1 GiB with bounded server/Nginx memory, server-verified whole-file SHA-256, and same-tab retry/resume across both Operator Workbench (`/ops/*`) and Requester Portal (`/portal/*`).

**Architecture:** `kinet-api` persists upload sessions in PostgreSQL (`attachment_upload_sessions`, excluded from PowerSync) and relays fixed 5 MiB binary chunks sequentially to S3 via `object_store::multipart::MultipartStore`, checkpointing the 32-byte SHA-256 chaining state per part so completion produces exact whole-file `sha256` with zero S3 re-reads. A global semaphore bounds in-flight upload memory (`4 × 5 MiB = 20 MiB` default), Nginx streams part `PUT` bodies with `proxy_request_buffering off`, a 3-step `FOR UPDATE SKIP LOCKED` GC job aborts expired sessions without holding DB transactions across S3 I/O, and the shared React upload queue routes files `> 5 MiB` through the chunked flow with exponential-backoff retries, `GET` resync, progress UI, cancel, and manual same-tab resume.

**Tech Stack:** Rust (`Axum 0.8`, `SQLx 0.8`, `object_store 0.14.3`, `sha2 0.10` with `compress`, `utoipa 5`), PostgreSQL 17, Nginx, React 19 + TypeScript + Tailwind CSS v4 + Vitest, Docusaurus (`en` & `ja`).

**Spec:** [2026-12-19-multipart-attachment-uploads-design.md](../specs/2026-12-19-multipart-attachment-uploads-design.md)

## Global Constraints

- **Container memory limits:** Must operate reliably inside `kinet-api` (`192m`) and `kinet-web` / Nginx (`64m`) in `infra/aws/docker-compose.yml`.
- **Fixed non-final part size:** `ATTACHMENT_PART_BYTES = 5 * 1024 * 1024` (`5_242_880` bytes; exact S3 minimum, R2 uniform part requirement, and 64-byte SHA-256 block multiple). Max parts `ATTACHMENT_MAX_PARTS = 10_000`.
- **Default max attachment size:** `DEFAULT_ATTACHMENT_MAX_BYTES = 1_073_741_824` (1 GiB). Legacy single-POST capped at `attachment_max_bytes.min(attachment_part_bytes)` (default 5 MiB).
- **No DB locks across S3 I/O:** Never hold PostgreSQL transactions or row locks open during `create_multipart`, `put_part`, `complete_multipart`, or `abort_multipart`.
- **PowerSync isolation:** Do NOT add `attachment_upload_sessions` to `ALTER PUBLICATION powersync`.
- **Portal bundle isolation:** Never import `@powersync/*`, `@journeyapps/wa-sqlite`, or `web/src/ops/*` into `web/src/components/ui/`, `web/src/shared/`, or `web/src/portal/` (enforced by `web/src/ops/__tests__/bundle-isolation.test.ts`).
- **UI primitives & accessibility:** Use shared Tailwind semantic tokens and an ARIA `role="progressbar"` component in `web/src/components/ui/progress.tsx`; never use native `<progress>`.
- **Documentation & comments:** All code, comments (`///` / `/** ... */` on every new/modified public/exported symbol), commits, and specs in English; update both English and Japanese manual pages (`website/docs/` and `website/i18n/ja/docusaurus-plugin-content-docs/current/`).

## Review Focus

- **Zero-byte files (`size_bytes = 0`):** Must be rejected with HTTP `400` on `POST .../uploads` and upfront in the frontend queue without creating an S3 multipart upload — pinned by tests in Task 3 and Task 5.
- **Network drop right after server commits part `k` (client never sees `200`):** Retrying `PUT .../parts/{k}` with identical bytes (or resyncing via `GET .../uploads/{id}`) must succeed idempotently without double-hashing or corrupting `sha256`, while sending mismatched bytes for an already-committed part returns `409` — pinned by tests in Task 3 and Task 5.
- **Session expires while paused (`expires_at <= NOW()`):** Backend rejects `GET`/`PUT`/`complete` with `404`; clicking **Resume** in the UI detects `404` and transparently starts a fresh session from part 1; background GC aborts expired sessions in S3 and deletes them without touching active or leased rows — pinned by tests in Task 2, Task 3, and Task 5.
- **Portal ticket closed mid-upload:** `POST /api/v1/portal/attachments/uploads/{id}/complete` must re-verify ticket open status, abort the S3 multipart upload, delete the session row, and return `400` without inserting into `ticket_attachments` — pinned by a test in Task 3.
- **Token expiry during long upload & ticket switch / unmount:** Frontend must refresh expiring tokens before part `PUT`s and abort in-flight uploads on cancel, unmount, or ticket change so late completions never leak into another ticket — pinned by tests in Task 5 and Task 6.

---

## File Structure

- `crates/kinet-api/Cargo.toml` — enable `compress` feature on `sha2`.
- `crates/kinet-api/migrations/0008_attachment_upload_sessions.sql` — `attachment_upload_sessions` table and indexes.
- `crates/kinet-api/src/config.rs` — 1 GiB default, `ATTACHMENT_PART_BYTES`, `ATTACHMENT_MAX_PARTS`, `attachment_upload_concurrency`, `attachment_part_bytes` (validated 64-byte multiple).
- `crates/kinet-api/src/attachments/mod.rs` — refactored from `src/attachments.rs`; defines `AttachmentStore`, `AttachmentSettings`, router with per-route `DefaultBodyLimit`, shared validation helpers, legacy single-POST (capped & semaphore-gated), download, and delete.
- `crates/kinet-api/src/attachments/hash.rs` — `ResumableSha256` backed by `sha2::compress256`.
- `crates/kinet-api/src/attachments/gc.rs` — `run_upload_gc_sweep` & `spawn_upload_gc_scheduler` (`FOR UPDATE SKIP LOCKED` lease claim).
- `crates/kinet-api/src/attachments/multipart.rs` — 10 operator/portal multipart upload endpoints and DTOs.
- `crates/kinet-api/src/lib.rs` & `crates/kinet-api/src/main.rs` — `AppState` (`AttachmentStore`, `upload_semaphore`) and GC scheduler lifecycle.
- `crates/kinet-api/src/openapi.rs` & `crates/kinet-api/openapi.json` — OpenAPI 3.1 registration & regenerated spec.
- `crates/kinet-api/tests/common/mod.rs` & `crates/kinet-api/tests/attachments_test.rs` — test state wiring & integration tests.
- `infra/nginx/default.conf`, `docker-compose.yml`, `infra/aws/docker-compose.yml` — Nginx streaming part proxy & 1 GiB defaults.
- `web/src/generated/api/` — regenerated TypeScript bindings.
- `web/src/components/ui/progress.tsx` — shared ARIA `Progress` component.
- `web/src/shared/types.ts` & `web/src/shared/Attachments.tsx` — extended `AttachmentSettings`, multipart client, `useAttachmentUploadQueue`, `AttachmentUploadList`.
- `web/src/ops/components/TicketDetail.tsx` & `web/src/portal/PortalTicketDetail.tsx` — upload queue UI integration.
- `web/src/shared/__tests__/attachments.test.tsx` & `web/src/ops/__tests__/attachments-ui.test.tsx` — frontend unit & component tests.
- `website/docs/{operations/configuration,guides/tickets,guides/requester-portal}.md` & `website/i18n/ja/docusaurus-plugin-content-docs/current/{operations/configuration,guides/tickets,guides/requester-portal}.md` — bilingual manual updates.

---

### Task 1: Config Limits, `ResumableSha256`, `AttachmentStore`, and Module Refactor

**Files:**
- Modify: `crates/kinet-api/Cargo.toml`
- Modify: `crates/kinet-api/src/config.rs`
- Create: `crates/kinet-api/src/attachments/hash.rs`
- Create: `crates/kinet-api/src/attachments/mod.rs` (replacing `crates/kinet-api/src/attachments.rs`)
- Modify: `crates/kinet-api/src/lib.rs`
- Modify: `crates/kinet-api/src/main.rs`
- Modify: `crates/kinet-api/tests/common/mod.rs`
- Modify: `crates/kinet-api/tests/attachments_test.rs`

**Interfaces:**
- Produces:
  - `config::DEFAULT_ATTACHMENT_MAX_BYTES: u64 = 1_073_741_824`
  - `config::ATTACHMENT_PART_BYTES: u64 = 5 * 1024 * 1024`
  - `config::ATTACHMENT_MAX_PARTS: u64 = 10_000`
  - `config::DEFAULT_ATTACHMENT_UPLOAD_CONCURRENCY: usize = 4`
  - `Config { ..., pub attachment_max_bytes: u64, pub attachment_part_bytes: u64, pub attachment_upload_concurrency: usize }`
  - `attachments::AttachmentStore: ObjectStore + MultipartStore`
  - `attachments::AttachmentSettings { pub enabled: bool, pub max_bytes: u64, pub part_bytes: u64, pub single_upload_max_bytes: u64 }`
  - `attachments::hash::ResumableSha256` with `initial_state() -> [u8; 32]`, `update_aligned(state: &[u8], chunk: &[u8]) -> Result<[u8; 32], anyhow::Error>`, `finalize_chunk(state: &[u8], final_chunk: &[u8], total_bytes: u64) -> Result<String, anyhow::Error>`
  - `AppState { ..., pub storage: Option<Arc<dyn AttachmentStore>>, pub upload_semaphore: Arc<tokio::sync::Semaphore> }`
  - `attachments::acquire_upload_permit(state: &AppState) -> Result<tokio::sync::OwnedSemaphorePermit, ApiError>` (30s timeout → `ApiError::ServiceUnavailable`)

- [ ] **Step 1: Enable `sha2` `compress` feature and write failing unit tests for `Config` and `ResumableSha256`**

In `crates/kinet-api/Cargo.toml`, update `sha2` to `sha2 = { version = "0.10", features = ["compress"] }`.
In `crates/kinet-api/src/config.rs` tests, add assertions for:
- `DEFAULT_ATTACHMENT_MAX_BYTES == 1_073_741_824`
- `cfg.attachment_part_bytes == 5 * 1024 * 1024`
- `cfg.attachment_upload_concurrency == 4`
- `ATTACHMENT_MAX_BYTES` above `ATTACHMENT_PART_BYTES * 10_000` returns `ConfigError::InvalidValue { name: "ATTACHMENT_MAX_BYTES", .. }`
- `ATTACHMENT_UPLOAD_CONCURRENCY` of `0` or `33` returns `ConfigError::InvalidValue { name: "ATTACHMENT_UPLOAD_CONCURRENCY", .. }`, while `8` loads cleanly.

In `crates/kinet-api/src/attachments/hash.rs` (created as stub), add unit tests asserting `ResumableSha256` matches `hex::encode(sha2::Sha256::digest(data))` for:
- Single-part payloads of lengths `1`, `55`, `56`, `63`, `64`, `65`, `127`, `128`, `1000`
- Multi-part payloads split on 64-byte boundaries (e.g. `128 + 1`, `128 + 55`, `128 + 56`, `128 + 64`, `128 + 128`, `256 + 13`)
- Non-64-byte-aligned call to `update_aligned` returns `Err`.

- [ ] **Step 2: Run unit tests to verify they fail**

Run: `cd crates/kinet-api; cargo test --lib config::tests attachments::hash`
Expected: FAIL (missing `hash` module / config fields).

- [ ] **Step 3: Implement `Config` updates, `ResumableSha256`, `AttachmentStore`, and module refactor**

1. Update `crates/kinet-api/src/config.rs` with the new constants, fields, env parsing (`ATTACHMENT_UPLOAD_CONCURRENCY`), and validation (`1 <= attachment_max_bytes <= attachment_part_bytes * ATTACHMENT_MAX_PARTS`, `1 <= attachment_upload_concurrency <= 32`). Update `Config::for_test` defaults accordingly.
2. Implement `crates/kinet-api/src/attachments/hash.rs` using standard FIPS 180-4 SHA-256 initial hash words (`[0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]`), big-endian 32-byte encoding, `sha2::compress256` over 64-byte chunks, and FIPS 180-4 final block padding (`0x80`, zero pad to 56 mod 64, 64-bit big-endian bit length `total_bytes.checked_mul(8)`).
3. Move `crates/kinet-api/src/attachments.rs` to `crates/kinet-api/src/attachments/mod.rs`, add `pub mod hash;`, define `AttachmentStore: ObjectStore + MultipartStore`, update `build_object_store` to return `anyhow::Result<Arc<dyn AttachmentStore>>`, extend `AttachmentSettings` with `part_bytes` and `single_upload_max_bytes` (`state.config.attachment_max_bytes.min(state.config.attachment_part_bytes)`), add `acquire_upload_permit` (30s timeout via `tokio::time::timeout`), update `router(max_bytes: u64, part_bytes: u64)` so legacy single-POST routes cap `DefaultBodyLimit` at `max_bytes.min(part_bytes) + MULTIPART_OVERHEAD_BYTES` and enforce `single_upload_max_bytes` inside `read_upload_form` while holding an upload permit.
4. Update `AppState` in `crates/kinet-api/src/lib.rs`, `crates/kinet-api/src/main.rs`, and `crates/kinet-api/tests/common/mod.rs` to wire `Arc<dyn AttachmentStore>` and `upload_semaphore: Arc::new(tokio::sync::Semaphore::new(config.attachment_upload_concurrency))`.
5. Add/update a test in `crates/kinet-api/tests/attachments_test.rs` confirming `AttachmentSettings` includes `part_bytes` and `single_upload_max_bytes`, and legacy single-POST returns `413` when a file exceeds `single_upload_max_bytes` even when `attachment_max_bytes` is larger (using `config.attachment_part_bytes = 128`, `config.attachment_max_bytes = 1024`).

- [ ] **Step 4: Run tests and static checks**

Run: `cd crates/kinet-api; cargo test --lib; cargo test --test attachments_test; cargo fmt --check; cargo clippy --all-targets -- -D warnings`
Expected: PASS with zero warnings.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/Cargo.toml crates/kinet-api/Cargo.lock crates/kinet-api/src crates/kinet-api/tests
git commit -m "feat(api): add resumable SHA-256, AttachmentStore trait, and 1 GiB attachment config"
```

---

### Task 2: Upload Session Migration and Background GC Sweep

**Files:**
- Create: `crates/kinet-api/migrations/0008_attachment_upload_sessions.sql`
- Create: `crates/kinet-api/src/attachments/gc.rs`
- Modify: `crates/kinet-api/src/attachments/mod.rs`
- Modify: `crates/kinet-api/src/main.rs`
- Modify: `crates/kinet-api/tests/attachments_test.rs`

**Interfaces:**
- Consumes: `attachments::AttachmentStore` (Task 1)
- Produces:
  - PostgreSQL table `attachment_upload_sessions` (exact columns/constraints from Spec §4, NOT in `powersync` publication)
  - `attachments::gc::UploadGcStats { pub claimed: u64, pub cleaned: u64, pub failed: u64 }`
  - `attachments::gc::run_upload_gc_sweep(pool: &PgPool, store: &Arc<dyn AttachmentStore>) -> Result<UploadGcStats, sqlx::Error>`
  - `attachments::gc::spawn_upload_gc_scheduler(pool: PgPool, store: Arc<dyn AttachmentStore>) -> tokio::task::JoinHandle<()>`

- [ ] **Step 1: Add migration `0008_attachment_upload_sessions.sql`**

Create `crates/kinet-api/migrations/0008_attachment_upload_sessions.sql` with the exact DDL from Spec §4 (`attachment_upload_sessions`, `gc_claimed_until TIMESTAMPTZ`, `idx_attachment_upload_sessions_expires_at`, `idx_attachment_upload_sessions_owner`), with no `ALTER PUBLICATION powersync` statement.

- [ ] **Step 2: Write failing GC integration test in `crates/kinet-api/tests/attachments_test.rs`**

Add `upload_gc_sweep_aborts_and_deletes_only_expired_unleased_sessions`:
- Create 3 real multipart uploads via `store.create_multipart` and insert rows into `attachment_upload_sessions`:
  1. Expired (`expires_at = NOW() - INTERVAL '1 minute'`, `gc_claimed_until = NULL`)
  2. Active (`expires_at = NOW() + INTERVAL '30 minutes'`, `gc_claimed_until = NULL`)
  3. Expired but actively leased (`expires_at = NOW() - INTERVAL '1 minute'`, `gc_claimed_until = NOW() + INTERVAL '4 minutes'`)
- Also insert a 4th expired row whose `multipart_upload_id` does not exist in `store` (`NotFound` on `abort_multipart`).
- Run `run_upload_gc_sweep(&pool, store)`.
- Assert `stats.claimed == 2`, `stats.cleaned == 2`, `stats.failed == 0`; rows 1 and 4 are deleted from `attachment_upload_sessions`; rows 2 and 3 remain untouched; attempting `store.complete_multipart` on row 1's upload ID fails because it was aborted.

- [ ] **Step 3: Run test to verify it fails**

Run: `cd crates/kinet-api; cargo test --test attachments_test upload_gc_sweep`
Expected: FAIL (`gc` module / `run_upload_gc_sweep` not found).

- [ ] **Step 4: Implement `crates/kinet-api/src/attachments/gc.rs` and wire scheduler into `main.rs`**

1. In `crates/kinet-api/src/attachments/gc.rs`:
   - `const GC_INTERVAL_SECS: u64 = 15 * 60;`
   - `const GC_BATCH_LIMIT: i64 = 100;`
   - `run_upload_gc_sweep`:
     1. Short transaction: claim up to `GC_BATCH_LIMIT` rows where `expires_at < NOW() AND (gc_claimed_until IS NULL OR gc_claimed_until < NOW())` using `ORDER BY expires_at ASC LIMIT $1 FOR UPDATE SKIP LOCKED`, set `gc_claimed_until = NOW() + INTERVAL '5 minutes'`, commit immediately, returning `(id, storage_key, multipart_upload_id)`.
     2. Outside any DB transaction: call `store.abort_multipart(&StorePath::from(storage_key.as_str()), &multipart_upload_id).await` per claimed row. Count `Ok(())` and `Err(object_store::Error::NotFound { .. })` as cleaned; log warning and increment `failed` for other errors (leaving row for retry after lease expiry).
     3. Short query: if `!cleaned_ids.is_empty()`, execute `DELETE FROM attachment_upload_sessions WHERE id = ANY($1)`.
   - `spawn_upload_gc_scheduler`: periodic Tokio loop matching `tickets::archive_job::spawn_archive_scheduler` (stops cleanly on `sqlx::Error::PoolClosed`).
2. Expose `pub mod gc;` in `crates/kinet-api/src/attachments/mod.rs`.
3. In `crates/kinet-api/src/main.rs`, when `storage.is_some()`, spawn `spawn_upload_gc_scheduler` and abort/await it during graceful shutdown alongside `archive_handle`.

- [ ] **Step 5: Run tests and static checks**

Run: `cd crates/kinet-api; cargo test --test attachments_test; cargo fmt --check; cargo clippy --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add crates/kinet-api/migrations/0008_attachment_upload_sessions.sql crates/kinet-api/src/attachments crates/kinet-api/src/main.rs crates/kinet-api/tests/attachments_test.rs
git commit -m "feat(api): add upload sessions migration and lease-based multipart GC sweep"
```

---

### Task 3: Multipart Upload REST Endpoints (Operator & Portal)

**Files:**
- Create: `crates/kinet-api/src/attachments/multipart.rs`
- Modify: `crates/kinet-api/src/attachments/mod.rs`
- Modify: `crates/kinet-api/tests/attachments_test.rs`

**Interfaces:**
- Consumes:
  - `AttachmentStore`, `acquire_upload_permit`, `validate_file_type`, `sanitize_filename`, `normalize_content_type`, `attachment_added_diffs`, `ATTACHMENT_COLUMNS` (Task 1)
  - `hash::ResumableSha256` (Task 1)
  - `attachment_upload_sessions` table (Task 2)
- Produces:
  - DTOs (`utoipa::ToSchema` + `Serialize`/`Deserialize`):
    - `CreateUploadRequest { pub filename: String, pub content_type: Option<String>, pub size_bytes: u64, pub visibility: String, pub comment_id: Option<Uuid> }`
    - `PortalCreateUploadRequest { pub filename: String, pub content_type: Option<String>, pub size_bytes: u64 }`
    - `UploadSessionResponse { pub upload_id: Uuid, pub ticket_id: Uuid, pub filename: String, pub content_type: String, pub size_bytes: i64, pub part_size_bytes: i32, pub total_parts: i32, pub next_part_number: i32, pub uploaded_bytes: i64, pub expires_at: DateTime<Utc> }`
  - 10 Axum handlers (with `#[utoipa::path(...)]`):
    - Ops: `create_upload_session`, `get_upload_session`, `upload_part`, `complete_upload_session`, `abort_upload_session`
    - Portal: `portal_create_upload_session`, `portal_get_upload_session`, `portal_upload_part`, `portal_complete_upload_session`, `portal_abort_upload_session`
  - Wired into `attachments::router(max_bytes, part_bytes)` with `DefaultBodyLimit::max(part_bytes)` on the part `PUT` sub-router and standard body limits on JSON routes.

- [ ] **Step 1: Write failing integration tests in `crates/kinet-api/tests/attachments_test.rs`**

Add integration tests (using `Config` with `attachment_part_bytes = 128`, `attachment_max_bytes = 1024` for fast multi-part execution, plus one assertion with default 5 MiB):
1. `operator_multipart_upload_full_lifecycle_and_idempotent_retries`:
   - Create session for a 300-byte file (`total_parts == 3`: 128 + 128 + 44), verify `201` and `next_part_number == 1`.
   - Reject out-of-order part 2 (`409`), wrong part length on part 1 (`400`).
   - Upload part 1 (`200`, `next_part_number == 2`, `uploaded_bytes == 128`).
   - Re-upload part 1 with **identical** bytes (simulating dropped `200` response) → idempotent `200 OK` (`next_part_number == 2`, `uploaded_bytes == 128`).
   - Re-upload part 1 with **different** bytes → `409 Conflict`.
   - Query `GET /api/v1/attachments/uploads/{id}` → matches `next_part_number == 2`, `uploaded_bytes == 128`.
   - Attempt `POST .../complete` early → `400`.
   - Upload part 2 and part 3 (`next_part_number == 4`, `uploaded_bytes == 300`).
   - Call `POST .../complete` → `201 Created`, verify `sha256 == hex::encode(Sha256::digest(full_300_bytes))`, `size_bytes == 300`, `attachment_added` audit log row exists, session row is deleted, and `GET /api/v1/attachments/{id}/download` returns exact 300 bytes.
   - Retry `POST .../complete` → idempotent `201 Created` returning the same record.
2. `multipart_upload_validation_and_rbac_boundaries`:
   - Zero-byte file (`size_bytes: 0`) → `400` (no session created).
   - Oversized file (`size_bytes > attachment_max_bytes`) → `413`.
   - Blocked extension / MIME (`.svg`, `text/html`) → `400`.
   - Expired session (`UPDATE attachment_upload_sessions SET expires_at = NOW() - INTERVAL '1 second'`) → `GET`, `PUT`, and `complete` all return `404`.
   - Cross-user and cross-workspace isolation: Bob cannot `GET`/`PUT`/`complete`/`DELETE` Alice's portal session (`404`); Alice cannot access Ops upload routes (`403`); Operator cannot resume a `portal` session via `/api/v1/attachments/uploads/{id}` (`404`).
   - Explicit `DELETE` aborts the session (`204`) and subsequent `GET` returns `404`.
3. `portal_multipart_upload_and_ticket_closed_mid_upload`:
   - Requester Alice uploads a 2-part file (200 bytes) to her open inquiry ticket, completes, and downloads exact bytes (`visibility == "public"`, `comment_id == null`).
   - Alice starts a second upload, uploads all parts, then cancels/closes her ticket before calling `complete` → `POST /api/v1/portal/attachments/uploads/{id}/complete` returns `400`, deletes the session, aborts S3 multipart, and creates no `ticket_attachments` row.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd crates/kinet-api; cargo test --test attachments_test multipart`
Expected: FAIL (`404` on new routes).

- [ ] **Step 3: Implement `crates/kinet-api/src/attachments/multipart.rs` and wire routes in `mod.rs`**

Implement all 10 handlers strictly per Spec §5:
- Share ticket/comment validation helpers with `mod.rs` (`validate_operator_target`, `validate_portal_target`).
- `create_upload_session` / `portal_create_upload_session`: validate inputs & target, compute `total_parts = size_bytes.div_ceil(part_size)` (reject `size_bytes == 0` with `400`, `size_bytes > max_bytes` with `413`, `total_parts > ATTACHMENT_MAX_PARTS` with `413`), `store.create_multipart`, insert row with `ResumableSha256::initial_state()` and `expires_at = NOW() + INTERVAL '1 hour'` (best-effort `abort_multipart` on DB failure).
- `upload_part` / `portal_upload_part`: acquire semaphore permit (`acquire_upload_permit`), extract raw `Bytes` body (router `DefaultBodyLimit::max(part_bytes)`), validate owner/workspace/expiry/part number/exact expected length, handle idempotent `part_number == next_part_number - 1` via `last_part_sha256`, compute next `ResumableSha256` state (and `final_sha256` on last part), call `store.put_part(&path, &multipart_upload_id, (part_number - 1) as usize, PutPayload::from(body)).await` outside any DB transaction, execute CAS `UPDATE ... WHERE id = $1 AND uploaded_by = $2 AND next_part_number = $part_number AND expires_at > NOW() RETURNING ...`, handle 0-row CAS race idempotently.
- `complete_upload_session` / `portal_complete_upload_session`: idempotent check against `ticket_attachments` if session already finalized by caller; verify all parts uploaded; re-validate target (on portal closed ticket, abort multipart + delete session + return `400`); call `store.complete_multipart` outside DB tx; atomically delete session + lock ticket `FOR SHARE` + insert `ticket_attachments` + insert `ticket_audit_logs` (best-effort `store.delete` on DB failure).
- `abort_upload_session` / `portal_abort_upload_session`: `DELETE ... RETURNING storage_key, multipart_upload_id` (`404` if none) + best-effort `store.abort_multipart`.
- Wire routes in `attachments::router(max_bytes, part_bytes)` using separate sub-routers for legacy single-POST (`DefaultBodyLimit::max(single_max + MULTIPART_OVERHEAD_BYTES)`), part `PUT` (`DefaultBodyLimit::max(part_bytes)`), and JSON/download/delete routes.

- [ ] **Step 4: Run tests and static checks**

Run: `cd crates/kinet-api; cargo test --test attachments_test; cargo fmt --check; cargo clippy --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/attachments crates/kinet-api/tests/attachments_test.rs
git commit -m "feat(api): add operator and portal chunked multipart attachment upload endpoints"
```

---

### Task 4: OpenAPI Spec, Generated TS Bindings, Nginx, and Docker Compose Config

**Files:**
- Modify: `crates/kinet-api/src/openapi.rs`
- Modify: `crates/kinet-api/openapi.json` (generated)
- Modify: `web/src/generated/api/` (generated)
- Modify: `infra/nginx/default.conf`
- Modify: `docker-compose.yml`
- Modify: `infra/aws/docker-compose.yml`

**Interfaces:**
- Consumes: All 10 multipart handlers and DTOs (`CreateUploadRequest`, `PortalCreateUploadRequest`, `UploadSessionResponse`, extended `AttachmentSettings`) from Tasks 1 & 3.
- Produces: Synchronized `crates/kinet-api/openapi.json`, `web/src/generated/api/`, Nginx streaming part proxy config, and 1 GiB compose defaults.

- [ ] **Step 1: Register new paths & schemas in `crates/kinet-api/src/openapi.rs` and update the unit test**

Add all 10 handler functions to `paths(...)`, add `CreateUploadRequest`, `PortalCreateUploadRequest`, `UploadSessionResponse` to `components(schemas(...))`, and add all 10 paths to `expected_paths` in `openapi::tests::generates_valid_openapi_3_1_with_all_expected_paths_and_security`:
- `/api/v1/tickets/{id}/attachments/uploads`
- `/api/v1/attachments/uploads/{upload_id}`
- `/api/v1/attachments/uploads/{upload_id}/parts/{part_number}`
- `/api/v1/attachments/uploads/{upload_id}/complete`
- `/api/v1/portal/tickets/{id}/attachments/uploads`
- `/api/v1/portal/attachments/uploads/{upload_id}`
- `/api/v1/portal/attachments/uploads/{upload_id}/parts/{part_number}`
- `/api/v1/portal/attachments/uploads/{upload_id}/complete`
(Note: `GET` and `DELETE` share `/api/v1/attachments/uploads/{upload_id}` and `/api/v1/portal/attachments/uploads/{upload_id}`, so 8 new path keys total.)

- [ ] **Step 2: Export OpenAPI JSON and regenerate TypeScript bindings**

Run:
```powershell
cd crates/kinet-api; cargo test --lib openapi; cargo run --bin export_openapi -- --output openapi.json
cd ../../web; npm run generate:api
```
Expected: `openapi` test passes, `crates/kinet-api/openapi.json` updated deterministically, `web/src/generated/api/` regenerated cleanly.

- [ ] **Step 3: Update Nginx and Docker Compose files**

1. In `infra/nginx/default.conf`:
   - Lower `location /api/` `client_max_body_size` from `30m` to `10m` (update comment to explain single-POST 5 MiB cap + overhead).
   - Add the dedicated regex location from Spec §6 (`location ~ ^/api/v1/(?:portal/)?attachments/uploads/[^/]+/parts/[0-9]+$`) with `client_max_body_size 6m;`, `proxy_request_buffering off;`, `proxy_read_timeout 120s;`, `proxy_send_timeout 120s;`.
2. In `docker-compose.yml`:
   - Set `ATTACHMENT_MAX_BYTES: "${ATTACHMENT_MAX_BYTES:-1073741824}"`.
   - Add `ATTACHMENT_UPLOAD_CONCURRENCY: "${ATTACHMENT_UPLOAD_CONCURRENCY:-4}"`.
3. In `infra/aws/docker-compose.yml`:
   - Add `ATTACHMENT_UPLOAD_CONCURRENCY: "${ATTACHMENT_UPLOAD_CONCURRENCY:-}"` under `kinet-api.environment`.

- [ ] **Step 4: Run backend checks**

Run: `cd crates/kinet-api; cargo fmt --check; cargo clippy --all-targets -- -D warnings; cargo test --lib`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/openapi.rs crates/kinet-api/openapi.json web/src/generated/api infra/nginx/default.conf docker-compose.yml infra/aws/docker-compose.yml
git commit -m "chore: update OpenAPI bindings, Nginx part streaming, and 1 GiB compose defaults"
```

---

### Task 5: Shared `Progress` Primitive and Multipart Upload Queue Engine (`web/src/shared/`)

**Files:**
- Create: `web/src/components/ui/progress.tsx`
- Modify: `web/src/shared/types.ts`
- Modify: `web/src/shared/Attachments.tsx`
- Modify: `web/src/shared/__tests__/attachments.test.tsx`
- Modify: `web/src/ops/__tests__/attachments-ui.test.tsx`
- Modify: `web/src/ops/__tests__/bundle-isolation.test.ts`
- Modify: `web/src/ops/__tests__/connector.test.ts`
- Modify: `web/src/ops/__tests__/ticket-suggestions.test.tsx`

**Interfaces:**
- Consumes:
  - Backend multipart endpoints & `AttachmentSettings` shape (Tasks 1 & 3)
  - `apiFetch`, `ensureFreshToken`, `ApiClientError`, `getErrorMessage` from `web/src/shared/api.ts`
- Produces:
  - `Progress` component in `web/src/components/ui/progress.tsx` (`{ value: number; className?: string; 'aria-label'?: string }`, renders `<div role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={clamped} ...>`)
  - Extended `AttachmentSettings { enabled: boolean; max_bytes: number; part_bytes: number; single_upload_max_bytes: number }` and `UploadSessionResponse` in `web/src/shared/types.ts`
  - Exports from `web/src/shared/Attachments.tsx`:
    - `UploadTaskStatus = 'queued' | 'uploading' | 'paused' | 'failed'`
    - `AttachmentUploadTask { id: string; filename: string; totalBytes: number; uploadedBytes: number; status: UploadTaskStatus; error: string | null; resumable: boolean }`
    - `useAttachmentUploadQueue(options: { workspace: 'ops' | 'portal'; ticketId: string | null; settings: AttachmentSettings | null; onUploaded: (record: TicketAttachmentRecord) => void; retryDelaysMs?: number[] }): { tasks: AttachmentUploadTask[]; isUploading: boolean; enqueue: (files: File[], fields?: Record<string, string>) => string | null; resume: (taskId: string) => void; cancel: (taskId: string) => void }`
    - `AttachmentUploadList({ tasks, onResume, onCancel })`

- [ ] **Step 1: Write failing tests in `web/src/shared/__tests__/attachments.test.tsx`**

Update existing `AttachmentSettings` test fixtures to include `part_bytes` and `single_upload_max_bytes`, and add unit/component tests for:
1. `Progress` renders `role="progressbar"` with clamped `aria-valuenow` (`0..100`) and no native `<progress>` element.
2. Small file (`<= single_upload_max_bytes`) routes to single-POST `POST .../attachments`; zero-byte file and `> max_bytes` file are rejected immediately with user-facing messages and zero `fetch` calls.
3. Large file (`> single_upload_max_bytes`, e.g. 250 bytes with `part_bytes: 100`) routes to multipart: calls `POST .../uploads`, sends 3 sequential `PUT .../parts/1..3` (`application/octet-stream`) calling `ensureFreshToken` / passing `Authorization`, updates progress (`uploadedBytes / totalBytes`), calls `POST .../complete`, invokes `onUploaded`, and removes completed row.
4. Transient failure (`503` or network `TypeError`) on part 2 triggers automatic retry (with injectable short `retryDelaysMs: [0, 0]` in tests), queries `GET .../uploads/{id}` to resync `next_part_number`, skips already-committed part 2 when `GET` reports `next_part_number: 3`, and completes cleanly.
5. Exhausting auto-retries puts the task into `paused` state with error message and **Resume** / **Cancel** buttons without calling `DELETE`; clicking **Resume** queries `GET .../uploads/{id}` and finishes remaining parts.
6. Clicking **Resume** when `GET .../uploads/{id}` returns `404` (session expired while paused) transparently starts a new session (`POST .../uploads`) from part 1 and completes.
7. Clicking **Cancel** aborts the active `AbortSignal`, fires `DELETE .../uploads/{id}`, and removes the task.
8. Non-retryable error (`400` blocked file type) fails immediately without retrying.

- [ ] **Step 2: Run frontend tests to verify they fail**

Run: `cd web; npm test -- --run src/shared/__tests__/attachments.test.tsx`
Expected: FAIL (missing `Progress`, `useAttachmentUploadQueue`, `AttachmentUploadList`).

- [ ] **Step 3: Implement `Progress`, type updates, and multipart upload queue**

1. Create `web/src/components/ui/progress.tsx` (zero PowerSync/WASM imports; `role="progressbar"`, Tailwind semantic tokens `bg-muted` track and `bg-primary` indicator bar, smooth width transition).
2. Update `AttachmentSettings` and add `UploadSessionResponse` in `web/src/shared/types.ts`, and update existing `attachments: { enabled: ..., max_bytes: ... }` mock fixtures in `web/src/shared/__tests__/attachments.test.tsx`, `web/src/ops/__tests__/attachments-ui.test.tsx`, `web/src/ops/__tests__/bundle-isolation.test.ts`, `web/src/ops/__tests__/connector.test.ts`, and `web/src/ops/__tests__/ticket-suggestions.test.tsx` to include `part_bytes` and `single_upload_max_bytes`.
3. In `web/src/shared/Attachments.tsx`:
   - Keep `uploadAttachment` / `uploadAttachments` backwards compatible (or update internal helper) while adding the multipart upload engine:
     - `isRetryableUploadError(err)`: `true` for network `TypeError` (excluding `AbortError`) and `ApiClientError` with status in `{408, 429, 500, 502, 503, 504}`.
     - `sleepWithAbort(ms, signal)`: resolves after `ms` (plus up to 20% jitter when `ms > 0`) or rejects immediately with `AbortError` when `signal` aborts.
     - Default retry delays: `[1000, 2000, 4000, 8000, 16000]` (5 retries).
     - Sequential execution for multipart tasks (at most 1 active multipart file at a time, 1 part at a time via `file.slice(start, end)`), calling `await ensureFreshToken()` before each part `PUT` (if access token is expiring soon) and sending `Content-Type: application/octet-stream`.
     - Before retrying a failed part or resuming a paused task, call `GET .../uploads/{upload_id}` to sync `next_part_number` / `uploaded_bytes` (restarting from `POST .../uploads` on `404`).
     - On `ticketId` change or component unmount, abort all active `AbortController`s, clear tasks, and fire best-effort `DELETE` for active/paused upload sessions; ignore any late completion whose `ticket_id !== currentTicketIdRef.current`.
   - Implement `AttachmentUploadList` using `Progress`, `Button`, `RotateCcw`/`X` icons from `lucide-react`, showing filename, `formatFileSize(uploadedBytes) / formatFileSize(totalBytes)`, percent (`tabular-nums`), inline error text when paused/failed, **Resume** button (when `resumable`), and **Cancel** button.

- [ ] **Step 4: Run tests and type check**

Run: `cd web; npx tsc --noEmit; npm test -- --run src/shared/__tests__/attachments.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/components/ui/progress.tsx web/src/shared/types.ts web/src/shared/Attachments.tsx web/src/shared/__tests__/attachments.test.tsx web/src/ops/__tests__/attachments-ui.test.tsx web/src/ops/__tests__/bundle-isolation.test.ts web/src/ops/__tests__/connector.test.ts web/src/ops/__tests__/ticket-suggestions.test.tsx
git commit -m "feat(web): add Progress primitive and chunked multipart upload queue with retry and resume"
```

---

### Task 6: Integrate Upload Queue UI into Operator Workbench & Requester Portal

**Files:**
- Modify: `web/src/ops/components/TicketDetail.tsx`
- Modify: `web/src/portal/PortalTicketDetail.tsx`
- Modify: `web/src/ops/__tests__/attachments-ui.test.tsx`
- Modify: `web/src/shared/__tests__/attachments.test.tsx`

**Interfaces:**
- Consumes: `useAttachmentUploadQueue`, `AttachmentUploadList`, `AttachmentSettings` (Task 5)
- Produces: Live multipart progress, retry, resume, and cancel UX in both `TicketDetail` (ticket & comment attachments) and `PortalTicketDetail`, with bundle isolation intact.

- [ ] **Step 1: Write failing component integration tests**

1. In `web/src/ops/__tests__/attachments-ui.test.tsx`:
   - Update `attachments` session fixture to include `part_bytes` and `single_upload_max_bytes`.
   - Add test verifying a large file dropped onto `TicketDetail` uploads through `/api/v1/tickets/{id}/attachments/uploads` → parts → complete, renders progress / **Resume** after transient exhaustion, and appends the completed attachment to `AttachmentList`.
   - Add test verifying switching `ticket.id` mid-upload aborts the in-flight upload (`DELETE`) and does not append the previous ticket's attachment into the newly selected ticket.
2. In `web/src/shared/__tests__/attachments.test.tsx` (`PortalTicketDetail` suite):
   - Add test verifying a large file uploaded in `PortalTicketDetail` uses `/api/v1/portal/tickets/{id}/attachments/uploads` → `/api/v1/portal/attachments/uploads/{upload_id}/parts/{n}` → complete, renders `AttachmentUploadList`, and appends the attachment on completion.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd web; npm test -- --run src/ops/__tests__/attachments-ui.test.tsx src/shared/__tests__/attachments.test.tsx`
Expected: FAIL (views still call old `uploadAttachments` only).

- [ ] **Step 3: Wire `useAttachmentUploadQueue` and `AttachmentUploadList` in `TicketDetail.tsx` and `PortalTicketDetail.tsx`**

1. In `web/src/ops/components/TicketDetail.tsx`:
   - Replace `uploadingCount` / `uploadFiles` with `useAttachmentUploadQueue({ workspace: 'ops', ticketId: currentTicket.id, settings: attachmentSettings, onUploaded: (record) => setUploadedAttachments((prev) => [...prev, record]) })`.
   - Pass validation error returned by `enqueue(...)` to `setActionError`.
   - Render `<AttachmentUploadList tasks={uploadQueue.tasks} onResume={uploadQueue.resume} onCancel={uploadQueue.cancel} />` beneath the ticket `AttachmentDropzone`.
   - Keep comment attachment staging (`stagedCommentFiles`) working seamlessly by calling `uploadQueue.enqueue(files, { visibility, comment_id })` when a comment is posted.
2. In `web/src/portal/PortalTicketDetail.tsx`:
   - Replace `isUploading` / `handleUploadFiles` with `useAttachmentUploadQueue({ workspace: 'portal', ticketId: ticket?.id ?? null, settings: attachmentSettings, onUploaded: (record) => setAttachments((prev) => [...prev, record]) })`.
   - Render `<AttachmentUploadList tasks={uploadQueue.tasks} onResume={uploadQueue.resume} onCancel={uploadQueue.cancel} />` beneath `AttachmentDropzone`.

- [ ] **Step 4: Build production bundle and run full frontend test suite (including bundle isolation)**

Run: `cd web; npm run build; npm test -- --run`
Expected: `tsc --noEmit`, `vite build`, all unit/component tests, and `web/src/ops/__tests__/bundle-isolation.test.ts` PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/ops/components/TicketDetail.tsx web/src/portal/PortalTicketDetail.tsx web/src/ops/__tests__/attachments-ui.test.tsx web/src/shared/__tests__/attachments.test.tsx
git commit -m "feat(web): wire multipart upload progress, resume, and cancel into Ops and Portal"
```

---

### Task 7: Bilingual Manual Updates and End-to-End Verification

**Files:**
- Modify: `website/docs/operations/configuration.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/operations/configuration.md`
- Modify: `website/docs/guides/tickets.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/tickets.md`
- Modify: `website/docs/guides/requester-portal.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/requester-portal.md`

**Interfaces:**
- Consumes: Finalized configuration defaults (`ATTACHMENT_MAX_BYTES = 1073741824`, `ATTACHMENT_UPLOAD_CONCURRENCY = 4`), Nginx 10m/6m chunked streaming notes, and user-visible progress/retry/resume/cancel UX from Tasks 1–6.
- Produces: Synchronized `en` & `ja` manual docs and verified full-stack checks.

- [ ] **Step 1: Update English and Japanese manual pages together**

1. `configuration.md` (`en` & `ja`):
   - Update `ATTACHMENT_MAX_BYTES` default to `1073741824` (1 GiB), note that files larger than 5 MiB are uploaded in 5 MiB chunks so Nginx `client_max_body_size` stays small (`10m` / `6m` streaming for part uploads).
   - Document `ATTACHMENT_UPLOAD_CONCURRENCY` (default `4`, integer `1`–`32`, caps simultaneous upload parts held in memory).
2. `tickets.md` (`en` & `ja`):
   - Update default file size limit from 25 MB to 1 GB.
   - Describe visible large-file upload behavior: live progress bar with transferred size, automatic retries on temporary network errors, **Resume** button if an upload is interrupted while the page stays open, and **Cancel** button.
3. `requester-portal.md` (`en` & `ja`):
   - Update default file size limit from 25 MB to 1 GB and mention progress, automatic retries, **Resume**, and **Cancel** for large files.
- Keep user-facing terminology only (no internal Rust module names or DB columns) and preserve matching `{#anchor}` heading IDs in Japanese pages.

- [ ] **Step 2: Verify Docusaurus manual build across both locales**

Run: `cd website; npm run build`
Expected: PASS for both `en` and `ja` with zero broken links.

- [ ] **Step 3: Run full verification suite (backend + frontend + Docker Compose E2E if Docker is running)**

Run:
```powershell
cd crates/kinet-api; cargo fmt --check; cargo clippy --all-targets -- -D warnings; cargo test
cd ../../web; npm run build; npm test -- --run
```
(If Docker daemon is available, also verify `docker compose up -d --build` and a real >5 MiB multipart upload through Nginx to `adobe/s3mock`, plus `node scripts/e2e-verify.mjs`.)
Expected: All checks and tests PASS.

- [ ] **Step 4: Commit**

```bash
git add website/docs website/i18n/ja
git commit -m "docs: document 1 GiB chunked attachment uploads and concurrency setting (en & ja)"
```
