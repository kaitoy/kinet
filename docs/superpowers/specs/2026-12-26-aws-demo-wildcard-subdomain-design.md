# AWS Demo Wildcard DNS, Certificate, and Tenant Subdomain Design

## Intent & Goal

Enable wildcard DNS and TLS certificate support for the `kinet` AWS demo environment (`infra/aws/`) so visitors and tenants can sign in at per-tenant subdomains (`https://<tenant>.kinet-demo.kaitoy.xyz`), matching the tenant subdomain experience of `a2flow` while preserving `kinet`'s low-cost AWS CloudFront + IPv6-only Spot EC2 architecture.

`kinet`'s application stack (`kinet-api` `APP_BASE_URL` / `Host` matching, `LoginPage` `/api/v1/auth/login-options`, Nginx `proxy_set_header Host $host`, PowerSync same-origin URL, and CloudFront `Managed-AllViewer` origin request policy) already supports tenant subdomains. Only the AWS demo infrastructure, deployment/verification scripts, a small `/demo.json` subdomain guard in `LoginPage`, and documentation need updates.

## Approaches Considered

1. **`deploy.sh`-managed `us-east-1` ACM wildcard certificate + CloudFormation `CustomDomain`/`AcmCertificateArn` + manual Cloudflare DNS-only CNAMEs (Selected)**
   - Works regardless of `AWS_REGION` (CloudFront requires ACM certificates in `us-east-1`).
   - Prints the exact ACM DNS-validation CNAME and CloudFront target CNAMEs during first-time deploy, avoiding silent CloudFormation hangs.
   - Keeps `CUSTOM_DOMAIN` optional (defaults to `*.cloudfront.net` when unset).
   - Stores zero Cloudflare API tokens or DNS secrets on EC2 or in SSM; ACM auto-renews once the validation CNAME is in place, and CloudFront's domain remains stable across Spot replacements and redeploys.
   - Zero additional AWS cost (ACM public certificates are free; no Route 53 hosted zone needed).
2. **`AWS::CertificateManager::Certificate` inside `template.yaml` + manual Cloudflare CNAMEs (Rejected)**
   - Restricts stack deployment to `us-east-1` and blocks `cloudformation deploy` silently in `CREATE_IN_PROGRESS` until the operator inspects the AWS Console to find the validation CNAME.
3. **Approach 1 + automated Cloudflare API DNS management in `deploy.sh`/`teardown.sh` (Rejected)**
   - Adds Cloudflare API token handling, zone lookup, and DNS reconciliation code for three static CNAME records that are created once per stack lifecycle.

## Constraints & Non-Goals

- **Cloudflare Proxy must be OFF (DNS only / gray cloud):** Cloudflare's Free plan Universal SSL only covers first-level wildcards (`*.kaitoy.xyz`), not second-level wildcards (`*.kinet-demo.kaitoy.xyz`), and double-proxying risks interfering with PowerSync's long-lived HTTP/WebSocket streams. All three Cloudflare CNAMEs (`kinet-demo`, `*.kinet-demo`, and the ACM validation record) must use **DNS only**.
- **No Route 53 hosted zone or public IPv4 address** is added; AWS cost profile stays unchanged.
- **No changes to `crates/kinet-api` or Nginx** (already subdomain-ready).
- **Do not touch git-ignored `infra/aws/demo.env`** automatically; document the new variables in `infra/aws/demo.env.example` and `infra/aws/README.md`.
- **All documentation and comments in English** except `website/i18n/ja/`.

## Design

### 1. Configuration (`infra/aws/demo.env.example`, `infra/aws/lib.sh`)

- Add optional `CUSTOM_DOMAIN` (default empty; e.g. `kinet-demo.kaitoy.xyz`) and optional `ACM_CERTIFICATE_ARN` (default empty) to `demo.env.example` and `lib.sh`.
- Validate `CUSTOM_DOMAIN` when non-empty (lowercase hostname only: no scheme, path, port, whitespace, or leading `*.`).
- Add a helper in `lib.sh` (`aws_cli_in_region <region> ...`) so ACM and Resource Groups Tagging API calls for CloudFront certificates always target `us-east-1` while honoring `AWS_PROFILE`.

### 2. ACM Wildcard Certificate Management (`infra/aws/deploy.sh`, `infra/aws/teardown.sh`)

- In `deploy.sh` (Phase 3, before `cloudformation deploy`), when `CUSTOM_DOMAIN` is set:
  - If `ACM_CERTIFICATE_ARN` is provided, verify the certificate exists in `us-east-1`, is `ISSUED`, and covers both `${CUSTOM_DOMAIN}` and `*.${CUSTOM_DOMAIN}`.
  - Otherwise, look up an existing `ISSUED` or `PENDING_VALIDATION` certificate in `us-east-1` for `${CUSTOM_DOMAIN}` with SAN `*.${CUSTOM_DOMAIN}` (preferring certificates tagged `Project=${PROJECT_NAME}`).
  - If none exists, request a DNS-validated certificate in `us-east-1` covering `${CUSTOM_DOMAIN}` and `*.${CUSTOM_DOMAIN}`, tagged with `Project=${PROJECT_NAME}` and `ManagedBy=kinet-aws-deploy`.
  - If status is `PENDING_VALIDATION`, wait briefly for ACM to populate `DomainValidationOptions[].ResourceRecord`, print the exact deduplicated `CNAME` record(s) with Cloudflare **DNS only** guidance, and wait via `aws acm wait certificate-validated`.
- In `teardown.sh`:
  - After CloudFormation stack deletion completes (detaching the cert from CloudFront), find any `us-east-1` ACM certificates tagged with both `Project=${PROJECT_NAME}` and `ManagedBy=kinet-aws-deploy` and delete them. (User-supplied external `ACM_CERTIFICATE_ARN` certs without `ManagedBy=kinet-aws-deploy` are left untouched.)
  - When `AWS_REGION != us-east-1`, also verify no active resources tagged `Project=${PROJECT_NAME}` remain in `us-east-1`.

### 3. CloudFormation Stack (`infra/aws/template.yaml`)

- Add parameters:
  - `CustomDomain` (default `''`, validated DNS hostname pattern when non-empty).
  - `AcmCertificateArn` (default `''`, validated `us-east-1` ACM ARN pattern when non-empty).
- Add condition `HasCustomDomain` (`CustomDomain != ''` and `AcmCertificateArn != ''`).
- Update `CloudFrontDistribution`:
  - `Aliases`: `[CustomDomain, *.CustomDomain]` when `HasCustomDomain`, omitted otherwise.
  - `ViewerCertificate`: `{ AcmCertificateArn, SslSupportMethod: sni-only, MinimumProtocolVersion: TLSv1.2_2021 }` when `HasCustomDomain`, `{ CloudFrontDefaultCertificate: true }` otherwise.
  - Keep `DefaultCacheBehavior` (`Managed-CachingDisabled` + `Managed-AllViewer`, which forwards `Host`) and `/assets/*` (`Managed-CachingOptimized`, shared across subdomains) unchanged.
- Update Outputs:
  - `AppUrl`: `https://${CustomDomain}` when `HasCustomDomain`, else `https://${CloudFrontDistribution.DomainName}`.
  - Add `CloudFrontDomainName`: `${CloudFrontDistribution.DomainName}` so `deploy.sh` can display the exact CNAME target.

### 4. Deploy & Verification Flow (`infra/aws/deploy.sh`, `infra/aws/verify.sh`)

- In `deploy.sh`:
  - Pass `CustomDomain` and `AcmCertificateArn` to `cloudformation deploy`.
  - Immediately after Phase 4 when `CUSTOM_DOMAIN` is set, print the two required Cloudflare CNAME records (`${CUSTOM_DOMAIN}` -> `${CF_DOMAIN}` and `*.${CUSTOM_DOMAIN}` -> `${CF_DOMAIN}`, both **DNS only**) so the operator can configure them while Phase 5 rolls out EC2 containers.
  - Phase 5 writes `APP_URL` (`https://${CUSTOM_DOMAIN}`) to `config.env`, which sets `APP_BASE_URL` on `kinet-api` automatically via `infra/aws/docker-compose.yml`.
  - Phase 6 polls `${APP_URL}/readyz` and, if DNS has not propagated yet, prints a clear reminder of the two CNAME records on failure.
- In `verify.sh`:
  - Keep all existing checks against `${APP_URL}` and `scripts/e2e-verify.mjs`.
  - When `APP_URL` is not `*.cloudfront.net`, add subdomain verification:
    - Confirm `GET https://<host>/api/v1/auth/login-options` returns `"tenant": null`.
    - Confirm `GET https://default.<host>/api/v1/auth/login-options` returns `"tenant": "default"`.
    - Confirm `POST https://default.<host>/api/v1/auth/login` succeeds using only `email` and `password` (omitting `tenant` in the request body), proving end-to-end wildcard DNS, TLS, CloudFront `Host` forwarding, and subdomain auth.
  - Update the manual browser checklist to include `https://default.<host>/login`.

### 5. Frontend Subdomain Demo Panel Guard (`web/src/auth/LoginPage.tsx`, `web/src/auth/__tests__/auth-routing.test.tsx`)

- In `LoginPage.tsx`, render the `/demo.json` Demo Accounts panel only when `!hostTenant || hostTenant === 'default'` so visitors on another tenant's subdomain (e.g. `https://acme.kinet-demo.kaitoy.xyz/login`) are not shown `default`-tenant credentials that fail with `401`.
- Add unit tests in `web/src/auth/__tests__/auth-routing.test.tsx` covering demo panel visibility on `default` vs. non-`default` subdomains.

### 6. Documentation

- **`README.md`**: Update the live demo URL to `https://kinet-demo.kaitoy.xyz` and note tenant subdomain sign-in (`https://default.kinet-demo.kaitoy.xyz/login`).
- **`infra/aws/README.md`**: Document `CUSTOM_DOMAIN`, `ACM_CERTIFICATE_ARN`, Cloudflare DNS-only CNAME setup (validation CNAME + apex + wildcard), `us-east-1` ACM lifecycle/teardown, and subdomain verification.
- **`website/docs/operations/deployment.md`** & **`website/i18n/ja/docusaurus-plugin-content-docs/current/operations/deployment.md`**: Update the tenant subdomains and AWS deployment reference sections in both English and Japanese to describe optional custom domain + wildcard ACM support on CloudFront.
