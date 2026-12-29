# Sign-up Completion Tenant Subdomain Link Design

## Intent & Why

After completing self-service sign-up (`/signup/verify#<token>`), `kinet` currently links the new tenant administrator to `/ops` on the main host. When a deployment serves each tenant on its own subdomain (`<slug>.<APP_BASE_URL host>`), the admin should instead be directed to their tenant's dedicated domain URL right away—matching `a2flow`'s behavior (`820b6bcc`). Re-signing in on the tenant's subdomain is expected and acceptable because refresh cookies and in-memory access tokens are scoped to the main host.

## Goals & Non-Goals

- **Goal:** Return the tenant's subdomain origin (`tenant_url`) in session responses when `APP_BASE_URL` supports subdomains, display it on the sign-up completion screen, and link the primary action button to that URL.
- **Goal:** Keep the existing `/ops` in-app link fallback when `tenant_url` is `null` (for example, when `APP_BASE_URL` uses an IP address) and keep issuing the main-host session on `POST /api/v1/auth/signup/complete`.
- **Non-goal:** Cross-subdomain cookie sharing or automatic one-time token transfer to skip signing in on the tenant subdomain.
- **Non-goal:** Special-casing specific third-party hostnames such as `*.cloudfront.net` (matches `a2flow`'s `Settings.tenant_origin` and `kinet`'s existing `Config::tenant_from_host`, which only reject IP literals and invalid/reserved slugs).

## Constraints

- Work in an isolated git worktree branched off `main`, leaving the main checkout untouched.
- Follow `AGENTS.md`: English for all docs/comments/commits (except `website/i18n/ja/`), JSDoc and Rustdoc on public/exported symbols, OpenAPI + generated TypeScript client kept in sync, bilingual manual (`website/docs/` and `website/i18n/ja/`) updated together, zero PowerSync/WASM imports outside `web/src/ops/`.

## Approaches Considered

1. **Add `tenant_url: Option<String>` to `AuthTokenResponse` (Chosen)**
   - Compute `tenant_url` in `issue_session_response` using a new `Config::tenant_origin(&self, slug: &str) -> Option<String>`.
   - Keeps all session endpoints and frontend `changeSession` / `AuthContext` unified, avoids adding non-DB fields to `sqlx::FromRow` `TenantSummary`, and avoids duplicating `AuthTokenResponse` fields in a separate signup-only schema.
2. **Add `url: Option<String>` to `TenantSummary`**
   - Rejected because `TenantSummary` derives `sqlx::FromRow` and is loaded directly from `tenants` queries across auth/session flows; mixing derived config state into a DB projection struct adds unnecessary coupling.
3. **Introduce a separate `CompleteSignupResponse` wrapper**
   - Rejected because `POST /api/v1/auth/signup/complete` already shares `open_session` / `issue_session_response` on the backend and `changeSession` on the frontend; a separate response shape duplicates `AuthTokenResponse` in OpenAPI and complicates `changeSession`.

## Design Summary

- **Backend (`crates/kinet-api`):**
  - Add `Config::tenant_origin(&self, slug: &str) -> Option<String>` in `crates/kinet-api/src/config.rs`, validating `slug` with `validate_tenant_slug`, rejecting unset `APP_BASE_URL` and IPv4/IPv6 hosts, lowercasing the host, and preserving scheme and explicit port (`<scheme>://<slug>.<host>[:<port>]`). Keep `tenant_from_host` consistent with the same IP check.
  - Add `pub tenant_url: Option<String>` to `AuthTokenResponse` in `crates/kinet-api/src/auth/routes.rs`, populated in `issue_session_response` via `session.tenant.as_ref().and_then(|t| state.config.tenant_origin(&t.slug))`.
  - Regenerate `crates/kinet-api/openapi.json`.
- **Frontend (`web/`):**
  - Regenerate `web/src/generated/api/` from `crates/kinet-api/openapi.json`.
  - Add `tenant_url?: string | null` to `AuthSessionResponse` in `web/src/shared/types.ts` and expose `tenantUrl: string | null` on `AuthContextValue` in `web/src/auth/AuthContext.tsx`.
  - Update `web/src/auth/SignupVerifyPage.tsx`: when `tenantUrl` is present, show both `Tenant name` and `Tenant address` in the summary `<dl>`, update the card description to instruct signing in at the tenant's address, and render the primary button as `<a href={tenantUrl}>Sign in</a>`. When `tenantUrl` is `null`, keep the existing `Tenant name`-only summary and `<Link to="/ops">Open workspace</Link>` button.
- **Manual (`website/`):**
  - Update `website/docs/concepts/tenants.md` and `website/i18n/ja/docusaurus-plugin-content-docs/current/concepts/tenants.md` to document the tenant address and sign-in link shown after completing sign-up (plus the fallback when no tenant address is available).
