# API Response Envelope (`{ meta, data, error }`) for All Endpoints

**Date:** 2026-12-20

## Intent

`2026-12-19-ticket-audit-history-design.md` introduced the `a2flow`-style `{ meta, data, error }`
envelope for three endpoints only, leaving every other `kinet-api` route on raw JSON bodies with a
legacy `{ error, message, conflicts? }` error shape. This change moves every JSON API endpoint to
the envelope so clients parse one shape everywhere.

## Wire contract

```jsonc
// 2xx
{ "meta": { "request_id": "…", "received_at": "…", "responded_at": "…" }, "data": <payload>, "error": null }
// 4xx / 5xx
{ "meta": { … }, "data": null, "error": { "code": "conflict", "message": "Conflict", "details": { "conflicts": [ … ] } } }
```

- `meta.request_id` matches the `X-Request-Id` response header (echoed from the request when valid,
  otherwise a fresh UUIDv4).
- `error.code` keeps the existing snake_case codes (`validation_error`, `not_found`, `conflict`, …).
- Field-level optimistic-locking collisions moved from top-level `conflicts` to
  `error.details.conflicts`.

### Not enveloped

- `/.well-known/jwks.json`: RFC 7517 format, consumed by PowerSync.
- `/healthz`, `/readyz`, `/openapi.json`, `/api-doc*`.
- Binary attachment downloads (`application/octet-stream` streams).
- `204 No Content` responses (logout, deletes, password reset).
- Axum's built-in extractor rejections (for example malformed JSON bodies) still return plain text.

## Backend design (`crates/kinet-api`)

- `response::request_context_middleware` also scopes the `RequestContext` in a `tokio::task_local!`,
  so `response::current_meta()` can build `meta` anywhere in the request without extractors.
- `ApiOk<T>` wraps a successful payload (HTTP 200; combine with a status tuple such as
  `(StatusCode::CREATED, ApiOk(x))` for other codes).
- `ApiError`'s `IntoResponse` emits `error::ErrorResponse`, so every error path, including auth
  extractors, uses the envelope.
- OpenAPI: 2xx bodies are `ApiResponse<T>` (generated as `ApiResponse_<T>` schemas); error bodies are
  `ErrorResponse`. The per-endpoint wrapper structs and `ConflictErrorResponse` were removed.

## Frontend design (`web/`)

- `apiFetch` returns the envelope's `data`, so call sites keep their payload types.
- `parseErrorEnvelope` (exported from `shared/api.ts`) reads only `error.{code,message,details}`;
  the PowerSync connector reuses it.
- Test fetch mocks build envelopes through `src/test-utils/apiResponse.ts` (`jsonResponse`).

## Verification

- Integration tests read bodies through `tests/common::read_response_json`, which asserts the
  envelope invariants on every response and returns `data` (2xx) or `error` (otherwise);
  `read_raw_json` covers non-enveloped endpoints and explicit envelope assertions.
- `scripts/e2e-verify.mjs` `requestJson` asserts the envelope for every JSON `/api/` response and
  unwraps it the same way.
