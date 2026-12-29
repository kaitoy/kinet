# Sign-up Completion Tenant Subdomain Link Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Direct users who complete self-service sign-up to their new tenant's subdomain URL (displaying the tenant address and linking to it for sign-in, with a fallback to `/ops` when no subdomain URL is available).

**Architecture:** Add `Config::tenant_origin(&self, slug: &str) -> Option<String>` in `kinet-api` as the symmetric counterpart to `Config::tenant_from_host`, surface it as `tenant_url: Option<String>` on `AuthTokenResponse`, regenerate OpenAPI and TypeScript API bindings, expose `tenantUrl` via `AuthContext`, and update `SignupVerifyPage` plus bilingual user documentation.

**Tech Stack:** Rust (`Axum`, `SQLx`, `utoipa`), React 19 + TypeScript + Tailwind CSS v4 + Vitest, `@hey-api/openapi-ts`, Docusaurus.

**Spec:** `docs/superpowers/specs/2026-12-29-signup-tenant-url-design.md`

## Global Constraints

- All edits happen inside the isolated worktree `.worktrees/signup-tenant-url` on branch `feat/signup-tenant-url`.
- All documentation, code comments, and commit messages are in English, except `website/i18n/ja/`.
- Every added or modified public/exported Rust or TypeScript symbol carries an up-to-date `///` doc comment or `/** ... */` JSDoc comment.
- Never import `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite` into `web/src/auth/`, `web/src/shared/`, `web/src/components/ui/`, `web/src/portal/`, or `web/src/platform/`.
- `crates/kinet-api/openapi.json` and `web/src/generated/api/` must be regenerated via their generator commands (never hand-edited).
- Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (or `cargo test --lib` if PostgreSQL is unreachable, and full `cargo test` when DB is up), `pnpm run build`, `pnpm test --run`, and `cd website && pnpm run build`.

## Review Focus

- `APP_BASE_URL` with an IPv4 or IPv6 literal host (e.g. `http://10.0.0.1:3000`, `http://[::1]:3000`) -> `tenant_origin` returns `None` and `SignupVerifyPage` falls back to `/ops` without displaying a broken address.
- `APP_BASE_URL` with uppercase host or explicit non-default port (e.g. `https://Kinet.Example.com:8443`, `http://localhost:3000`) -> `tenant_origin` lowercases the host and preserves scheme and port (`https://acme.kinet.example.com:8443`, `http://acme.localhost:3000`).
- Invalid or reserved tenant slug passed to `tenant_origin` (`www`, `admin`, `evil.example/`, `-bad`, `""`, >63 chars) -> returns `None` so untrusted strings can never form a redirect URL.
- Super admin session (`tenant: None`) or unset `APP_BASE_URL` -> `AuthTokenResponse.tenant_url` is `null` and session endpoints succeed without error.
- External anchor vs. React Router `<Link>` on `SignupVerifyPage` -> when `tenantUrl` is non-null, render `<a href={tenantUrl}>Sign in</a>` (not `<Link to={tenantUrl}>`) so the browser performs a full cross-origin navigation to the tenant subdomain; when `tenantUrl` is `null`, render `<Link to="/ops">Open workspace</Link>`.

---

### Task 1: Backend `Config::tenant_origin`, `AuthTokenResponse.tenant_url`, and OpenAPI Export

**Files:**
- Modify: `crates/kinet-api/src/config.rs:1261-1279` and tests near `:1993-2031`
- Modify: `crates/kinet-api/src/auth/routes.rs:101-116` and `:485-505`
- Test: `crates/kinet-api/src/config.rs` (unit tests), `crates/kinet-api/tests/signup_test.rs:145-230`
- Regenerate: `crates/kinet-api/openapi.json`

**Interfaces:**
- Produces (Rust):
  - `Config::tenant_origin(&self, slug: &str) -> Option<String>`
  - `AuthTokenResponse.tenant_url: Option<String>` (serialized in JSON as `"tenant_url": string | null`)
- Produces (OpenAPI): `crates/kinet-api/openapi.json` updated with `AuthTokenResponse.tenant_url`.

- [ ] **Step 1: Write failing unit tests for `Config::tenant_origin` in `crates/kinet-api/src/config.rs`**

Add a unit test `tenant_origin_builds_subdomain_origin_for_valid_slugs_and_non_ip_hosts` right after `tenant_from_host_accepts_only_one_label_below_the_base_host` asserting:
- `https://Kinet.example.com` + `"acme-3fa9c1"` -> `Some("https://acme-3fa9c1.kinet.example.com")`
- `https://Kinet.example.com:8443` + `"acme"` -> `Some("https://acme.kinet.example.com:8443")`
- `http://localhost:3000` + `"default"` -> `Some("http://default.localhost:3000")`
- Reserved/invalid slugs (`"www"`, `"admin"`, `"evil.example/"`, `"-acme"`, `""`, `&"a".repeat(64)`) -> `None`
- IPv4 (`http://10.0.0.1`, `http://127.0.0.1:3000`), IPv6 (`http://[::1]:3000`), and unset `app_base_url` -> `None`

- [ ] **Step 2: Run unit test to verify it fails**

Run: `cargo test --lib tenant_origin` in `crates/kinet-api`
Expected: FAIL with compile error (`no method named 'tenant_origin' found for struct 'Config'`).

- [ ] **Step 3: Implement `Config::tenant_origin` and add `tenant_url` to `AuthTokenResponse`**

1. In `crates/kinet-api/src/config.rs`:
   - Add helper `fn is_ip_host(host: &str) -> bool` checking `host.trim_start_matches('[').trim_end_matches(']').parse::<std::net::IpAddr>().is_ok()`.
   - Use `is_ip_host(&base_host)` in `tenant_from_host` as well.
   - Implement `pub fn tenant_origin(&self, slug: &str) -> Option<String>` with a `///` doc comment:
     - Validate `slug` via `crate::tenants::validate_tenant_slug(slug).ok()?`.
     - Parse `self.app_base_url.as_deref()?.parse::<Uri>().ok()?`.
     - Extract `scheme = base.scheme_str()?`, `base_host = base.host()?.to_ascii_lowercase()`, reject if `is_ip_host(&base_host)`.
     - Preserve optional port via `base.port_u16()`: return `Some(format!("{scheme}://{slug}.{base_host}:{port}"))` if present, else `Some(format!("{scheme}://{slug}.{base_host}"))`.
2. In `crates/kinet-api/src/auth/routes.rs`:
   - Add `/// Origin of the tenant's own subdomain address, or `None` when none applies.` and `pub tenant_url: Option<String>,` to `AuthTokenResponse`.
   - In `issue_session_response`, compute `let tenant_url = session.tenant.as_ref().and_then(|t| state.config.tenant_origin(&t.slug));` and pass it into `AuthTokenResponse`.

- [ ] **Step 4: Write/update integration test assertions in `crates/kinet-api/tests/signup_test.rs`**

In `a_visitor_becomes_admin_of_a_new_tenant`, assert:
```rust
assert_eq!(
    session["tenant_url"],
    format!("https://{slug}.kinet.example.com")
);
```
And add a test `signup_complete_returns_null_tenant_url_for_ip_base_url` that sets `config.app_base_url = Some("http://127.0.0.1:3000".to_string())`, completes sign-up, and asserts `session["tenant_url"].is_null()` (plus verify in `auth_test.rs` or `signup_test.rs` that a super admin session with `tenant: None` returns `tenant_url: null`).

- [ ] **Step 5: Regenerate `crates/kinet-api/openapi.json`**

Run: `cargo run --bin export_openapi -- --output openapi.json` in `crates/kinet-api`.

- [ ] **Step 6: Verify Rust formatting, clippy, and tests**

Run in `crates/kinet-api`:
- `cargo fmt --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test --lib`
- `cargo test --test openapi_scalar_test`
- `cargo test --test signup_test` (if PostgreSQL is available; run full `cargo test` when DB is reachable)

Expected: All pass with 0 warnings/errors.

- [ ] **Step 7: Commit Task 1**

```bash
git add crates/kinet-api/src/config.rs crates/kinet-api/src/auth/routes.rs crates/kinet-api/tests/signup_test.rs crates/kinet-api/openapi.json
git commit -m "feat(api): include tenant_url in auth session responses"
```

---

### Task 2: Frontend Generated API Bindings, `AuthContext.tenantUrl`, and `SignupVerifyPage` Subdomain Link

**Files:**
- Regenerate: `web/src/generated/api/*`
- Modify: `web/src/shared/types.ts:582-595`
- Modify: `web/src/auth/AuthContext.tsx:49-115,285-330`
- Modify: `web/src/auth/SignupVerifyPage.tsx:1-70`
- Test: `web/src/auth/__tests__/signup.test.tsx:1-150`

**Interfaces:**
- Consumes: `AuthTokenResponse.tenant_url: string | null` from Task 1 (`POST /api/v1/auth/signup/complete` and `crates/kinet-api/openapi.json`).
- Produces (TypeScript):
  - `AuthSessionResponse.tenant_url?: string | null`
  - `AuthContextValue.tenantUrl: string | null`
  - Updated `SignupVerifyPage` completion view rendering:
    - When `tenantUrl` is non-null: description `"Save your tenant name and address. Sign in at your tenant's address to open your workspace."`, `<dl>` entries for `Tenant name` (`tenant.slug`) and `Tenant address` (`tenantUrl`), and primary `<Button asChild className="w-full"><a href={tenantUrl}>Sign in</a></Button>`.
    - When `tenantUrl` is `null`: existing description `"Save this tenant name — you need it each time you sign in."`, `<dl>` entry for `Tenant name` (`tenant.slug`) only, and primary `<Button asChild className="w-full"><Link to="/ops">Open workspace</Link></Button>`.

- [ ] **Step 1: Ensure worktree web dependencies are installed and regenerate TypeScript API bindings**

Run in `web/`:
- `pnpm install --frozen-lockfile` (if `node_modules` is absent in the worktree)
- `pnpm run generate:api`

Verify `web/src/generated/api/types.gen.ts` now includes `tenant_url?: string | null;` on `AuthTokenResponse`.

- [ ] **Step 2: Write failing frontend tests in `web/src/auth/__tests__/signup.test.tsx`**

Update the helper `session(email, slug, tenantUrl = null)` and add/update tests:
1. `completes with the chosen password, shows the tenant address, and links to the tenant subdomain`:
   - `signup/complete` returns `session('ann@example.com', 'acme-3fa9c1', 'https://acme-3fa9c1.kinet.example.com')`.
   - Asserts `acme-3fa9c1` and `https://acme-3fa9c1.kinet.example.com` are displayed.
   - Asserts `getAccessToken()` is `'token-acme-3fa9c1'` and `localStorage.getItem('kinet.lastTenant')` is `'acme-3fa9c1'`.
   - Asserts `screen.getByRole('link', { name: 'Sign in' }).getAttribute('href')` is `'https://acme-3fa9c1.kinet.example.com'`.
2. `falls back to opening the workspace when the tenant has no address of its own`:
   - `signup/complete` returns `session('ann@example.com', 'acme-3fa9c1', null)`.
   - Asserts `acme-3fa9c1` is displayed and `Tenant address` is not rendered.
   - Asserts `screen.getByRole('link', { name: 'Open workspace' }).getAttribute('href')` is `'/ops'`.

- [ ] **Step 3: Run frontend signup test to verify it fails**

Run: `pnpm test --run src/auth/__tests__/signup.test.tsx` in `web/`
Expected: FAIL (cannot find link `Sign in` or `https://acme-3fa9c1.kinet.example.com`).

- [ ] **Step 4: Implement `tenantUrl` in `types.ts`, `AuthContext.tsx`, and `SignupVerifyPage.tsx`**

1. `web/src/shared/types.ts`: Add JSDoc'd `tenant_url?: string | null;` to `AuthSessionResponse`.
2. `web/src/auth/AuthContext.tsx`:
   - Add JSDoc'd `tenantUrl: string | null;` to `AuthContextValue`.
   - Derive `const tenantUrl = session?.tenant_url ?? null;` in `AuthProvider` and include it in the memoized `value` and dependency array.
3. `web/src/auth/SignupVerifyPage.tsx`:
   - Update module JSDoc to note that the completion button links to the tenant's own address when available (requiring sign-in there) and falls back to `/ops` otherwise.
   - Read `tenantUrl` from `useAuth()`.
   - In the `completed && tenant` branch:
     - Use `description={tenantUrl ? "Save your tenant name and address. Sign in at your tenant's address to open your workspace." : 'Save this tenant name — you need it each time you sign in.'}`.
     - Render `<dl className="space-y-2.5 rounded-[var(--radius-control)] border border-border bg-muted p-3.5">` with `Tenant name` (`tenant.slug`) and, when `tenantUrl` is non-null, `Tenant address` (`tenantUrl`).
     - Render `<a href={tenantUrl}>Sign in</a>` inside `<Button asChild className="w-full">` when `tenantUrl` is non-null, else `<Link to="/ops">Open workspace</Link>`.

- [ ] **Step 5: Build and run full frontend test suite (including bundle-isolation test)**

Run in `web/`:
- `pnpm run build`
- `pnpm test --run`

Expected: Build exits 0 and all Vitest tests pass (including `bundle-isolation.test.ts` and `signup.test.tsx`).

- [ ] **Step 6: Commit Task 2**

```bash
git add web/src/generated/api web/src/shared/types.ts web/src/auth/AuthContext.tsx web/src/auth/SignupVerifyPage.tsx web/src/auth/__tests__/signup.test.tsx
git commit -m "feat(web): link completed sign-up to the tenant's own address"
```

---

### Task 3: Update Bilingual User Manual (`website/`)

**Files:**
- Modify: `website/docs/concepts/tenants.md:20-35`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/concepts/tenants.md:20-35`

**Interfaces:**
- Consumes: Observable UI labels from Task 2 (`Tenant name`, `Tenant address`, `Sign in`, `Open workspace`).

- [ ] **Step 1: Update English manual (`website/docs/concepts/tenants.md`)**

Under `## Creating a tenant by signing up {#sign-up}`:
- Describe step 3 accurately: kinet creates the tenant with you as its admin and displays the **Tenant name** and, when subdomains are available, the **Tenant address**.
- Describe step 4: select **Sign in** to open your tenant's address and sign in with your email and password (the tenant is already selected by the address). When no **Tenant address** is shown, select **Open workspace** to enter directly while already signed in.
- Keep the paragraph explaining how the tenant name is generated and why to save it.

- [ ] **Step 2: Update Japanese manual (`website/i18n/ja/docusaurus-plugin-content-docs/current/concepts/tenants.md`)**

Mirror the exact English updates under `## サインアップでテナントを作成する {#sign-up}` with matching `{#sign-up}` anchor ID and accurate UI labels (`Tenant name`, `Tenant address`, **Sign in**, **Open workspace**).

- [ ] **Step 3: Build the manual site across locales**

Run in `website/`:
- `pnpm install --frozen-lockfile` (if `node_modules` is absent in the worktree)
- `pnpm run build`

Expected: Docusaurus builds both `en` and `ja` locales with exit code 0 and no broken links.

- [ ] **Step 4: Commit Task 3**

```bash
git add website/docs/concepts/tenants.md website/i18n/ja/docusaurus-plugin-content-docs/current/concepts/tenants.md
git commit -m "docs(website): document tenant subdomain link on sign-up completion"
```
