# TOTP Multi-Factor Authentication (MFA) with Tenant Enforcement Design

**Issue:** [#58 — Add TOTP multi-factor authentication (MFA) with tenant enforcement](https://github.com/kaitoy/kinet/issues/58)  
**Date:** 2026-12-31  
**Status:** Approved

## Intent & Why

Password-only sign-in leaves operator, administrator, requester, and super-admin accounts exposed to credential stuffing, phishing, and password reuse. Organizations running multi-tenant `kinet` workspaces also need the ability to enforce MFA across every member of a tenant rather than relying solely on voluntary opt-in.

This design adds RFC 6238 TOTP-based multi-factor authentication for password sign-in (compatible with Google Authenticator, Microsoft Authenticator, FreeOTP, and other standard authenticator apps), optional 30-day trusted-device persistence, self-service MFA management on the shared Profile view, tenant-admin enrollment visibility and lost-device recovery, and tenant-level MFA enforcement controllable by both tenant admins and super admins.

## Goals

- Support standard 6-digit, 30-second SHA-1 TOTP enrollment and verification during password sign-in (`POST /api/v1/auth/login` + `POST /api/v1/auth/login/totp`).
- Encrypt TOTP secrets at rest with `SecretCipher` (`AES-256-GCM`), support fallback-key rotation on startup, and never expose stored TOTP secrets in API responses, logs, or PowerSync replication.
- Prevent TOTP code replay using `users.totp_last_step`.
- Support optional 30-day **Remember this device** HttpOnly encrypted cookies scoped to a single user, automatically invalidated when the user's password is changed/reset, when MFA is disabled, or when a new authenticator app is enrolled/reset.
- Integrate TOTP failures into PostgreSQL-backed progressive login lockout (`rate_limit.rs`), ensuring a valid password does not clear the account failure counter until the TOTP step succeeds.
- Let users enable or disable MFA from `ProfileView` (across `/ops`, `/portal`, and `/platform`) with current-password confirmation, blocking self-disable when their tenant enforces MFA (while keeping super admins independent of tenant enforcement).
- Let tenant admins view `2FA` enrollment status, toggle per-user MFA, and reset lost authenticator apps in `Administration -> Users`.
- Let tenant admins toggle **Require multi-factor authentication** in a dedicated `Administration -> Security` view, and let super admins toggle the same setting on Platform Administration's tenant detail page.
- Preserve existing non-MFA sign-in behavior, strict tenant isolation (`tenancy_test.rs`), read-only super-admin tenant browsing, and zero-WASM bundle isolation for `/auth/*`, `/portal/*`, and `/platform/*`.
- Regenerate `crates/kinet-api/openapi.json` and `web/src/generated/api/`, and update English and Japanese manuals.

## Non-Goals & Anti-Goals

- **Non-goals:** SMS/email OTP, WebAuthn/passkeys, single-use recovery backup codes (admin reset covers lost-device recovery), per-device session listing/revocation UI, or requiring TOTP during super-admin impersonation (`POST /api/v1/auth/impersonate`) or self-service tenant sign-up completion (`POST /api/v1/auth/signup/complete`).
- **Anti-goals:** Returning stored `totp_secret` in any endpoint or syncing it through PowerSync; resetting login failure counters before TOTP verification succeeds; prompting inactive users or inactive-tenant users for TOTP before rejecting them with `403`; allowing self-service MFA mutations during impersonation; importing PowerSync or WA-SQLite into `/auth/*`, `/portal/*`, `/platform/*`, or `web/src/shared/`.

## Constraints

- **Tenant isolation:** Every tenant-scoped endpoint filters by the caller's `tenant_id` (`AdminUser`) and returns `404 Not Found` for IDs outside the tenant. Super admins browsing a tenant remain strictly read-only (`AdminUser` allows `GET` and rejects mutations with `403`, and UI controls are hidden via `EditOnly` / `useReadOnly()`).
- **Backward compatibility:** Non-MFA logins and remembered-device logins continue returning `AuthTokenResponse` directly from `POST /api/v1/auth/login` so existing clients, tests, and E2E scripts keep working unchanged.
- **Bundle isolation:** `web/src/ops/__tests__/bundle-isolation.test.ts` must continue passing after `pnpm run build`. Any QR rendering library added to `web/` must be pure JS with zero WASM.
- **Contracts & documentation:** Public Rust/TS symbols require doc comments (`///` / `/** ... */`), OpenAPI and generated TS bindings must be regenerated, and `website/docs/` + `website/i18n/ja/` must be updated in lockstep with matching `{#anchor}` slugs.

## Approaches Considered

1. **Stateless AES-256-GCM encrypted cookies (`SecretCipher`) + per-user `totp_device_epoch` invalidation counter (Selected)**
   - Challenge cookie (`kinet_totp_challenge`, 5-minute TTL) and remembered-device cookie (`kinet_totp_device`, 30-day TTL) are encrypted with `SecretCipher` (`v1:...`). Invalidating remembered devices atomically increments `users.totp_device_epoch` inside the existing DB transaction (password change/reset, MFA disable, authenticator reset, or new enrollment).
   - *Trade-off:* Zero new database tables or background cleanup schedulers, seamless compatibility with `SECRET_ENCRYPTION_KEY_FALLBACKS` key rotation, and clean parity with `a2flow`. Cannot revoke a single remembered browser individually (not required by Issue #58).
2. **Database-backed `totp_challenges` and `trusted_devices` tables**
   - *Rejected:* Adds two new tables, indexes, and expiration cleanup jobs for per-device revocation features outside the scope of Issue #58.

**Admin UI placement for tenant MFA enforcement:** Selected a dedicated **Security** item under `Administration` (`SEC` in `TicketSidebar.tsx`, backed by `GET/PATCH /api/v1/tenant/settings`) rather than embedding a policy banner inside `Administration -> Users`, giving tenant-wide security settings a clean home separate from per-user account rows.

## Architecture & Design Decisions

### Database Migration (`0028_totp_mfa.sql`)

Extend `users`:
- `totp_enabled BOOLEAN NOT NULL DEFAULT FALSE`
- `totp_secret TEXT` (nullable AES-256-GCM ciphertext; never exposed over API or PowerSync)
- `totp_last_step BIGINT` (nullable; last accepted 30-second TOTP time step)
- `totp_device_epoch BIGINT NOT NULL DEFAULT 0` (incremented to invalidate all remembered devices for the user)
- Constraint: `CHECK (totp_secret IS NULL OR totp_enabled = TRUE)` so a user never holds a dangling secret while MFA is disabled.

Extend `tenants`:
- `require_mfa BOOLEAN NOT NULL DEFAULT FALSE`

`infra/powersync/sync-rules.yaml` is intentionally **not** modified; MFA fields stay server-side and are served via REST endpoints only.

### TOTP Cryptography & Key Rotation (`crates/kinet-api/src/auth/totp.rs`)

- **Algorithm:** RFC 6238 TOTP using HMAC-SHA1, 6 digits, 30-second period (`PERIOD_SECS = 30`), clock-skew tolerance `±1` step (`current_step - 1`, `current_step`, `current_step + 1`).
- **Secret generation:** 20 random bytes (160 bits) from `OsRng`, encoded as uppercase unpadded RFC 4648 Base32 (32 characters).
- **Code validation & replay protection:**
  - Strip ASCII whitespace; reject anything that is not exactly 6 ASCII digits (`0..=9`) with `400 Bad Request`.
  - Compare generated 6-digit codes in constant time across the `±1` step window.
  - Reject any matched step `<= totp_last_step` (replay protection). On success, persist `totp_last_step = matched_step`.
- **`otpauth://` URI:**
  - Format: `otpauth://totp/{percent_encoded_label}?secret={BASE32}&issuer=kinet&algorithm=SHA1&digits=6&period=30`
  - Label: `kinet:{tenant_slug}/{email}` for tenant users (distinguishing accounts sharing an email across tenants), or `kinet:{email}` for super admins.
- **Startup key rotation (`crates/kinet-api/src/main.rs`):**
  - Add `rotate_totp_secrets(&pool, &cipher)` invoked at `kinet-api serve` startup alongside SMTP and CAPTCHA rotation. When `cipher.has_fallbacks()` is true, iterate rows where `totp_secret IS NOT NULL` and re-encrypt any ciphertext decrypted via a fallback key under the primary key.

### Encrypted Auth Cookies

Both cookies use `HttpOnly; SameSite=Lax; Path=/api/v1/auth` and add `; Secure` when `config.cookie_secure` is `true`:

1. **`kinet_totp_challenge` (Max-Age: `300` seconds)**
   - Encrypted JSON payload: `{ user_id, tenant_slug, email, mode: "enroll" | "verify", pending_secret: Option<String>, expected_password_hash: String, exp: i64 }`.
   - `expected_password_hash` ensures a challenge cannot be completed if the user's password was changed or reset after step 1.
   - Cleared (`Max-Age=0`) on successful TOTP completion, on subsequent non-MFA login, on logout, or when expired/invalidated.
2. **`kinet_totp_device` (Max-Age: `2_592_000` seconds / 30 days)**
   - Encrypted JSON payload: `{ user_id, device_epoch: i64, exp: i64 }`.
   - Accepted during `POST /api/v1/auth/login` only when decryption succeeds, `exp > now`, `payload.user_id == user.id`, `payload.device_epoch == user.totp_device_epoch`, and `user.totp_secret.is_some()` (unenrolled users can never skip enrollment).
   - **Not** cleared on `POST /api/v1/auth/logout` (trusted browser remains remembered across sign-out/sign-in for 30 days).
   - Invalidated server-side (`totp_device_epoch = totp_device_epoch + 1`) atomically on:
     - Self-service password change (`POST /api/v1/auth/me/password`)
     - Admin password reset (`POST /api/v1/users/{id}/reset-password`)
     - CLI seed update (`seed_user_with_role` updating an existing user — also clears `totp_secret` and `totp_last_step` so `kinet-api seed-super-admin` doubles as the lost-authenticator recovery path for super admins, preserving `totp_enabled` so they re-enroll at next sign-in)
     - Self-service MFA disable (`PATCH /api/v1/auth/me/totp` with `enabled: false`, which also sends a clearing cookie)
     - Admin MFA disable (`PATCH /api/v1/users/{id}` with `totp_enabled: false`) or reset (`POST /api/v1/users/{id}/reset-totp`)
     - New authenticator enrollment completion (`POST /api/v1/auth/login/totp` in `mode == "enroll"`).

### Two-Step Sign-In & Rate-Limit Integration (`crates/kinet-api/src/auth/routes.rs`)

- **`POST /api/v1/auth/login`**:
  - Response schema `LoginResponse` is an untagged union (`#[serde(untagged)]`) of `AuthTokenResponse` and `TotpChallengeResponse`:
    ```json
    {
      "totp_required": true,
      "mode": "enroll",
      "otpauth_uri": "otpauth://totp/...",
      "secret": "BASE32...",
      "expires_in": 300
    }
    ```
    (`otpauth_uri` and `secret` are omitted in `"verify"` mode.)
  - Flow after rate-limit check (`check_login_allowed`) and Argon2id password verification (`verify_password_counting_failures`):
    1. If the user or their tenant is inactive -> return `403 Forbidden` immediately (no TOTP challenge).
    2. Compute `mfa_required = user.totp_enabled || tenant_require_mfa` (for super admins, `tenant_require_mfa` is always `false`).
    3. If `mfa_required` and no valid `kinet_totp_device` cookie matches:
       - Do **not** clear account login failures.
       - If `user.totp_secret.is_some()` -> return `TotpChallengeResponse { mode: "verify", ... }` with `kinet_totp_challenge` cookie.
       - Else -> generate fresh secret, return `TotpChallengeResponse { mode: "enroll", otpauth_uri, secret, ... }` with `kinet_totp_challenge` cookie (secret is NOT written to DB yet).
    4. Otherwise -> clear account login failures, call `open_session`, clear any stale `kinet_totp_challenge` cookie, and return `AuthTokenResponse` + `kinet_refresh` cookie.
- **`POST /api/v1/auth/login/totp`**:
  - Request body: `VerifyLoginTotpRequest { code: String, #[serde(default)] remember_device: bool }`.
  - Distinct `401 Unauthorized` error codes (via a new `ApiError::UnauthorizedCode { code, message }` variant) so the login UI knows whether to stay on the code prompt or return to step 1:
    - `code: "totp_challenge_expired"` — challenge cookie missing, corrupt, expired, or invalidated (password changed, concurrent enrollment, or mid-login admin reset); response clears `kinet_totp_challenge` (`Max-Age=0`), and `LoginPage` returns the user to the password form with a clear re-sign-in prompt.
    - `code: "totp_invalid"` — 6-digit code mismatch or replayed `totp_last_step`; response retains `kinet_totp_challenge`, and `LoginPage` stays on step 2 so the user can retry.
  - Decrypt and check expiration of `kinet_totp_challenge`; missing/corrupt/expired returns `401` (`totp_challenge_expired`) and clears `kinet_totp_challenge`.
  - Call `rate_limit::check_login_allowed` for `(challenge.tenant_slug, challenge.email, client_ip)` -> `429 Too Many Requests` with `Retry-After` if locked.
  - Validate 6-digit code syntax (`400 Bad Request` if invalid format).
  - Begin transaction and lock user row (`FOR UPDATE OF u`):
    - Verify user exists, is active (and tenant active -> else `403`), and `user_credentials.password_hash == challenge.expected_password_hash` (else clear challenge cookie + `401 totp_challenge_expired`).
    - Enforce mode consistency: `"enroll"` rejects with `401 totp_challenge_expired` + cleared challenge cookie if `totp_secret` was already set concurrently; `"verify"` rejects with `401 totp_challenge_expired` + cleared challenge cookie if `totp_secret` was cleared mid-login.
    - Verify TOTP code and replay guard (`matched_step > totp_last_step`).
    - On mismatch or replay: release transaction, call `rate_limit::record_login_failure`, and return `401 totp_invalid` (retaining `kinet_totp_challenge` so the user can retry while not locked).
    - On match:
      - In `"enroll"` mode: persist encrypted `totp_secret`, set `totp_enabled = TRUE`, `totp_last_step = matched_step`, increment `totp_device_epoch`.
      - In `"verify"` mode: update `totp_last_step = matched_step`.
      - Clear account failures (`rate_limit::clear_account_failures_tx`), open session (`open_session`), append clearing `kinet_totp_challenge` cookie, and if `remember_device == true`, append `kinet_totp_device` cookie for the committed `totp_device_epoch`.

### Self-Service, Tenant Admin & Super Admin Endpoints

1. **Profile & Auth Session (`crates/kinet-api/src/auth/routes.rs`, `session.rs`)**:
   - Add `totp_enabled: bool`, `totp_enrolled: bool`, and `totp_required_by_tenant: bool` to `AuthUserSummary` and `UserProfileResponse`.
   - Add `PATCH /api/v1/auth/me/totp` (`AuthUser`):
     - Request: `UpdateMyTotpRequest { enabled: bool, current_password: String }`.
     - Rejects impersonated sessions with `403 Forbidden`.
     - Verifies `current_password` through `check_login_allowed` + `verify_password_counting_failures` (wrong password returns `400 Bad Request`; locked returns `429`).
     - Rejects `enabled: false` with `409 Conflict` when the user's tenant has `require_mfa = true`.
     - `enabled: true` sets `totp_enabled = TRUE` (preserving any existing `totp_secret`).
     - `enabled: false` sets `totp_enabled = FALSE`, `totp_secret = NULL`, `totp_last_step = NULL`, increments `totp_device_epoch`, and clears `kinet_totp_device` cookie.
     - Clears account failures on valid password and returns `ApiOk(UserProfileResponse)`. Active sessions remain signed in.

2. **Tenant User Management (`crates/kinet-api/src/users/routes.rs`)**:
   - Add `totp_enabled: bool` and `totp_enrolled: bool` to `ManagedUserResponse`, and expose both as filterable/sortable boolean fields in `USER_LIST`.
   - Add `#[serde(default)] pub totp_enabled: Option<bool>` to `UpdateUserRequest` (`PATCH /api/v1/users/{id}`):
     - Rejects `totp_enabled: Some(false)` with `409 Conflict` when the tenant has `require_mfa = true`.
     - `totp_enabled: Some(false)` clears `totp_secret`, clears `totp_last_step`, and increments `totp_device_epoch`. Active sessions remain signed in (takes effect at next sign-in; if targeting self, the UI syncs via `updateCurrentUser`).
     - `totp_enabled: Some(true)` sets `totp_enabled = TRUE` (preserving any existing `totp_secret`). Active sessions remain signed in.
   - Add `POST /api/v1/users/{id}/reset-totp` (`AdminUser`):
     - Scoped to `WHERE id = $1 AND tenant_id = $2` (`404` across tenants).
     - Clears `totp_secret = NULL`, `totp_last_step = NULL`, increments `totp_device_epoch`, leaves `totp_enabled` unchanged, **revokes all active sessions** via `revoke_all_active_tokens` (protecting against a lost or stolen device retaining a live session, matching `reset-password`), and returns `ApiOk(ManagedUserResponse)`. In the UI, `ResetTotpDialog` warns that active sessions will be revoked and triggers `onSelfSessionRevoked` if the admin resets their own authenticator.

3. **Tenant Security Settings (`crates/kinet-api/src/tenants.rs`)**:
   - Add `GET /api/v1/tenant/settings` (`AdminUser` — readable by tenant admins and read-only browsing super admins) returning `ApiOk(TenantSettingsResponse { require_mfa, updated_at })`.
   - Add `PATCH /api/v1/tenant/settings` (`AdminUser` — writable by tenant admins only; browsing super admins receive `403`) accepting `UpdateTenantSettingsRequest { require_mfa: Option<bool> }` and returning `ApiOk(TenantSettingsResponse)`. Existing sessions stay signed in.

4. **Platform Administration (`crates/kinet-api/src/tenants.rs`)**:
   - Add `require_mfa: bool` to `TenantResponse` and `TENANT_LIST`.
   - Add `#[serde(default)] pub require_mfa: Option<bool>` to `UpdateTenantRequest` (`PATCH /api/v1/platform/tenants/{id}`). Existing sessions stay signed in.

### Frontend (`web/`)

- **Zero-WASM QR rendering:** Add `uqr` (pure JS, zero dependencies, zero WASM) to `web/package.json` and render the QR matrix directly as an accessible React `<svg role="img" aria-label="...">` inside a high-contrast white quiet-zone container (never `dangerouslySetInnerHTML`).
- **API client & AuthContext (`web/src/shared/api.ts`, `web/src/shared/types.ts`, `web/src/auth/AuthContext.tsx`):**
  - Add `/api/v1/auth/login/totp` to `NO_REFRESH_PATHS`.
  - Update `AuthContext.login` to return a discriminated result (`authenticated` vs `totp_required`) and add `verifyLoginTotp(code, rememberDevice, tenant)`.
  - Update `refreshProfile` to merge `totp_enabled`, `totp_enrolled`, and `totp_required_by_tenant`.
- **Login UI (`web/src/auth/LoginPage.tsx`):**
  - Add the TOTP challenge step supporting both `"enroll"` (QR code SVG + formatted manual Base32 secret with copy button + 6-digit code input) and `"verify"` (6-digit code input), plus **Remember this device for 30 days** checkbox and **Back** button.
- **User Profile (`web/src/shared/TwoFactorCard.tsx`, rendered in `web/src/shared/ProfileView.tsx`):**
  - Shown across `/ops/profile`, `/portal/profile`, and `/platform/profile` (hidden while impersonating).
  - Shows current 2FA status and tenant enforcement notice when `totp_required_by_tenant` is true (disallowing self-disable).
  - Otherwise allows enabling or disabling TOTP MFA after entering the current password.
- **Operator Workbench (`web/src/ops/`):**
  - `UserManagementView.tsx` & `UserManagementDialogs.tsx`: Add a `2FA` column/badge showing `2FA` for enrolled users (and `Pending` when MFA is enabled/required without enrollment), add a **Two-factor authentication** switch in `EditUserDialog` (locked on when tenant enforces MFA), and add a **Reset 2FA** action + `AlertDialog` confirmation for enrolled users (wrapped in `EditOnly`).
  - `TicketSidebar.tsx`, `OpsApp.tsx`, and new `SecuritySettingsView.tsx`: Add `SEC Security` under `Administration` with the **Require multi-factor authentication** toggle backed by `GET/PATCH /api/v1/tenant/settings`, respecting `useReadOnly()` for browsing super admins.
- **Platform Administration (`web/src/platform/TenantDetailView.tsx`, `TenantsView.tsx`):**
  - Add the **Require multi-factor authentication** toggle on `TenantDetailView` backed by `PATCH /api/v1/platform/tenants/{id}`, and display an MFA badge in `TenantsView` when enforced.

### Testing, Contracts & Documentation

- **Backend unit & integration tests:**
  - `totp.rs` unit tests against RFC 6238/4226 vectors, clock-skew bounds (`±1`), replay rejection, and `otpauth://` URI encoding.
  - `auth_test.rs` (or dedicated `totp_mfa_test.rs`) covering enroll/verify sign-in, `totp_last_step` replay rejection, remembered-device issuance & automatic invalidation (self password change, admin password reset, MFA disable, admin reset, re-enrollment), rate-limit/lockout integration (valid password does not reset counter until TOTP passes; bad TOTP increments lockout), inactive user/tenant `403` before TOTP challenge, self-service profile toggle & impersonation `403`, admin toggle & reset, tenant enforcement (`GET/PATCH /api/v1/tenant/settings` and `PATCH /api/v1/platform/tenants/{id}`), super admin independence from tenant enforcement, and `SecretCipher` key rotation.
  - `tenancy_test.rs` covering cross-tenant `404` on `POST /api/v1/users/{id}/reset-totp`, cross-tenant isolation of `GET/PATCH /api/v1/tenant/settings`, and read-only super-admin `403` on mutations.
- **Frontend tests:**
  - Unit/component tests for `LoginPage` TOTP enroll & verify steps (including remember-device checkbox and Back button), `ProfileView`/`TwoFactorCard`, `UserManagementView` 2FA badge/toggle/reset, `SecuritySettingsView`, `TenantDetailView` MFA toggle, and `bundle-isolation.test.ts` after `pnpm run build`.
- **Contracts & bilingual manual:**
  - Regenerate `crates/kinet-api/openapi.json` and `web/src/generated/api/`.
  - Update English (`website/docs/architecture/authentication.md`, `website/docs/guides/administration.md`, `website/docs/guides/platform-administration.md`, `website/docs/guides/operator-workbench.md`, `website/docs/guides/requester-portal.md`) and Japanese (`website/i18n/ja/docusaurus-plugin-content-docs/current/...`) documentation with matching `{#anchor}` headings, and verify `cd website && pnpm run build`.

## Left to the Builder

- Exact Rust crate choice for HMAC-SHA1/Base32 (`hmac` + `sha1` + `data-encoding` vs minimal pure-Rust RFC 6238 implementation) — either is acceptable as long as RFC 6238 test vectors pass and constant-time comparison is used.
- Exact UI copy, spacing, and Lucide icon selection (e.g., `ShieldCheck`, `ShieldAlert`, `QrCode`, `Copy`) following `DESIGN.md` tokens and shadcn/ui primitives.
- Exact file organization of new backend integration tests (extending `auth_test.rs`/`users_test.rs`/`platform_test.rs` vs adding a dedicated `totp_mfa_test.rs`, while always adding cross-tenant cases to `tenancy_test.rs`).
