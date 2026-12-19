# Chunked Multipart Attachment Uploads (Up to 1 GiB) Design

**Date:** 2026-12-19

## Intent & Why

`kinet` currently uploads ticket and comment attachments via a single `multipart/form-data` `POST` request (`POST /api/v1/tickets/{id}/attachments` and `POST /api/v1/portal/tickets/{id}/attachments`). In `crates/kinet-api/src/attachments.rs`, `read_upload_form` buffers every chunk into `Vec<Bytes>` in memory before calling `store.put(...)`, and `infra/nginx/default.conf` caps `/api/` bodies at `30m` with default request buffering enabled.

This design works for small files (`DEFAULT_ATTACHMENT_MAX_BYTES = 25 MiB`), but cannot safely support large attachments (up to **1 GiB**) under tight container memory budgets—notably the AWS deployment profile in `infra/aws/docker-compose.yml` where `kinet-api` is capped at `192m` and `kinet-web` (Nginx) at `64m`. Larger uploads over unreliable networks also need per-chunk retry and same-tab resume so a transient error does not restart a 1 GiB transfer from zero.

## Goals, Non-Goals, and Anti-Goals

### Goals
- Support uploading ticket and comment attachments up to **1 GiB** (`DEFAULT_ATTACHMENT_MAX_BYTES = 1_073_741_824`, still configurable via `ATTACHMENT_MAX_BYTES`) in both the Operator Workbench (`/ops/*`) and Requester Portal (`/portal/*`).
- Keep `kinet-api` and Nginx memory usage strictly bounded regardless of total file size (each part request is at most **5 MiB**, Nginx streams parts without request buffering, and `kinet-api` enforces a global upload-part concurrency semaphore).
- Provide **same-tab retry and resume**: automatic exponential-backoff retry for transient part failures, live upload progress, cancel (aborting S3 multipart state), and a manual **Resume** action if retries are exhausted while the tab stays open.
- Preserve `kinet`'s **single-origin, RBAC-enforced, no-presigned-URL** architecture and keep exact, server-verified whole-file `sha256` digests in `ticket_attachments` and `ticket_audit_logs` with zero extra S3 reads on completion.
- Persist in-progress upload sessions in PostgreSQL and automatically abort/delete expired abandoned S3 multipart uploads via a background garbage-collection sweep.
- Keep existing single-POST `multipart/form-data` endpoints working for small files (`<= 5 MiB`) so small uploads (screenshots, short logs) and existing API callers remain fast and single-request.
- Keep OpenAPI (`crates/kinet-api/openapi.json`), generated TypeScript bindings (`web/src/generated/api/`), tests, and bilingual (`en` & `ja`) manual pages in sync.

### Non-Goals
- **1 GiB browser download streaming** (`web/src/shared/Attachments.tsx` `saveAttachment` currently uses `fetch -> Blob`; deferred to a separate change).
- **Cross-reload / cross-tab upload resume** (persisting upload sessions in `localStorage` and re-matching re-selected files after closing or reloading the page).
- **Presigned S3 URLs** or direct browser-to-S3 uploads.
- **Per-file parallel part uploads** (parts for a single file are uploaded sequentially).

### Anti-Goals
- Buffering more than one part (`5 MiB`) per active upload in `kinet-api` or buffering part bodies to disk/RAM in Nginx.
- Holding PostgreSQL row locks or transactions open across S3 network I/O (`create_multipart`, `put_part`, `complete_multipart`, `abort_multipart`).
- Breaking Requester Portal bundle isolation (`web/src/ops/__tests__/bundle-isolation.test.ts` must continue passing with zero PowerSync/WASM imports in `web/src/components/ui/`, `web/src/shared/`, or `web/src/portal/`).
- Replicating temporary upload sessions through PowerSync (`attachment_upload_sessions` must **not** be added to the `powersync` publication).
- Falling back to native `<progress>` elements or duplicating markup outside shared UI primitives.

## Constraints

- **Container memory limits:** Must operate reliably inside `kinet-api` `192m` and `kinet-web` (Nginx) `64m` (`infra/aws/docker-compose.yml`).
- **S3 / R2 / MinIO / S3Mock compatibility:** All non-final multipart parts must be an exact fixed size of `5 MiB` (`5_242_880` bytes), satisfying AWS S3's 5 MiB minimum and Cloudflare R2's uniform non-final part size requirement. Total parts must not exceed S3's `10_000`-part ceiling.
- **SHA-256 block alignment:** `5 MiB = 5_242_880` bytes is an exact multiple of SHA-256's 64-byte compression block (`81_920` blocks), enabling exact intermediate SHA-256 state checkpointing between parts.
- **JWT lifetime:** Access tokens expire every `JWT_ACCESS_TTL_SECS` (default 15 minutes). Chunked uploads spanning longer than 15 minutes must seamlessly refresh tokens via `ensureFreshToken()` / `apiFetch`'s single-flight `401` refresh.
- **RBAC parity:** Operator multipart endpoints enforce `OperatorUser` and ticket/comment visibility rules identical to `upload_ticket_attachment`. Portal multipart endpoints enforce `RequesterUser`, ticket ownership, `inquiry`/`request` ticket types, open ticket status, `visibility = 'public'`, and `comment_id = null` identical to `portal_upload_attachment`. Upload sessions are bound to `(uploaded_by, workspace)` so neither role nor another user can inspect, append to, complete, or abort someone else's session.
- **Language & docs:** All code, comments, specs, and plans in English; user/operator manual updated in both English (`website/docs/`) and Japanese (`website/i18n/ja/`).

## Approaches Considered

1. **Approach 1: PostgreSQL Upload Sessions + Sequential 5 MiB Parts + Checkpointed SHA-256 (Selected)**
   - Client sends fixed `5 MiB` raw binary chunks sequentially (`PUT .../parts/{part_number}`). Server forwards each chunk via `object_store::MultipartStore::put_part`, checkpoints the 32-byte SHA-256 state in PostgreSQL, and finalizes SHA-256 in 0 ms on the final part. Background sweep aborts expired S3 multipart uploads. Existing single-POST routes stay active for `<= 5 MiB` files.
   - *Tradeoffs:* Single-file throughput is sequential rather than multi-part parallel, in exchange for minimal bounded memory (`5 MiB` per active file, strictly capped by a server-wide semaphore), exact whole-file `sha256` with zero S3 re-reads, restart-safe session tracking, and automatic orphan cleanup.
2. **Approach 2: PostgreSQL Upload Sessions + Parallel Part Uploads + Post-Complete S3 Stream Hashing**
   - Allows 2–3 concurrent parts per file, then either streams the assembled object back from S3 on `complete` to compute `sha256` or replaces `sha256` with a composite checksum.
   - *Tradeoffs:* Higher single-file speed on very fast links, but multiplies peak memory (`files × parallel_parts × 5 MiB`) against the `192m` budget and adds multi-second `complete` latency (or breaks whole-file `sha256` compatibility).
3. **Approach 3: In-Memory Upload Sessions (No Database Table)**
   - Keeps active sessions in an in-memory `RwLock<HashMap>` in `AppState`.
   - *Tradeoffs:* No migration needed, but any restart/redeploy drops all active uploads, orphans S3 multipart uploads until S3 bucket lifecycle rules clean them up, and prevents horizontal scaling.

## Design

### 1. Configuration & Limits

- **Fixed part size:** `ATTACHMENT_PART_BYTES: u64 = 5 * 1024 * 1024` (`5_242_880` bytes).
- **Default max attachment size:** Raise `DEFAULT_ATTACHMENT_MAX_BYTES` in `crates/kinet-api/src/config.rs` from `25 MiB` to **`1 GiB` (`1_073_741_824` bytes)**. Update default `ATTACHMENT_MAX_BYTES` in `docker-compose.yml` to `1073741824`.
  - Validate `1 <= ATTACHMENT_MAX_BYTES <= ATTACHMENT_PART_BYTES * 10_000` (50,000 MiB) in `Config::from_lookup` so `total_parts` can never exceed S3's 10,000-part maximum.
- **Single-POST size limit:** `single_upload_max_bytes = attachment_max_bytes.min(ATTACHMENT_PART_BYTES)` (at most `5 MiB`). Axum's `DefaultBodyLimit` on the legacy single-POST `multipart/form-data` routes becomes `single_upload_max_bytes + MULTIPART_OVERHEAD_BYTES` (`5 MiB + 64 KiB`). Requests exceeding `single_upload_max_bytes` return `413 Payload Too Large` with a message directing large files to the multipart upload API.
- **Part upload concurrency limit:** Add `ATTACHMENT_UPLOAD_CONCURRENCY` (default `4`, valid range `1..=32`) to `Config`, backed by a shared `Arc<tokio::sync::Semaphore>` in `AppState`.
  - Both single-POST uploads and multipart `PUT .../parts/{part_number}` acquire a permit before buffering/forwarding bytes, with a **30-second acquisition timeout** (returning `503 Service Unavailable` if exhausted, which the client automatically retries).
  - Peak upload payload RAM across the entire `kinet-api` process is hard-capped at `4 × 5 MiB = 20 MiB` by default.
- **Session idle TTL & GC:**
  - Idle TTL: `1 hour` (`expires_at = NOW() + INTERVAL '1 hour'`), refreshed on every accepted part upload.
  - Background GC sweep interval: `15 minutes`, using a short `FOR UPDATE SKIP LOCKED` lease claim (`gc_claimed_until`, 5-minute lease) so no PostgreSQL transaction or lock is ever held across S3 `abort_multipart` I/O.
- **Client-visible settings (`AttachmentSettings`):**
  Extend `AttachmentSettings` (returned by `POST /api/v1/auth/login` and `POST /api/v1/auth/refresh`):
  ```json
  {
    "enabled": true,
    "max_bytes": 1073741824,
    "part_bytes": 5242880,
    "single_upload_max_bytes": 5242880
  }
  ```
  (`part_bytes` and `single_upload_max_bytes` are `0` when `enabled` is `false`, or always populated from config—builder's choice, as long as frontend treats `enabled === false` as disabled and uses `single_upload_max_bytes` / `part_bytes` when `enabled === true`.)

### 2. Object Storage Abstraction (`AttachmentStore`)

`object_store 0.14.3` separates `ObjectStore` and `object_store::multipart::MultipartStore`, and both `AmazonS3` and `object_store::memory::InMemory` implement both traits.

- Define a supertrait in `crates/kinet-api/src/attachments.rs`:
  ```rust
  pub trait AttachmentStore: ObjectStore + MultipartStore {}
  impl<T: ObjectStore + MultipartStore> AttachmentStore for T {}
  ```
- Change `AppState.storage` from `Option<Arc<dyn ObjectStore>>` to `Option<Arc<dyn AttachmentStore>>` and update `build_object_store` and test helpers (`common/mod.rs`) accordingly.
- Map 1-based HTTP/DB `part_number` (`1..=total_parts`) to 0-based `part_idx = (part_number - 1) as usize` when calling `MultipartStore::put_part`.

### 3. Resumable SHA-256 (`sha2` `compress` feature)

Enable the `compress` feature on the existing `sha2 = { version = "0.10", features = ["compress"] }` dependency in `crates/kinet-api/Cargo.toml` (no new crates required).

- Implement a small, unit-tested helper (e.g., `ResumableSha256`) using `sha2::compress256(&mut state, &blocks)`:
  - Initial state: standard FIPS 180-4 SHA-256 initial hash values (`H0..H7`), serialized as 32 big-endian bytes (`BYTEA`).
  - For every non-final part (`part_number < total_parts`), assert `chunk.len() % 64 == 0` (guaranteed because `part_size_bytes == 5 MiB`), compress all 64-byte blocks directly into `state`, and persist the new 32-byte `state` to PostgreSQL.
  - For the final part (`part_number == total_parts`), compress full 64-byte blocks, then apply standard FIPS 180-4 padding (`0x80`, zero bytes to 56 mod 64, and 64-bit big-endian total message bit length `expected_size_bytes * 8`), compress the final 1–2 blocks, and emit the 64-character lowercase hex digest (`final_sha256`).
  - Unit tests must verify byte-for-byte equivalence against `sha2::Sha256::digest` across: 1-part files (1 byte, 55 bytes, 56 bytes, 64 bytes, 100 bytes), exact multi-part multiples (`2 × 64` / `2 × part_size`), and arbitrary multi-part files.

### 4. Database Schema (`migrations/0008_attachment_upload_sessions.sql`)

Create `attachment_upload_sessions` (**not** added to the `powersync` publication):

```sql
CREATE TABLE attachment_upload_sessions (
    id UUID PRIMARY KEY,
    ticket_id UUID NOT NULL REFERENCES tickets(id),
    comment_id UUID,
    uploaded_by UUID NOT NULL REFERENCES users(id),
    workspace TEXT NOT NULL CHECK (workspace IN ('ops', 'portal')),
    visibility TEXT NOT NULL CHECK (visibility IN ('public', 'internal')),
    filename TEXT NOT NULL,
    content_type TEXT NOT NULL,
    expected_size_bytes BIGINT NOT NULL CHECK (expected_size_bytes > 0),
    part_size_bytes INTEGER NOT NULL CHECK (part_size_bytes > 0),
    total_parts INTEGER NOT NULL CHECK (total_parts > 0),
    storage_key TEXT NOT NULL UNIQUE,
    multipart_upload_id TEXT NOT NULL,
    next_part_number INTEGER NOT NULL DEFAULT 1 CHECK (next_part_number >= 1),
    uploaded_bytes BIGINT NOT NULL DEFAULT 0 CHECK (uploaded_bytes >= 0),
    part_etags JSONB NOT NULL DEFAULT '[]'::jsonb,
    sha256_state BYTEA NOT NULL CHECK (octet_length(sha256_state) = 32),
    final_sha256 TEXT,
    last_part_sha256 TEXT,
    expires_at TIMESTAMPTZ NOT NULL,
    gc_claimed_until TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_attachment_upload_sessions_expires_at
    ON attachment_upload_sessions (expires_at);
CREATE INDEX idx_attachment_upload_sessions_owner
    ON attachment_upload_sessions (uploaded_by, ticket_id);
```

- `id` is generated as `Uuid::now_v7()` on session creation and reused as `ticket_attachments.id` upon completion (`storage_key = format!("tickets/{ticket_id}/{id}")`).
- `part_etags` stores an ordered JSON array of `PartId.content_id` strings (`[etag_1, etag_2, ...]`).

### 5. Backend REST Endpoints

All endpoints use `kinet-api`'s existing attachment JSON error format (`ErrorResponse` via `ApiError`) and require attachment storage to be configured (`503` otherwise).

#### Operator Endpoints (`OperatorUser`, `workspace = 'ops'`)
1. **`POST /api/v1/tickets/{id}/attachments/uploads`** (`201 Created`)
   - JSON request:
     ```json
     {
       "filename": "logs.tar.gz",
       "content_type": "application/gzip",
       "size_bytes": 1073741824,
       "visibility": "internal",
       "comment_id": null
     }
     ```
   - Validates `visibility`, sanitizes `filename`, normalizes `content_type`, runs `validate_file_type`, validates `1 <= size_bytes <= attachment_max_bytes` (`413` if over `attachment_max_bytes`, `400` if `0`), and validates ticket existence & optional `comment_id` ownership/visibility (identical to `upload_ticket_attachment`).
   - Calls `store.create_multipart(&storage_key)` and inserts the row in `attachment_upload_sessions` (on DB error, best-effort `abort_multipart`).
   - Returns `UploadSessionResponse`:
     ```json
     {
       "upload_id": "...",
       "ticket_id": "...",
       "filename": "logs.tar.gz",
       "content_type": "application/gzip",
       "size_bytes": 1073741824,
       "part_size_bytes": 5242880,
       "total_parts": 205,
       "next_part_number": 1,
       "uploaded_bytes": 0,
       "expires_at": "2026-12-19T15:30:00Z"
     }
     ```
2. **`GET /api/v1/attachments/uploads/{upload_id}`** (`200 OK`)
   - Returns `UploadSessionResponse` for the caller's active (`uploaded_by == operator.user_id`, `workspace == 'ops'`, `expires_at > NOW()`) session; `404` otherwise.
3. **`PUT /api/v1/attachments/uploads/{upload_id}/parts/{part_number}`** (`200 OK`)
   - Content-Type: `application/octet-stream` (raw binary bytes), Axum `DefaultBodyLimit::max(ATTACHMENT_PART_BYTES)`.
   - Acquires global concurrency semaphore permit (30s timeout → `503`).
   - Loads session (`uploaded_by == caller`, `workspace == 'ops'`, `expires_at > NOW()`, else `404`).
   - Validates `1 <= part_number <= total_parts` (`400` otherwise) and exact expected byte length for `part_number`:
     - Non-final (`part_number < total_parts`): must equal `session.part_size_bytes`.
     - Final (`part_number == total_parts`): must equal `expected_size_bytes - (total_parts - 1) * part_size_bytes`.
     - Size mismatch returns `400 Bad Request` (or `413` if Axum body limit trips).
   - Ordering & idempotency:
     - `part_number > next_part_number` → `409 Conflict` (`BusinessConflict`).
     - `part_number < next_part_number`: if `part_number == next_part_number - 1` and `hex(Sha256::digest(&body)) == last_part_sha256` → return `200 OK` with current `UploadSessionResponse` (no S3 call, no DB write). Otherwise → `409 Conflict`.
     - `part_number == next_part_number`:
       1. Advance `ResumableSha256` from `session.sha256_state` and compute `part_sha256` (and `final_sha256` when `part_number == total_parts`).
       2. Call `store.put_part(&storage_key, &multipart_upload_id, (part_number - 1) as usize, PutPayload::from(body)).await` with **no DB lock held**.
       3. Execute conditional CAS `UPDATE attachment_upload_sessions SET ... WHERE id = $1 AND uploaded_by = $2 AND next_part_number = $part_number AND expires_at > NOW() RETURNING ...`.
       4. If 0 rows updated, re-read the session: if `next_part_number == part_number + 1` and `last_part_sha256 == part_sha256`, return idempotent `200 OK`; if missing/expired return `404`; else `409 Conflict`.
   - Returns updated `UploadSessionResponse`.
4. **`POST /api/v1/attachments/uploads/{upload_id}/complete`** (`201 Created`)
   - Loads session (`uploaded_by == caller`, `workspace == 'ops'`, `expires_at > NOW()`); if missing, checks whether `ticket_attachments` already contains `id = upload_id` uploaded by this caller (idempotent retry after drop → returns `201 Created` with existing `TicketAttachmentRecord`), else `404`.
   - Verifies `next_part_number == total_parts + 1`, `uploaded_bytes == expected_size_bytes`, and `final_sha256.is_some()` (else `400` incomplete upload).
   - Re-validates ticket & optional `comment_id` rules.
   - Calls `store.complete_multipart(&storage_key, &multipart_upload_id, part_ids).await`.
   - Atomically in one PostgreSQL transaction:
     - `DELETE FROM attachment_upload_sessions WHERE id = $1 RETURNING id` (if 0 rows, fetch existing `ticket_attachments` row for idempotent `201` return).
     - `SELECT is_archived FROM tickets WHERE id = $ticket_id FOR SHARE` (serializing with archive sweep, matching `store_attachment`).
     - `INSERT INTO ticket_attachments (...)` and `INSERT INTO ticket_audit_logs (...)` (`action = 'attachment_added'`).
     - On DB error after `complete_multipart`, best-effort `store.delete(&storage_key)`.
   - Returns `201 Created` with `TicketAttachmentRecord`.
5. **`DELETE /api/v1/attachments/uploads/{upload_id}`** (`204 No Content`)
   - Deletes the caller's session row (`WHERE id = $1 AND uploaded_by = $2 AND workspace = 'ops' RETURNING storage_key, multipart_upload_id`; `404` if none) and performs best-effort `store.abort_multipart`.

#### Portal Endpoints (`RequesterUser`, `workspace = 'portal'`)
Mirror the 5 operator routes under `/api/v1/portal/...`:
- `POST /api/v1/portal/tickets/{id}/attachments/uploads` (JSON body: `{ filename, content_type, size_bytes }`; forces `visibility = 'public'`, `comment_id = null`, validates requester owns the open `inquiry`/`request` ticket)
- `GET /api/v1/portal/attachments/uploads/{upload_id}`
- `PUT /api/v1/portal/attachments/uploads/{upload_id}/parts/{part_number}`
- `POST /api/v1/portal/attachments/uploads/{upload_id}/complete` (re-checks ticket is still open before finalizing; if closed mid-upload, aborts multipart upload, deletes session, and returns `400`)
- `DELETE /api/v1/portal/attachments/uploads/{upload_id}`

#### Background Garbage Collector (`spawn_upload_gc_scheduler`)
- Spawned in `crates/kinet-api/src/main.rs` alongside `spawn_archive_scheduler` (and aborted cleanly on shutdown).
- Every 15 minutes, runs `run_upload_gc_sweep` (also exposed for integration testing) in three steps so no PostgreSQL transaction or connection lock is ever held during S3 I/O:
  1. **Claim batch (short transaction):** Select up to 100 rows where `expires_at < NOW() AND (gc_claimed_until IS NULL OR gc_claimed_until < NOW())` with `ORDER BY expires_at ASC LIMIT 100 FOR UPDATE SKIP LOCKED`, set `gc_claimed_until = NOW() + INTERVAL '5 minutes'`, and commit immediately (`RETURNING id, storage_key, multipart_upload_id`).
  2. **Abort in S3 (no DB transaction):** Call `store.abort_multipart` for each claimed row. Treat `Ok(())` and `object_store::Error::NotFound` as cleaned; on transient S3 errors, log a warning and leave the row so the next sweep retries after the 5-minute lease expires.
  3. **Delete cleaned rows (short query):** `DELETE FROM attachment_upload_sessions WHERE id = ANY($1)` for the successfully aborted IDs.

### 6. Nginx & Infrastructure (`infra/nginx/default.conf`, `docker-compose.yml`)

- Lower `location /api/` `client_max_body_size` from `30m` to `10m` (covers `5 MiB` legacy single-POST multipart form + overhead).
- Add a dedicated regex location for part uploads with request buffering disabled so Nginx streams the 5 MiB body straight to `kinet-api` without touching RAM/disk buffers:
  ```nginx
  location ~ ^/api/v1/(?:portal/)?attachments/uploads/[^/]+/parts/[0-9]+$ {
      client_max_body_size 6m;
      proxy_request_buffering off;
      proxy_pass http://kinet-api:8080;
      proxy_http_version 1.1;
      proxy_set_header Connection "";
      proxy_set_header Host $host;
      proxy_set_header X-Real-IP $remote_addr;
      proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
      proxy_set_header X-Forwarded-Proto $scheme;
      proxy_read_timeout 120s;
      proxy_send_timeout 120s;
  }
  ```
- Update `docker-compose.yml` default `ATTACHMENT_MAX_BYTES` to `1073741824`.

### 7. Frontend Upload Queue & UI (`web/`)

All shared upload logic and primitives remain strictly free of `@powersync/*` and `@journeyapps/wa-sqlite` imports.

1. **Shared Progress primitive (`web/src/components/ui/progress.tsx`)**
   - Accessible `role="progressbar"` component (`aria-valuemin={0}`, `aria-valuemax={100}`, `aria-valuenow`, `aria-label`) styled with semantic Tailwind tokens (`bg-muted` track, `bg-primary` indicator) — no native `<progress>` element.
2. **Multipart upload client & retry/resume engine (`web/src/shared/Attachments.tsx`)**
   - Size routing:
     - `file.size === 0` or `file.size > settings.max_bytes`: reject immediately with clear user-facing error.
     - `file.size <= settings.single_upload_max_bytes`: single-POST `POST .../attachments` (fast path).
     - `file.size > settings.single_upload_max_bytes`: multipart upload session flow.
   - Sequential part execution:
     - At most **1 active multipart file** at a time (and 1 part in flight at a time per file) to keep browser and server memory at ~5 MiB.
     - Slice each part lazily via `file.slice(start, end)` — never load the whole `File` into an `ArrayBuffer`.
     - Call `ensureFreshToken()` before each part `PUT` (in addition to `apiFetch`'s automatic `401` single-flight refresh) so >15-minute uploads never expire.
   - Automatic retry & same-tab resume:
     - Transient errors (network `TypeError`, HTTP `408`, `429`, `500`, `502`, `503`, `504`) auto-retry up to **5 times** with exponential backoff (`1s, 2s, 4s, 8s, 16s` with jitter), abortable immediately via `AbortSignal`.
     - Non-retryable errors (`400`, `403`, `413`, blocked file type) fail immediately and clean up the session.
     - When retrying a part after a network drop (or clicking **Resume**), query `GET .../uploads/{upload_id}` first to resync `next_part_number` and `uploaded_bytes` (so a part that actually succeeded on the server is never re-uploaded). If `GET` returns `404` (session expired while paused), automatically restart a new upload session from part 1.
     - If auto-retries are exhausted, transition the item to `paused` / `failed` state while retaining the `File` reference and `upload_id` in component state (do **not** abort the server session), showing **Resume** and **Cancel** buttons.
     - Clicking **Cancel** triggers `AbortController.abort()` and sends best-effort `DELETE .../uploads/{upload_id}` to free S3 parts immediately.
     - On component unmount or ticket change, abort in-flight requests and fire best-effort `DELETE` for active/paused sessions.
3. **UI integration (`TicketDetail.tsx` and `PortalTicketDetail.tsx`)**
   - Render a compact upload progress list (`AttachmentUploadList`) right next to `AttachmentDropzone` showing each active or paused/failed upload: filename, `uploaded / total` (`font-mono tabular-nums`, e.g. `145 MB / 1.0 GB`), percentage, `Progress` bar, **Cancel** button, and (when interrupted) inline error text + **Resume** button.
   - Users can continue viewing the ticket while uploads progress; completed files appear in `AttachmentList` immediately via `onUploaded`.

### 8. OpenAPI, Tests, and Bilingual Manual

- Register all 10 new endpoints and request/response schemas in `crates/kinet-api/src/openapi.rs`, regenerate `crates/kinet-api/openapi.json`, and regenerate `web/src/generated/api/`.
- **Backend tests (`crates/kinet-api/`):**
  - Unit tests for `ResumableSha256` against `sha2::Sha256` across edge sizes and multi-part boundaries.
  - Unit tests for `Config` validation (`ATTACHMENT_MAX_BYTES`, `ATTACHMENT_UPLOAD_CONCURRENCY`).
  - Integration tests (`tests/attachments_test.rs`) covering: operator & portal multipart full lifecycle (create → parts → complete → download matches exact bytes & `sha256` + audit log), idempotent retry of `last_part` and `complete`, out-of-order part `409`, wrong part length `400`, file exceeding `max_bytes` `413`, legacy single-POST rejecting files over `single_upload_max_bytes`, cross-user / cross-workspace RBAC (`404`/`403`), portal ticket closed mid-upload rejected on `complete` with S3 abort, explicit `DELETE` abort, and `run_upload_gc_sweep` cleaning expired sessions.
- **Frontend tests (`web/`):**
  - Unit/component tests for `Progress`, multipart upload state machine (threshold routing, sequential slicing, auto-retry with backoff, `GET` resync on retry, manual **Resume** after retries exhausted, expired-session restart, **Cancel** calling `DELETE`, and progress rendering).
  - Verify `npm run build` + `web/src/ops/__tests__/bundle-isolation.test.ts` pass with zero WASM/PowerSync leaks.
- **Docker / E2E:** Verify against local `adobe/s3mock` via Docker Compose (`docker compose up -d --build` + `node scripts/e2e-verify.mjs` or multipart upload smoke test through Nginx).
- **Manual (`en` & `ja`):** Update `website/docs/` and `website/i18n/ja/docusaurus-plugin-content-docs/current/` pages documenting the 1 GiB default limit, chunked upload with progress/retry/resume/cancel, and new configuration options (`ATTACHMENT_MAX_BYTES`, `ATTACHMENT_UPLOAD_CONCURRENCY`), and verify `cd website && npm run build`.

## Left to the Builder

- Exact module split inside `crates/kinet-api/src/attachments/` (single file vs. submodules like `attachments/mod.rs`, `attachments/multipart.rs`, `attachments/hash.rs`, `attachments/gc.rs`).
- Exact exponential backoff jitter calculation and UI copy/icon selection (using existing `lucide-react` icons and `DESIGN.md` tokens).
- Whether `part_size_bytes` is injectable in backend integration tests (recommended via a test-only helper or configurable internal constant so multi-part tests run in milliseconds without allocating 5 MiB buffers per test case, while enforcing 64-byte alignment!).
