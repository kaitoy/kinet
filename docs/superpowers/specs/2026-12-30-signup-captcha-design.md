# Self-Service Sign-Up CAPTCHA Verification Design

**Issue:** [#60 — Add CAPTCHA verification to self-service sign-up](https://github.com/kaitoy/kinet/issues/60)  
**Date:** 2026-12-30  
**Status:** Approved

## Intent & Why

Public self-service sign-up (`POST /api/v1/auth/signup` and `/signup`) triggers outbound confirmation emails, inserts rows into `pending_signups`, and ultimately consumes deployment tenant capacity (`MAX_TENANTS`). Without bot verification, automated scripts can exhaust hourly email quotas, pollute `pending_signups`, and lock out real users.

This design adds optional, fail-closed CAPTCHA verification scoped strictly to `POST /api/v1/auth/signup` and `/signup`, supporting Cloudflare Turnstile, hCaptcha, and Google Cloud reCAPTCHA Enterprise (`checkbox` and `score` modes).

## Goals

- Keep CAPTCHA **opt-in** (`provider = "none"` by default) so existing deployments, sign-up flows, and E2E tests continue working unchanged until a super admin enables a provider.
- Support three hosted providers via direct `reqwest` server-side verification with zero new Rust or npm runtime dependencies:
  1. **Cloudflare Turnstile** (`https://challenges.cloudflare.com/turnstile/v0/siteverify`)
  2. **hCaptcha** (`https://api.hcaptcha.com/siteverify`)
  3. **Google Cloud reCAPTCHA Enterprise** (`https://recaptchaenterprise.googleapis.com/v1/projects/{project_id}/assessments`, authenticated via `x-goog-api-key` header — never in URLs or logs), supporting both `checkbox` and `score` modes with a configurable `min_score` threshold.
- Enforce **fail-closed** verification on `POST /api/v1/auth/signup` before acquiring rate-limit locks, applying per-email throttling, writing `pending_signups`, or sending confirmation emails.
- Encrypt `secret_key` at rest using `SecretCipher` (`AES-256-GCM`) with fallback-key rotation (`SECRET_ENCRYPTION_KEY_FALLBACKS`) on startup, and keep it strictly **write-only** in API responses and logs.
- Support startup environment variable overrides (`CAPTCHA_*`) mirroring `SMTP_*`, plus Super Admin management via `/api/v1/platform/captcha` and a Platform Administration UI tab (`/platform/captcha`).
- Expose non-secret public CAPTCHA config in `GET /api/v1/auth/login-options` only when `signup` is `true` and a provider is active.
- Maintain strict frontend bundle isolation: `/platform/*`, `/portal/*`, and `/auth/*` must never statically import PowerSync or WA-SQLite.
- Regenerate OpenAPI (`crates/kinet-api/openapi.json`) and TypeScript API bindings (`web/src/generated/api/`), and update both English and Japanese manuals.

## Non-Goals & Anti-Goals

- **Non-goals:** Adding CAPTCHA to `/login`, `/signup/complete` (already protected by single-use confirmation tokens), or authenticated endpoints; introducing self-hosted/offline CAPTCHA puzzles; introducing a new global Content-Security-Policy header in Nginx (no CSP header exists in `infra/nginx/default.conf`, `web/index.html`, or `infra/aws/template.yaml` today).
- **Anti-goals:** Silently falling open on upstream errors, timeouts, or secret-decryption failures; returning or logging raw secret keys or raw decryption diagnostics; leaking active CAPTCHA settings when sign-up is disabled; introducing external npm widget packages or Rust SDK crates.

## Constraints

- **Zero new runtime dependencies:** Reuse `reqwest` (already in `crates/kinet-api/Cargo.toml`) on the backend and native DOM script loaders in `web/src/auth/`.
- **Tenant & role isolation:** Platform CAPTCHA endpoints require `SuperAdminUser`; tenant admins, operators, requesters, and unauthenticated callers receive `401`/`403`.
- **Bundle isolation:** Verified by `web/src/ops/__tests__/bundle-isolation.test.ts` after `pnpm run build`.
- **Documentation & contracts:** All public Rust/TypeScript symbols carry doc comments (`///` / `/** ... */`), OpenAPI and generated TS bindings stay in sync, and English + Japanese manuals stay in sync with matching `{#anchor}` slugs.

## Approaches Considered

1. **Dedicated singleton table `captcha_settings` + `crates/kinet-api/src/captcha/` module (Selected)**
   - Mirrors `smtp_settings` (`0015_email_notifications.sql` and `crates/kinet-api/src/notifications/smtp.rs`): typed PostgreSQL columns with `CHECK` constraints, fixed singleton UUID (`00000000-0000-0000-0000-000000000001`), `SecretCipher` encryption + startup rotation, `PatchField<T>` three-state PATCH semantics, and a `CaptchaVerifier` trait injected into `AppState` for deterministic testing.
   - *Trade-off:* Adds one migration and one focused module directory; maximally consistent with existing `kinet` patterns.
2. **Reuse `smtp_settings` table for CAPTCHA columns**
   - *Rejected:* Mixes unrelated domains (mail transport vs. sign-up bot protection) and couples their update transactions and API lifecycles.
3. **Generic key-value `platform_settings` table**
   - *Rejected:* Loses PostgreSQL column types, `CHECK` constraints on enums/score bounds, and clean `sqlx::FromRow` mapping for no immediate benefit.

## Architecture & Design Decisions

### Database (`0025_captcha_settings.sql`)

Create singleton table `captcha_settings`:
- `id UUID PRIMARY KEY CHECK (id = '00000000-0000-0000-0000-000000000001')`
- `provider TEXT NOT NULL DEFAULT 'none' CHECK (provider IN ('none', 'turnstile', 'hcaptcha', 'recaptcha_enterprise'))`
- `site_key TEXT`
- `secret_key_ciphertext TEXT`
- `project_id TEXT`
- `recaptcha_mode TEXT NOT NULL DEFAULT 'checkbox' CHECK (recaptcha_mode IN ('checkbox', 'score'))`
- `min_score DOUBLE PRECISION NOT NULL DEFAULT 0.5 CHECK (min_score >= 0.0 AND min_score <= 1.0)`
- `updated_by UUID REFERENCES users(id) ON DELETE SET NULL`
- `updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()`
- Seed singleton row with `ON CONFLICT (id) DO NOTHING`.

### Backend (`crates/kinet-api`)

- **Error handling (`src/error.rs`):** Add `ApiError::UnprocessableEntity(String)` returning HTTP `422` with code `"unprocessable_entity"`.
- **Configuration (`src/config.rs`):** Add `CaptchaEnvOverrides` (`provider`, `site_key`, `secret_key` [redacted in `Debug`], `project_id`, `recaptcha_mode`, `min_score`) populated from `CAPTCHA_PROVIDER`, `CAPTCHA_SITE_KEY`, `CAPTCHA_SECRET_KEY`, `CAPTCHA_PROJECT_ID`, `CAPTCHA_RECAPTCHA_MODE`, `CAPTCHA_MIN_SCORE`.
- **Startup hooks (`src/main.rs`):** Call `rotate_captcha_secret_key(&pool, &cipher)` and `apply_captcha_env_overrides(&pool, &cipher, &config.captcha_overrides)` right alongside the SMTP hooks, and inject `Arc<dyn CaptchaVerifier>` (`ReqwestCaptchaVerifier`) into `AppState`.
- **Platform API (`src/captcha/routes.rs`):**
  - `GET /api/v1/platform/captcha` (`SuperAdminUser`) → `CaptchaSettingsResponse` (`provider`, `site_key`, `secret_key_set`, `project_id`, `recaptcha_mode`, `min_score`, `updated_at`).
  - `PATCH /api/v1/platform/captcha` (`SuperAdminUser`) → partial update via `PatchField<T>` (omitted or `""` preserves secret; `null` clears secret; non-empty encrypts and replaces).
  - Validation rules:
    - When `provider != none`: `site_key` and a stored or supplied `secret_key` are required.
    - When `provider == recaptcha_enterprise`: `project_id` is required and restricted to `[A-Za-z0-9_-]{1,256}` (preventing URL path/query injection).
    - `min_score` must be finite and within `0.0..=1.0`.
    - Switching between two active providers (`prev != none && next != none && prev != next`) or changing `project_id` while `recaptcha_enterprise` retains a stored secret requires re-entering or clearing `secret_key` (preventing cross-provider credential forwarding).
- **Provider Verification (`src/captcha/verify.rs`):**
  - `CaptchaVerifier` trait with `verify(&self, config: &ResolvedCaptchaConfig, token: &str, client_ip: Option<&str>) -> BoxFuture<'_, Result<(), CaptchaVerifyError>>`.
  - Timeout: 10 seconds per upstream HTTP request.
  - Turnstile & hCaptcha: `POST` `application/x-www-form-urlencoded` with `secret`, `response`, optional `remoteip` (and `sitekey` for hCaptcha); require HTTP 2xx and JSON `success == true`.
  - reCAPTCHA Enterprise: `POST` JSON to `/v1/projects/{project_id}/assessments` with `x-goog-api-key` header and `event: { token, siteKey, expectedAction?, userIpAddress? }`:
    - `checkbox` mode: require `tokenProperties.valid == true`.
    - `score` mode: send `expectedAction: "signup"`, require `tokenProperties.valid == true`, `tokenProperties.action == "signup"`, and finite `riskAnalysis.score >= min_score`.
  - Error mapping: invalid/missing/oversized (`> 16384` bytes) token or rejected assessment → `422 Unprocessable Entity`; non-2xx or malformed upstream response → `502 Bad Gateway`; timeout, transport failure, misconfigured active row, or undecryptable secret → `503 Service Unavailable`.
- **Login Options & Sign-Up (`src/auth/routes.rs`, `src/signup.rs`):**
  - `LoginOptionsResponse` adds `captcha: Option<PublicCaptchaConfig>` (`{ provider, site_key, recaptcha_mode? }`), omitted unless `signup == true` and an active provider has a non-empty `site_key`.
  - `SignupRequest` adds `#[serde(default)] pub captcha_token: Option<String>`.
  - `request_signup` verifies CAPTCHA fail-closed after `is_offered_at`, `mail_setup`, input validation, and `tenant_limit_reached`, and strictly **before** advisory locks, global/IP/email rate limits, `pending_signups` writes, or SMTP sends.

### Frontend (`web/`)

- **CAPTCHA Widget (`web/src/auth/CaptchaWidget.tsx`):**
  - Singleton script loader per provider URL (deduplicating `<script>` tags and handling already-loaded globals).
  - Visible modes (`turnstile`, `hcaptcha`, `recaptcha_enterprise` with `checkbox`): renders the provider widget inside a ref container, tracks `widgetId`, exposes `reset()` via imperative handle, and calls `onTokenChange(token | null)` on solve/expire/error.
  - Score mode (`recaptcha_enterprise` with `score`): loads `enterprise.js?render=<siteKey>` and exposes `execute(): Promise<string>` via imperative handle (`grecaptcha.enterprise.execute(siteKey, { action: 'signup' })`) invoked on submit.
  - Synchronizes widget theme (`light` / `dark`) with `document.documentElement.dataset.theme`.
- **Sign-Up Page (`web/src/auth/SignupPage.tsx`):**
  - Renders `CaptchaWidget` when `loginOptions?.captcha` is present.
  - Visible modes: disables submit until a token is solved; sends `captcha_token` on submit; resets widget and clears token on any submission failure (tokens are single-use).
  - Score mode: enables submit when form inputs are ready; executes reCAPTCHA Enterprise on submit to obtain a fresh token before posting to `/api/v1/auth/signup`.
- **Platform Administration (`web/src/platform/`):**
  - New route `/platform/captcha` and nav item `Sign-up CAPTCHA` in `PlatformApp.tsx`.
  - `captchaSettingsApi.ts` + `CaptchaSettingsView.tsx` mirroring `SmtpSettingsView.tsx` (provider select, conditional site key / secret key / clear checkbox / project ID / mode / min score fields, provider-switch secret re-entry warning, save feedback).

### Infrastructure, Contracts & Documentation

- Pass `CAPTCHA_PROVIDER`, `CAPTCHA_SITE_KEY`, `CAPTCHA_SECRET_KEY`, `CAPTCHA_PROJECT_ID`, `CAPTCHA_RECAPTCHA_MODE`, `CAPTCHA_MIN_SCORE` in `docker-compose.yml` and `infra/aws/docker-compose.yml` (and document in `infra/aws/demo.env.example`).
- No Nginx CSP changes needed (Nginx has no CSP header blocking third-party scripts).
- Regenerate `crates/kinet-api/openapi.json` and `web/src/generated/api/`.
- Update English (`website/docs/guides/platform-administration.md`, `website/docs/operations/configuration.md`, `website/docs/getting-started/initial-setup.md`) and Japanese (`website/i18n/ja/docusaurus-plugin-content-docs/current/...`) manuals with matching `{#anchor}` headings.
