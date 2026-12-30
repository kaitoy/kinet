# Self-Service Sign-Up CAPTCHA Verification Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add optional, fail-closed CAPTCHA verification (Cloudflare Turnstile, hCaptcha, Google Cloud reCAPTCHA Enterprise checkbox & score) to public self-service sign-up with encrypted secret storage, Platform Administration UI, env overrides, OpenAPI/TS bindings, tests, and bilingual docs.

**Architecture:** Mirror `kinet`'s existing `smtp_settings` pattern with a dedicated singleton PostgreSQL table (`captcha_settings`), a `crates/kinet-api/src/captcha/` module (CRUD, `SecretCipher` encryption/rotation, `CAPTCHA_*` env overrides, `CaptchaVerifier` trait + `ReqwestCaptchaVerifier`, and `/api/v1/platform/captcha` routes), fail-closed enforcement in `signup.rs` before throttling/emailing, and a zero-dependency React widget + Platform Administration settings tab in `web/`.

**Tech Stack:** Rust (`Axum 0.8`, `SQLx 0.8`, `reqwest 0.12`, `utoipa 5`, `SecretCipher`), PostgreSQL 17, React 19, TypeScript, Tailwind CSS v4, shadcn/ui, Vitest, Docusaurus.

**Spec:** [2026-12-30-signup-captcha-design.md](../specs/2026-12-30-signup-captcha-design.md)

## Global Constraints

- Zero new Rust (`Cargo.toml`) or npm (`web/package.json`) runtime dependencies; use existing `reqwest` with manual `application/x-www-form-urlencoded` encoding and native DOM `<script>` loaders.
- All documentation, code comments, and commit messages must be written in English (except Japanese manual translations under `website/i18n/ja/`).
- Every public Rust symbol (`///`) and exported TypeScript symbol (`/** ... */`) must carry a documentation comment.
- `/platform/*`, `/portal/*`, and `/auth/*` must never statically import PowerSync or WA-SQLite (verified by `pnpm run build && pnpm test --run` bundle-isolation test).
- `secret_key` is encrypted at rest with `SecretCipher`, strictly write-only in API responses (`secret_key_set: bool`), and never logged or placed in URLs.
- All work happens inside the dedicated worktree `.worktrees/feat-issue-60-signup-captcha` on branch `feat/issue-60-signup-captcha`.

## Review Focus

- **Score-mode missing/wrong action or missing/NaN score:** reCAPTCHA Enterprise responses with `tokenProperties.valid: true` but wrong `action`, omitted `riskAnalysis.score`, or `score < min_score` must fail closed (`422`), never pass. (Covered in Task 2)
- **Active provider switch credential leakage:** Switching from one active provider to another (e.g., `turnstile` → `hcaptcha`) or changing `project_id` on `recaptcha_enterprise` without supplying a new `secret_key` must be rejected (`400`) so a secret for one provider/project is never sent to another. (Covered in Task 1)
- **Fail-closed on undecryptable secret or tampered DB row:** If `captcha_settings` has an active provider whose `secret_key_ciphertext` fails decryption (key mismatch) or whose required columns were nulled out-of-band, `POST /api/v1/auth/signup` must return `503` without sending confirmation emails or leaking decryption details. (Covered in Task 3)
- **Oversized or whitespace-only CAPTCHA token:** Submitting `""`, `"   "`, or a `> 16384`-byte `captcha_token` when CAPTCHA is active must fail locally with `422` without making an upstream HTTP request or consuming rate-limit/throttle slots. (Covered in Task 3)
- **Single-use token reset & invisible score-mode error recovery in UI:** After a failed `/api/v1/auth/signup` response in visible mode, the widget must reset and disable the submit button until re-solved; in invisible score mode, failed `execute()` must display an error and keep the form submittable for retry without getting stuck in `isSubmitting`. (Covered in Task 5)

---

### Task 1: Migration, Error 422, Config Overrides & Captcha Settings Core (`captcha/mod.rs`)

**Files:**
- Create: `crates/kinet-api/migrations/0025_captcha_settings.sql`
- Create: `crates/kinet-api/src/captcha/mod.rs`
- Modify: `crates/kinet-api/src/error.rs`
- Modify: `crates/kinet-api/src/config.rs`
- Modify: `crates/kinet-api/src/lib.rs`
- Test: `crates/kinet-api/tests/captcha_settings_test.rs`

**Interfaces:**
- Consumes: `crate::crypto::SecretCipher`, `crate::notifications::smtp::PatchField`, `crate::error::ApiError`
- Produces:
  - `ApiError::UnprocessableEntity(String)` (HTTP `422`, code `"unprocessable_entity"`)
  - `config::CaptchaEnvOverrides` on `Config.captcha_overrides`
  - `captcha::CAPTCHA_SETTINGS_SINGLETON_ID: Uuid`
  - `captcha::CaptchaProvider` (`None`, `Turnstile`, `Hcaptcha`, `RecaptchaEnterprise`)
  - `captcha::RecaptchaMode` (`Checkbox`, `Score`)
  - `captcha::CaptchaSettingsResponse`, `captcha::UpdateCaptchaSettingsRequest`, `captcha::PublicCaptchaConfig`
  - `captcha::ResolvedCaptchaConfig`, `captcha::CaptchaResolveState` (`Disabled`, `Misconfigured`, `Undecryptable`, `Ready(ResolvedCaptchaConfig)`)
  - `captcha::CaptchaVerifyError` (`Rejected`, `UpstreamError`, `Timeout`), `captcha::CaptchaVerifier` trait
  - `captcha::get_captcha_settings(&PgPool)`, `captcha::get_public_captcha_config(&PgPool)`
  - `captcha::update_captcha_settings(&PgPool, &SecretCipher, UpdateCaptchaSettingsRequest, Option<Uuid>)`
  - `captcha::resolve_captcha_config(&PgPool, &SecretCipher)`
  - `captcha::apply_captcha_env_overrides(&PgPool, &SecretCipher, &CaptchaEnvOverrides)`
  - `captcha::rotate_captcha_secret_key(&PgPool, &SecretCipher)`

- [ ] **Step 1: Add migration `0025_captcha_settings.sql` and `ApiError::UnprocessableEntity` + `CaptchaEnvOverrides`**

Create `crates/kinet-api/migrations/0025_captcha_settings.sql` with singleton row `00000000-0000-0000-0000-000000000001` (`provider`, `site_key`, `secret_key_ciphertext`, `project_id`, `recaptcha_mode`, `min_score`, `updated_by`, `updated_at` with `CHECK` constraints matching the spec).
Add `ApiError::UnprocessableEntity(String)` in `crates/kinet-api/src/error.rs` mapping to `(StatusCode::UNPROCESSABLE_ENTITY, "unprocessable_entity", msg, None, None)`.
Add `CaptchaEnvOverrides` (with redacted `Debug` for `secret_key`) and `pub captcha_overrides: CaptchaEnvOverrides` in `crates/kinet-api/src/config.rs` (including `Config::from_lookup` and `Config::for_test`).

- [ ] **Step 2: Write failing unit & integration tests for CAPTCHA settings, encryption, rotation, provider-switch guard, and env overrides**

In `crates/kinet-api/src/config.rs` unit tests, add test verifying `CAPTCHA_*` parsing and `Debug` redaction of `secret_key`.
Create `crates/kinet-api/tests/captcha_settings_test.rs` asserting:
- Initial singleton row returns `provider = None`, `secret_key_set = false`, `recaptcha_mode = Checkbox`, `min_score = 0.5`.
- Enabling Turnstile/hCaptcha without `site_key` or `secret_key` fails with `ApiError::Validation`; enabling `recaptcha_enterprise` without `project_id` or with invalid `project_id` (e.g., `"my/proj"`, `"a?b"`) or out-of-range/NaN `min_score` fails with `ApiError::Validation`.
- Storing a secret encrypts it (`v1:...`, plaintext absent in DB), omitted or `""` preserves ciphertext, `PatchField::Null` clears it when disabling.
- Switching active provider (`turnstile` → `hcaptcha`) or changing `project_id` while `recaptcha_enterprise` has a stored secret without providing a new `secret_key` fails with `ApiError::Validation` (Review Focus #2).
- `resolve_captcha_config` returns `Disabled`, `Ready(cfg)`, `Undecryptable` (wrong key), and `Misconfigured` (active row with nulled site/secret/project).
- `rotate_captcha_secret_key` re-encrypts fallback-encrypted secret under the primary key.
- `apply_captcha_env_overrides` applies valid `CAPTCHA_*` env vars and ignores invalid ones without modifying the DB.

- [ ] **Step 3: Run tests to verify they fail**

Run: `cargo test --test captcha_settings_test` (in `crates/kinet-api`)
Expected: FAIL (module `captcha` not yet defined)

- [ ] **Step 4: Implement `crates/kinet-api/src/captcha/mod.rs` and export module in `lib.rs`**

Implement all types, validation/merge logic, DB queries, `SecretCipher` encryption/rotation, `apply_captcha_env_overrides`, and `CaptchaVerifier` trait in `crates/kinet-api/src/captcha/mod.rs`. Re-export `PatchField` cleanly (or import from `crate::notifications::smtp::PatchField`). Ensure `Debug` implementations redact `secret_key`.

- [ ] **Step 5: Run unit & integration tests to verify they pass**

Run: `cargo test --lib config` and `cargo test --test captcha_settings_test`
Expected: PASS

- [ ] **Step 6: Commit**

```bash
git add crates/kinet-api/migrations/0025_captcha_settings.sql crates/kinet-api/src/error.rs crates/kinet-api/src/config.rs crates/kinet-api/src/captcha/mod.rs crates/kinet-api/src/lib.rs crates/kinet-api/tests/captcha_settings_test.rs
git commit -m "feat(api): add captcha_settings migration, config overrides, and secret repository"
```

---

### Task 2: Provider HTTP Verification (`captcha/verify.rs`)

**Files:**
- Create: `crates/kinet-api/src/captcha/verify.rs`
- Modify: `crates/kinet-api/src/captcha/mod.rs`

**Interfaces:**
- Consumes: `captcha::{CaptchaProvider, RecaptchaMode, ResolvedCaptchaConfig, CaptchaVerifyError, CaptchaVerifier}`
- Produces: `captcha::verify::ReqwestCaptchaVerifier` implementing `CaptchaVerifier` (with `new()` for production endpoints and `with_endpoints(...)` / `with_timeout(...)` for deterministic mock-server tests)

- [ ] **Step 1: Write failing unit tests in `crates/kinet-api/src/captcha/verify.rs`**

Spin up local `axum` + `tokio::net::TcpListener` mock endpoints in `#[cfg(test)]` verifying:
- **Turnstile:** sends `application/x-www-form-urlencoded` with `secret`, `response`, and `remoteip` (when present); returns `Ok(())` on `{"success": true}`, `Err(Rejected)` on `{"success": false}`, `Err(UpstreamError)` on HTTP 500 or invalid JSON.
- **hCaptcha:** sends `application/x-www-form-urlencoded` with `secret`, `response`, `sitekey`, and `remoteip`; returns `Ok(())` on `{"success": true}`, `Err(Rejected)` on `{"success": false}`, `Err(UpstreamError)` on HTTP 502.
- **reCAPTCHA Enterprise (`checkbox`):** sends `POST /v1/projects/{project_id}/assessments` with `x-goog-api-key` header (asserts API key is NOT in query string!), JSON `event.token`, `event.siteKey`, `event.userIpAddress`; returns `Ok(())` when `tokenProperties.valid == true`, `Err(Rejected)` when `valid == false`.
- **reCAPTCHA Enterprise (`score`):** sends `event.expectedAction == "signup"`; returns `Ok(())` when `valid == true && action == "signup" && score >= min_score`; returns `Err(Rejected)` on wrong action, missing `riskAnalysis.score`, `NaN` score, or `score < min_score` (Review Focus #1).
- **Timeout:** slow mock endpoint exceeding configured timeout returns `Err(CaptchaVerifyError::Timeout)`.
- **Form encoder:** properly percent-encodes special characters (`+`, `&`, `=`, `%`, spaces, UTF-8) without pulling in extra crates.

- [ ] **Step 2: Run unit tests to verify they fail**

Run: `cargo test --lib captcha::verify`
Expected: FAIL (`ReqwestCaptchaVerifier` unimplemented)

- [ ] **Step 3: Implement `ReqwestCaptchaVerifier` in `crates/kinet-api/src/captcha/verify.rs`**

Implement `ReqwestCaptchaVerifier` with default 10s timeout, zero-dependency `encode_form_urlencoded`, Turnstile `siteverify`, hCaptcha `siteverify`, and reCAPTCHA Enterprise `CreateAssessment` (`x-goog-api-key` header only; log provider and status/reason codes at `warn`/`debug` without logging `secret_key` or raw tokens).

- [ ] **Step 4: Run unit tests to verify they pass**

Run: `cargo test --lib captcha::verify`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/captcha/verify.rs crates/kinet-api/src/captcha/mod.rs
git commit -m "feat(api): implement Turnstile, hCaptcha, and reCAPTCHA Enterprise verifier"
```

---

### Task 3: Platform Routes, `AppState` Wiring, `login-options`, and Fail-Closed Sign-Up Enforcement

**Files:**
- Create: `crates/kinet-api/src/captcha/routes.rs`
- Modify: `crates/kinet-api/src/captcha/mod.rs`
- Modify: `crates/kinet-api/src/lib.rs`
- Modify: `crates/kinet-api/src/main.rs`
- Modify: `crates/kinet-api/src/auth/routes.rs`
- Modify: `crates/kinet-api/src/signup.rs`
- Modify: `crates/kinet-api/src/openapi.rs`
- Modify: `crates/kinet-api/tests/common/mod.rs`
- Modify: `crates/kinet-api/tests/signup_test.rs`
- Modify: `crates/kinet-api/tests/tenancy_test.rs`

**Interfaces:**
- Consumes: `captcha::*`, `captcha::verify::ReqwestCaptchaVerifier`
- Produces:
  - `GET /api/v1/platform/captcha` (`platform_get_captcha_settings`) and `PATCH /api/v1/platform/captcha` (`platform_update_captcha_settings`)
  - `AppState.captcha_verifier: Arc<dyn CaptchaVerifier>`
  - `LoginOptionsResponse.captcha: Option<PublicCaptchaConfig>`
  - `SignupRequest.captcha_token: Option<String>`
  - `common::MockCaptchaVerifier` and `common::test_app_with_captcha_verifier(...)`

- [ ] **Step 1: Wire `AppState.captcha_verifier`, `MockCaptchaVerifier`, and write failing integration tests**

Add `captcha_verifier: Arc<dyn CaptchaVerifier>` to `AppState` (and `common/mod.rs` with `MockCaptchaVerifier`).
Add integration tests in `crates/kinet-api/tests/signup_test.rs` and `crates/kinet-api/tests/tenancy_test.rs` asserting:
- `GET/PATCH /api/v1/platform/captcha`: `SuperAdminUser` can read/update/disable all 3 providers; `Admin`, `Operator`, `Requester` get `403`, unauthenticated gets `401` (`tenancy_test.rs`); response never contains plaintext secret.
- `GET /api/v1/auth/login-options`: returns no `captcha` field when disabled; returns `{ provider, site_key, recaptcha_mode? }` when `signup == true` and provider active; omits `captcha` when `signup == false` (disabled, tenant subdomain, SMTP off, or `MAX_TENANTS` reached).
- `POST /api/v1/auth/signup` with CAPTCHA disabled (`none`): works unchanged without `captcha_token`.
- `POST /api/v1/auth/signup` with CAPTCHA enabled:
  - Missing, empty, whitespace-only, or `> 16384`-byte `captcha_token` returns `422` without calling verifier, inserting `pending_signups`, or sending email (Review Focus #4).
  - Rejected token returns `422` and does NOT trigger per-email resend cooldown or consume hourly quota (a subsequent valid token succeeds immediately with `204`).
  - Valid token forwards resolved `RequestClientIp` to verifier and succeeds with `204`.
  - `UpstreamError` returns `502`; `Timeout` returns `503`; undecryptable secret or tampered misconfigured row returns `503` without leaking key/decryption details and without sending mail (Review Focus #3).
  - `/api/v1/auth/login` and `/api/v1/auth/signup/complete` continue working without CAPTCHA tokens.
- Update `crates/kinet-api/src/openapi.rs` test path list for `/api/v1/platform/captcha`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --test signup_test --test tenancy_test` and `cargo test --lib openapi`
Expected: FAIL (routes/enforcement not yet wired)

- [ ] **Step 3: Implement `captcha/routes.rs`, startup hooks in `main.rs`, `login-options` extension, `request_signup` enforcement, and OpenAPI registration**

Implement:
- `crates/kinet-api/src/captcha/routes.rs` with `#[utoipa::path]` on `platform_get_captcha_settings` and `platform_update_captcha_settings` (`tag = "platform"`, `security(("bearer_auth" = []))`, `SuperAdminUser`).
- Merge `captcha::router()` in `lib.rs`.
- Call `rotate_captcha_secret_key` and `apply_captcha_env_overrides` in `main.rs` (`CliCommand::Serve`), and construct `ReqwestCaptchaVerifier::new()`.
- Extend `LoginOptionsResponse` and `login_options` in `src/auth/routes.rs` to attach `captcha` only when `signup == true`.
- Extend `SignupRequest` and `request_signup` in `src/signup.rs` to verify CAPTCHA fail-closed before advisory locks/throttling/email sending.
- Register new paths and schemas in `src/openapi.rs`.

- [ ] **Step 4: Run backend checks and full backend test suite**

Run (in `crates/kinet-api`):
- `cargo fmt --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test`
Expected: All unit & integration tests PASS with zero warnings.

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/
git commit -m "feat(api): add platform captcha endpoints and fail-closed signup verification"
```

---

### Task 4: OpenAPI Export, TypeScript API Bindings & Shared Frontend Types

**Files:**
- Modify: `crates/kinet-api/openapi.json` (generated)
- Modify: `web/src/generated/api/` (generated)
- Modify: `web/src/shared/types.ts`

**Interfaces:**
- Consumes: Updated `ApiDoc` in `crates/kinet-api`
- Produces:
  - Updated `crates/kinet-api/openapi.json` and `web/src/generated/api/*`
  - Exported TS types in `web/src/shared/types.ts`: `CaptchaProvider`, `RecaptchaMode`, `PublicCaptchaConfig`, `CaptchaSettingsResponse`, `UpdateCaptchaSettingsRequest`, plus `captcha?: PublicCaptchaConfig | null` on `LoginOptionsResponse` and `captcha_token?: string` on `SignupRequest`

- [ ] **Step 1: Export OpenAPI spec and regenerate TypeScript bindings**

Run:
- `cargo run --bin export_openapi -- --output openapi.json` (in `crates/kinet-api`)
- `pnpm run generate:api` (in `web`)

- [ ] **Step 2: Update `web/src/shared/types.ts` with documented CAPTCHA domain types**

Add JSDoc-documented types matching the generated OpenAPI schemas and extend `LoginOptionsResponse` and `SignupRequest`.

- [ ] **Step 3: Verify TypeScript compilation and OpenAPI test**

Run:
- `cargo test --test openapi_scalar_test` (in `crates/kinet-api`)
- `pnpm exec tsc --noEmit` (in `web`)
Expected: PASS

- [ ] **Step 4: Commit**

```bash
git add crates/kinet-api/openapi.json web/src/generated/api web/src/shared/types.ts
git commit -m "chore(api): regenerate OpenAPI spec and TypeScript bindings for CAPTCHA"
```

---

### Task 5: Reusable Frontend CAPTCHA Widget & `SignupPage` Integration

**Files:**
- Create: `web/src/auth/CaptchaWidget.tsx`
- Modify: `web/src/auth/SignupPage.tsx`
- Create: `web/src/auth/__tests__/CaptchaWidget.test.tsx`
- Modify: `web/src/auth/__tests__/signup.test.tsx`

**Interfaces:**
- Consumes: `PublicCaptchaConfig`, `SignupRequest`, `LoginOptionsResponse` from `@/shared/types`; `useLoginOptions`
- Produces:
  - `CaptchaWidget` component and `CaptchaWidgetHandle` (`reset(): void`, `execute(): Promise<string>`) in `web/src/auth/CaptchaWidget.tsx`
  - Updated `SignupPage` integrating visible & score CAPTCHA modes

- [ ] **Step 1: Consult `modern-web-guidance` for accessible form validation / third-party widget patterns**

Run `npx -y modern-web-guidance@latest search` for form accessibility/validation if applicable before writing UI code.

- [ ] **Step 2: Write failing tests in `web/src/auth/__tests__/CaptchaWidget.test.tsx` and `web/src/auth/__tests__/signup.test.tsx`**

Test cases:
- `CaptchaWidget.test.tsx`:
  - Renders Turnstile via `window.turnstile.render`, invokes `onTokenChange` on solve/expire/error, calls `window.turnstile.reset` on imperative `reset()`, and calls `window.turnstile.remove` on unmount.
  - Renders hCaptcha via `window.hcaptcha.render`, handles solve/expire/reset/remove.
  - Renders reCAPTCHA Enterprise `checkbox` via `window.grecaptcha.enterprise.ready` + `render`, handles solve/expire/reset.
  - Handles reCAPTCHA Enterprise `score` mode: loads script with `?render=<siteKey>`, returns token via imperative `execute()` calling `grecaptcha.enterprise.execute(siteKey, { action: 'signup' })`.
  - Script load failure invokes `onError` cleanly without hanging.
- `signup.test.tsx`:
  - Visible CAPTCHA (Turnstile): submit button is disabled until solved; submits `captcha_token` once solved; resets widget and disables submit again after a `422` or `502` server error (Review Focus #5).
  - Invisible score CAPTCHA (`recaptcha_enterprise` + `score`): submit button stays enabled once options load; executes widget on submit to fetch a fresh token; if `execute()` rejects, surfaces error alert and clears `isSubmitting` so user can retry (Review Focus #5).
  - Existing tests with `captcha` omitted continue passing unchanged.

- [ ] **Step 3: Run frontend tests to verify they fail**

Run (in `web`): `pnpm test --run src/auth/__tests__/CaptchaWidget.test.tsx src/auth/__tests__/signup.test.tsx`
Expected: FAIL

- [ ] **Step 4: Implement `web/src/auth/CaptchaWidget.tsx` and integrate into `web/src/auth/SignupPage.tsx`**

Implement zero-dependency script loader (deduplicated `<script>` injection, `async defer`, theme detection from `document.documentElement.dataset.theme`), visible widget render/reset/cleanup, and score-mode `execute()`.
Update `SignupPage.tsx` so:
- Visible mode disables **Sign Up** until `captchaToken !== null`, sends `captcha_token`, and resets widget + clears token on submit failure.
- Score mode calls `captchaRef.current.execute()` inside `handleSubmit` before `POST /api/v1/auth/signup`.
- No PowerSync or WA-SQLite imports anywhere in `web/src/auth/`.

- [ ] **Step 5: Run frontend tests to verify they pass**

Run (in `web`): `pnpm test --run src/auth/__tests__/`
Expected: PASS

- [ ] **Step 6: Commit**

```bash
git add web/src/auth/CaptchaWidget.tsx web/src/auth/SignupPage.tsx web/src/auth/__tests__/CaptchaWidget.test.tsx web/src/auth/__tests__/signup.test.tsx
git commit -m "feat(web): add reusable CAPTCHA widget and integrate into SignupPage"
```

---

### Task 6: Platform Administration CAPTCHA Settings UI

**Files:**
- Create: `web/src/platform/captchaSettingsApi.ts`
- Create: `web/src/platform/CaptchaSettingsView.tsx`
- Modify: `web/src/platform/PlatformApp.tsx`
- Create: `web/src/platform/__tests__/CaptchaSettingsView.test.tsx`
- Modify: `web/src/platform/__tests__/platform.test.tsx`

**Interfaces:**
- Consumes: `CaptchaSettingsResponse`, `UpdateCaptchaSettingsRequest`, `CaptchaProvider`, `RecaptchaMode` from `@/shared/types`; `apiFetch` from `@/shared/api`
- Produces:
  - `getPlatformCaptchaSettings`, `updatePlatformCaptchaSettings` in `web/src/platform/captchaSettingsApi.ts`
  - `CaptchaSettingsView` in `web/src/platform/CaptchaSettingsView.tsx`
  - `/platform/captcha` route and `Sign-up CAPTCHA` nav link in `PlatformApp.tsx`

- [ ] **Step 1: Write failing component tests in `web/src/platform/__tests__/CaptchaSettingsView.test.tsx`**

Test cases:
- Loads current settings via `GET /api/v1/platform/captcha`, displays `Disabled (None)` state cleanly with provider fields hidden.
- Selecting `Cloudflare Turnstile` or `hCaptcha` reveals Site Key and Secret Key inputs (showing `Saved` placeholder + `Clear saved secret key` checkbox when `secret_key_set` is `true`).
- Selecting `Google Cloud reCAPTCHA Enterprise` also reveals `Project ID`, `Verification Mode` (`checkbox` / `score`), and (when `score`) `Minimum Score` (`0.0`–`1.0`).
- Switching from an active provider to another active provider (or changing `Project ID`) while `secret_key_set` is `true` shows a warning that a new secret key must be entered.
- Saving sends `PATCH /api/v1/platform/captcha` omitting `secret_key` when blank (preserving stored secret), sending `secret_key: null` when clear checkbox is checked, or sending new `secret_key` when entered; validates `min_score` client-side and surfaces server errors.
- `PlatformApp` renders `Sign-up CAPTCHA` tab and navigates to `/platform/captcha`.

- [ ] **Step 2: Run tests to verify they fail**

Run (in `web`): `pnpm test --run src/platform/__tests__/CaptchaSettingsView.test.tsx src/platform/__tests__/platform.test.tsx`
Expected: FAIL

- [ ] **Step 3: Implement `captchaSettingsApi.ts`, `CaptchaSettingsView.tsx`, and wire into `PlatformApp.tsx`**

Mirror `SmtpSettingsView.tsx` structure using shared `web/src/components/ui/*` and `WorkspaceViewHeader` tokens. Keep `/platform/*` strictly REST-only (zero PowerSync/WASM imports).

- [ ] **Step 4: Build frontend and run full frontend test suite (including bundle isolation)**

Run (in `web`):
- `pnpm run build`
- `pnpm test --run`
Expected: Build succeeds and all Vitest tests (including `bundle-isolation.test.ts`) PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/platform/
git commit -m "feat(web): add CAPTCHA configuration view in Platform Administration"
```

---

### Task 7: Compose Environment Pass-Through & Bilingual Manual Documentation

**Files:**
- Modify: `docker-compose.yml`
- Modify: `infra/aws/docker-compose.yml`
- Modify: `infra/aws/demo.env.example`
- Modify: `website/docs/guides/platform-administration.md`
- Modify: `website/docs/operations/configuration.md`
- Modify: `website/docs/getting-started/initial-setup.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/platform-administration.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/operations/configuration.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/getting-started/initial-setup.md`

**Interfaces:**
- Consumes: Final `CAPTCHA_*` env var names, UI labels (`Sign-up CAPTCHA`), and provider setup behaviors from Tasks 1–6
- Produces: Compose env pass-through and bilingual EN/JA Docusaurus documentation with matching `{#anchor}` slugs

- [ ] **Step 1: Add `CAPTCHA_*` pass-through to `docker-compose.yml`, `infra/aws/docker-compose.yml`, and `infra/aws/demo.env.example`**

Pass `CAPTCHA_PROVIDER`, `CAPTCHA_SITE_KEY`, `CAPTCHA_SECRET_KEY`, `CAPTCHA_PROJECT_ID`, `CAPTCHA_RECAPTCHA_MODE`, `CAPTCHA_MIN_SCORE` to `kinet-api` in `docker-compose.yml` and `infra/aws/docker-compose.yml` (keeping secrets handled consistently and empty by default).

- [ ] **Step 2: Update English & Japanese manuals in lockstep**

Document:
- **Platform Administration** (`#sign-up-captcha` anchor in both EN and JA): configuring Turnstile, hCaptcha, and reCAPTCHA Enterprise (`checkbox` and `score` modes), write-only secret handling, provider-switch re-entry, and fail-closed behavior.
- **Configuration reference** (`#sign-up-captcha` anchor in both EN and JA): all six `CAPTCHA_*` environment variables, defaults, allowed values, startup override precedence, and `SECRET_ENCRYPTION_KEY` encryption/rotation.
- **Initial setup** (`#sign-up` section in both EN and JA): cross-link to optional CAPTCHA protection for public sign-up.

- [ ] **Step 3: Build bilingual Docusaurus site and run full repo verification**

Run:
- `pnpm run build` (in `website`)
- `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` (in `crates/kinet-api`)
- `pnpm run build && pnpm test --run` (in `web`)
Expected: All builds, linters, and tests PASS cleanly.

- [ ] **Step 4: Commit**

```bash
git add docker-compose.yml infra/aws/docker-compose.yml infra/aws/demo.env.example website/
git commit -m "docs: add sign-up CAPTCHA configuration to Compose and EN/JA manuals"
```
