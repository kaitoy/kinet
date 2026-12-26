# AWS Demo Wildcard DNS, Certificate, and Tenant Subdomain Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Enable optional custom domain + wildcard DNS and ACM TLS certificate support in `infra/aws/` so the `kinet` public demo supports per-tenant subdomain login (`https://<tenant>.kinet-demo.kaitoy.xyz`) behind CloudFront + Cloudflare DNS-only CNAMEs.

**Architecture:** `deploy.sh` manages a free `us-east-1` DNS-validated ACM wildcard certificate (`<domain>` + `*.<domain>`) and passes `CustomDomain` and `AcmCertificateArn` into `infra/aws/template.yaml`, which conditionally configures CloudFront `Aliases`, `ViewerCertificate`, and `AppUrl` (falling back to `*.cloudfront.net` when unset). `verify.sh` validates wildcard subdomain login end-to-end, `teardown.sh` cleans up deploy-managed ACM certificates, `LoginPage.tsx` hides `default`-tenant `/demo.json` hints on other tenant subdomains, and all docs (`README.md`, `infra/aws/README.md`, `website/docs/` EN & JA) are updated in sync.

**Tech Stack:** AWS CloudFormation, AWS CLI v2 (ACM, CloudFront, Resource Groups Tagging API), Bash, Node.js 26, React 19 / TypeScript / Vitest, Docusaurus (EN & JA).

**Spec:** `docs/superpowers/specs/2026-12-26-aws-demo-wildcard-subdomain-design.md`

## Global Constraints

- All documentation, code comments, and commit messages must be written in English (only `website/i18n/ja/` is Japanese).
- Cloudflare CNAMEs (`kinet-demo.kaitoy.xyz`, `*.kinet-demo.kaitoy.xyz`, and ACM validation CNAME) must be documented as **DNS only (gray cloud / Proxied = Off)**; no Cloudflare API tokens or DNS secrets on EC2 or in SSM.
- No Route 53 hosted zone, no public IPv4 address, no changes to `crates/kinet-api` or `infra/nginx/default.conf`, and do not modify git-ignored `infra/aws/demo.env`.
- Preserve full backward compatibility when `CUSTOM_DOMAIN` is unset (`*.cloudfront.net` default).
- Update both English (`website/docs/`) and Japanese (`website/i18n/ja/docusaurus-plugin-content-docs/current/`) manual pages in the same change and verify `website` builds cleanly.
- Run `pnpm run build` before `pnpm test --run` in `web/` so bundle-isolation tests pass.

## Review Focus

- **Non-`us-east-1` stack region:** ACM calls (`request-certificate`, `describe-certificate`, `list-certificates`, `wait certificate-validated`, `delete-certificate`) and teardown leftover checks for CloudFront certs must explicitly pass `--region us-east-1`, never `$AWS_REGION` (pinned in Task 2).
- **Malformed `CUSTOM_DOMAIN` values:** Inputs with scheme (`https://...`), wildcard prefix (`*.example.com`), trailing slash, path, port, uppercase, or single label must fail fast with a clear error before calling AWS (pinned in Task 2).
- **Externally provided `ACM_CERTIFICATE_ARN` validation:** Must verify `Status == ISSUED` and that SANs cover both `<domain>` and `*.<domain>` in `us-east-1` before CloudFormation deploy (pinned in Task 2).
- **Teardown safety for user-supplied certificates:** `teardown.sh` must only delete `us-east-1` ACM certificates tagged with BOTH `Project=${PROJECT_NAME}` and `ManagedBy=kinet-aws-deploy` (pinned in Task 2).
- **Demo accounts panel on non-`default` tenant subdomains:** `LoginPage.tsx` must render `/demo.json` accounts on the apex host (`hostTenant === null`) and on `default.<domain>` (`hostTenant === 'default'`), and hide them on other tenant subdomains (`hostTenant === 'acme'`) (pinned in Task 3).

---

### Task 1: CloudFormation Custom Domain & Wildcard Certificate Support

**Files:**
- Modify: `infra/aws/template.yaml`

**Interfaces:**
- Produces CloudFormation parameters: `CustomDomain` (`String`, default `''`), `AcmCertificateArn` (`String`, default `''`).
- Produces CloudFormation condition: `HasCustomDomain`.
- Produces CloudFormation outputs: `AppUrl` (`https://${CustomDomain}` when `HasCustomDomain`, else `https://${CloudFrontDistribution.DomainName}`), `CloudFrontDomainName` (`!GetAtt CloudFrontDistribution.DomainName`).

- [ ] **Step 1: Add `CustomDomain`, `AcmCertificateArn`, and `HasCustomDomain` to `infra/aws/template.yaml`**

Add `CustomDomain` (DNS hostname pattern allowing empty string) and `AcmCertificateArn` (`us-east-1` ACM ARN pattern allowing empty string) under `Parameters`, and `HasCustomDomain` (`!And [!Not [!Equals [!Ref CustomDomain, '']], !Not [!Equals [!Ref AcmCertificateArn, '']]]`) under `Conditions`.

- [ ] **Step 2: Configure conditional `Aliases`, `ViewerCertificate`, and Outputs in `infra/aws/template.yaml`**

Update `CloudFrontDistribution.Properties.DistributionConfig`:
- `Aliases`: `!If [HasCustomDomain, [!Ref CustomDomain, !Sub '*.${CustomDomain}'], !Ref 'AWS::NoValue']`
- `ViewerCertificate`: `!If [HasCustomDomain, { AcmCertificateArn: !Ref AcmCertificateArn, SslSupportMethod: sni-only, MinimumProtocolVersion: TLSv1.2_2021 }, { CloudFrontDefaultCertificate: true }]`
Update `Outputs`:
- `AppUrl`: `!If [HasCustomDomain, !Sub 'https://${CustomDomain}', !Sub 'https://${CloudFrontDistribution.DomainName}']`
- Add `CloudFrontDomainName`: `!GetAtt CloudFrontDistribution.DomainName`

- [ ] **Step 3: Validate `infra/aws/template.yaml` structure**

Run a Node.js/Python structural check verifying YAML parses cleanly (including CloudFormation `!Sub`/`!Ref`/`!If`/`!GetAtt`/`!And`/`!Not`/`!Equals` tags), contains `CustomDomain`, `AcmCertificateArn`, `HasCustomDomain`, `Aliases`, `TLSv1.2_2021`, `AppUrl`, and `CloudFrontDomainName`.
Expected: PASS (exit 0, all assertions hold).

- [ ] **Step 4: Commit**

```bash
git add infra/aws/template.yaml
git commit -m "feat(aws): support custom domain and wildcard ACM cert on CloudFront"
```

---

### Task 2: AWS Scripts for Custom Domain, `us-east-1` ACM Lifecycle, Verification, and Teardown

**Files:**
- Modify: `infra/aws/demo.env.example`
- Modify: `infra/aws/lib.sh`
- Modify: `infra/aws/deploy.sh`
- Modify: `infra/aws/verify.sh`
- Modify: `infra/aws/teardown.sh`

**Interfaces:**
- Consumes from Task 1: CloudFormation parameters `CustomDomain`, `AcmCertificateArn` and outputs `AppUrl`, `CloudFrontDomainName`.
- Produces in `infra/aws/lib.sh`:
  - `aws_cli_in_region <region> [aws args...]`
  - `validate_custom_domain <domain>` (exits non-zero via `die` on invalid hostname)
  - `ensure_us_east_1_acm_cert <domain> [explicit_arn]` (prints issued `us-east-1` ARN to stdout; logs and CNAME instructions to stderr)
  - `delete_managed_acm_certs` (deletes `us-east-1` ACM certs tagged `Project=${PROJECT_NAME}` + `ManagedBy=kinet-aws-deploy`)

- [ ] **Step 1: Add `CUSTOM_DOMAIN` and `ACM_CERTIFICATE_ARN` to `infra/aws/demo.env.example` and `infra/aws/lib.sh`**

In `demo.env.example`, document `CUSTOM_DOMAIN=` (e.g. `kinet-demo.kaitoy.xyz`, noting Cloudflare **DNS only / gray cloud** requirement) and `ACM_CERTIFICATE_ARN=` (optional pre-existing `us-east-1` cert ARN).
In `lib.sh`:
- Export `CUSTOM_DOMAIN="${CUSTOM_DOMAIN:-}"` and `ACM_CERTIFICATE_ARN="${ACM_CERTIFICATE_ARN:-}"` inside `load_demo_env`.
- Implement `aws_cli_in_region <region> ...` honoring `AWS_PROFILE` and `MSYS_NO_PATHCONV=1`.
- Implement `validate_custom_domain <domain>`: accepts only lowercase multi-label DNS hostnames (`^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(\.[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)+$`, max 253 chars); rejects scheme, wildcard prefix, port, path, uppercase, whitespace, or single label via `die`.
- Implement `ensure_us_east_1_acm_cert <domain> [explicit_arn]`:
  - Uses `node -e` for reliable JSON parsing of `aws acm describe-certificate` / `list-certificates` / `list-tags-for-certificate` (no `jq` dependency).
  - When `explicit_arn` is set: verifies `Status === 'ISSUED'` and SANs cover both `<domain>` and `*.<domain>` in `us-east-1`.
  - Otherwise: searches `us-east-1` `ISSUED` and `PENDING_VALIDATION` certs covering both `<domain>` and `*.<domain>` (preferring `Project=${PROJECT_NAME}` tag); if absent, requests a DNS-validated cert tagged `Project=${PROJECT_NAME}` and `ManagedBy=kinet-aws-deploy`.
  - When `PENDING_VALIDATION`: polls `describe-certificate` until `DomainValidationOptions[].ResourceRecord` is populated, prints deduplicated CNAME instructions (Type `CNAME`, Name, Target, **DNS only / gray cloud** in Cloudflare) to stderr, and runs `aws_cli_in_region us-east-1 acm wait certificate-validated --certificate-arn "$cert_arn"`.
- Implement `delete_managed_acm_certs`: queries `us-east-1` `resourcegroupstaggingapi get-resources` filtering `Key=Project,Values=${PROJECT_NAME}` and `Key=ManagedBy,Values=kinet-aws-deploy` with `--resource-type-filters acm:certificate`, and calls `aws_cli_in_region us-east-1 acm delete-certificate` for each ARN.

- [ ] **Step 2: Wire `CUSTOM_DOMAIN` and ACM handling into `infra/aws/deploy.sh`**

- Phase 3: if `CUSTOM_DOMAIN` is non-empty, call `validate_custom_domain "$CUSTOM_DOMAIN"` and resolve `ACM_CERT_ARN="$(ensure_us_east_1_acm_cert "$CUSTOM_DOMAIN" "$ACM_CERTIFICATE_ARN")"`; otherwise leave `ACM_CERT_ARN=""`.
- Phase 4: pass `CustomDomain=${CUSTOM_DOMAIN}` and `AcmCertificateArn=${ACM_CERT_ARN}` in `--parameter-overrides`. Read `CF_DOMAIN="$(get_stack_output CloudFrontDomainName)"`. When `CUSTOM_DOMAIN` is non-empty, print the two required Cloudflare CNAME records (`${CUSTOM_DOMAIN}` -> `${CF_DOMAIN}` and `*.${CUSTOM_DOMAIN}` -> `${CF_DOMAIN}`, both **DNS only / gray cloud**) immediately after stack deployment.
- Phase 6: keep polling `${APP_URL}/readyz`; on timeout when `CUSTOM_DOMAIN` is set, include a reminder to verify both DNS-only CNAME records point to `${CF_DOMAIN}`. On success when `CUSTOM_DOMAIN` is set, also log `Tenant Subdomain Example: https://default.${CUSTOM_DOMAIN}/login`.

- [ ] **Step 3: Add wildcard subdomain checks to `infra/aws/verify.sh`**

- Extract `APP_HOST` from `APP_URL`.
- When `APP_HOST` does not end with `.cloudfront.net`:
  - Verify `GET ${APP_URL}/api/v1/auth/login-options` returns `"tenant":null` (parsed via `node`).
  - Verify `GET https://default.${APP_HOST}/api/v1/auth/login-options` returns `"tenant":"default"`.
  - Verify `POST https://default.${APP_HOST}/api/v1/auth/login` with `{ email: DEMO_OPERATOR_EMAIL, password: DEMO_OPERATOR_PASSWORD }` (no `tenant` field) returns HTTP `200` and a non-empty `access_token`.
  - Add `https://default.${APP_HOST}/login` to the manual browser checklist.

- [ ] **Step 4: Clean up managed `us-east-1` ACM certs and check `us-east-1` leftovers in `infra/aws/teardown.sh`**

- After CloudFormation stack deletion completes in Step 1, call `delete_managed_acm_certs`.
- In Step 3 leftover resource check, inspect both `$AWS_REGION` and (when `AWS_REGION != us-east-1`) `us-east-1` so no tagged resources remain in either region.

- [ ] **Step 5: Verify shell syntax and run unit checks for `lib.sh` helpers**

Run `bash -n infra/aws/lib.sh infra/aws/deploy.sh infra/aws/verify.sh infra/aws/teardown.sh`.
Run a bash test sourcing `infra/aws/lib.sh` that:
- Confirms `validate_custom_domain` accepts `kinet-demo.kaitoy.xyz` and rejects `https://kinet-demo.kaitoy.xyz`, `*.kinet-demo.kaitoy.xyz`, `kinet-demo.kaitoy.xyz/`, `Kinet-Demo.kaitoy.xyz`, `localhost`, and `kinet-demo.kaitoy.xyz:443`.
- Confirms `ensure_us_east_1_acm_cert` with a stubbed `aws` CLI:
  - Always passes `--region us-east-1` even when `AWS_REGION=ap-northeast-1`.
  - Rejects an explicit `ACM_CERTIFICATE_ARN` whose status is not `ISSUED` or whose SANs lack `*.<domain>`.
  - Reuses an existing `ISSUED` cert matching `<domain>` + `*.<domain>`.
- Confirms `delete_managed_acm_certs` with a stubbed `aws` CLI queries `--region us-east-1` with both `Project` and `ManagedBy=kinet-aws-deploy` tag filters and deletes only returned ARNs.
Expected: PASS (exit 0).

- [ ] **Step 6: Commit**

```bash
git add infra/aws/demo.env.example infra/aws/lib.sh infra/aws/deploy.sh infra/aws/verify.sh infra/aws/teardown.sh
git commit -m "feat(aws): manage wildcard ACM cert and subdomain verification in deploy scripts"
```

---

### Task 3: Frontend Subdomain Demo Panel Guard

**Files:**
- Modify: `web/src/auth/LoginPage.tsx`
- Test: `web/src/auth/__tests__/auth-routing.test.tsx`

**Interfaces:**
- Consumes: `hostTenant: string | null` from `/api/v1/auth/login-options` and `demoConfig: DemoConfig | null` from `/demo.json`.
- Behavior: Render the Demo Accounts card only when `demoConfig && (!hostTenant || hostTenant === 'default')`.

- [ ] **Step 1: Write failing tests in `web/src/auth/__tests__/auth-routing.test.tsx`**

Add two test cases:
1. `'shows the demo accounts panel on the default tenant subdomain and submits without a tenant input'`: mocks `/api/v1/auth/login-options` returning `{ tenant: 'default' }` and `/demo.json` returning valid demo accounts; asserts `screen.queryByLabelText(/tenant/i)` is `null`, the `Demo accounts` panel is rendered, and clicking `Use Operator` fills email and password.
2. `'hides the demo accounts panel on non-default tenant subdomains'`: mocks `/api/v1/auth/login-options` returning `{ tenant: 'acme' }` and `/demo.json` returning valid demo accounts; asserts `strong` element with `'acme'` is rendered and `screen.queryByRole('complementary', { name: /demo accounts/i })` is `null`.

- [ ] **Step 2: Run the new test to verify the second case fails**

Run: `cd web && pnpm test --run src/auth/__tests__/auth-routing.test.tsx`
Expected: FAIL on `'hides the demo accounts panel on non-default tenant subdomains'`.

- [ ] **Step 3: Guard the demo panel render in `web/src/auth/LoginPage.tsx`**

Update the demo panel render condition from `{demoConfig && (` to `{demoConfig && (!hostTenant || hostTenant === 'default') && (`.

- [ ] **Step 4: Build and run the full frontend test suite**

Run: `cd web && pnpm run build && pnpm test --run`
Expected: PASS (TypeScript check, Vite build, all unit tests, and `bundle-isolation.test.ts` pass).

- [ ] **Step 5: Commit**

```bash
git add web/src/auth/LoginPage.tsx web/src/auth/__tests__/auth-routing.test.tsx
git commit -m "fix(web): hide default demo account hints on non-default tenant subdomains"
```

---

### Task 4: Documentation & Bilingual Manual Sync

**Files:**
- Modify: `README.md`
- Modify: `infra/aws/README.md`
- Modify: `website/docs/operations/deployment.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/operations/deployment.md`

**Interfaces:**
- Keeps `website/docs/operations/deployment.md` and `website/i18n/ja/docusaurus-plugin-content-docs/current/operations/deployment.md` synchronized with identical `{#anchor}` heading IDs and valid relative `.md` links.

- [ ] **Step 1: Update `README.md`**

Replace `https://d12bqo3643725r.cloudfront.net` with `https://kinet-demo.kaitoy.xyz` in the hero link and **Live demo** section, and note that visitors can also sign in directly on the default tenant's subdomain (`https://default.kinet-demo.kaitoy.xyz/login`).

- [ ] **Step 2: Update `infra/aws/README.md`**

Update the architecture diagram, design choices (`Custom domain & wildcard TLS via CloudFront + ACM`), `demo.env` configuration (`CUSTOM_DOMAIN`, `ACM_CERTIFICATE_ARN`), Step-by-Step Deployment (Cloudflare **DNS only / gray cloud** setup for the 1 ACM validation CNAME + 2 CloudFront CNAMEs), `verify.sh` subdomain checks, and `teardown.sh` `us-east-1` ACM certificate cleanup.

- [ ] **Step 3: Update `website/docs/operations/deployment.md` and its Japanese translation**

Update both English (`website/docs/operations/deployment.md`) and Japanese (`website/i18n/ja/docusaurus-plugin-content-docs/current/operations/deployment.md`) in the `#tenant-subdomains` and `#aws-deployment-reference-infraaws` sections to explain that `infra/aws/` supports an optional custom domain with wildcard DNS and a free `us-east-1` ACM certificate on CloudFront (falling back to `*.cloudfront.net` when `CUSTOM_DOMAIN` is unset).

- [ ] **Step 4: Build the Docusaurus manual across locales**

Run: `cd website && pnpm run build`
Expected: PASS (both `en` and `ja` builds succeed with zero broken links).

- [ ] **Step 5: Commit**

```bash
git add README.md infra/aws/README.md website/docs/operations/deployment.md website/i18n/ja/docusaurus-plugin-content-docs/current/operations/deployment.md
git commit -m "docs: document AWS demo wildcard subdomain support and update demo URL"
```
