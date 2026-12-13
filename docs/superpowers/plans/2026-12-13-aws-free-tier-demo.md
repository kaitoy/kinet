# AWS Free Tier Demo Environment Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver an end-to-end AWS Free Tier demo deployment for `kinet` (CloudFormation stack for VPC/EC2/RDS PostgreSQL 17/CloudFront/Budgets, runtime Compose + PowerSync configs, bash automation scripts, public demo login panel + daily reset, and English guide) and deploy + verify it live in `us-east-1`.

**Architecture:** A single CloudFormation template (`infra/aws/template.yaml`) provisions a 2-AZ public-subnet VPC (no NAT Gateway), an Amazon Linux 2023 EC2 instance running Docker Compose (`kinet-web`, `kinet-api`, `powersync`, plus one-shot `db-init`), a private Single-AZ RDS PostgreSQL 17 instance with logical replication hosting both `kinet` and `powersync_storage`, and a CloudFront distribution providing HTTPS via `*.cloudfront.net`. Thin bash scripts manage Docker Hub image pushes (`kaitoy/kinet-{api,web}`), SSM Parameter Store secrets, SSM Run Command rollouts, demo seeding, E2E verification, and complete teardown.

**Tech Stack:** AWS CloudFormation, AWS CLI v2, Amazon EC2 (AL2023), Amazon RDS for PostgreSQL 17, Amazon CloudFront, AWS SSM (Parameter Store & Run Command), AWS Budgets, Docker Buildx & Compose v2, PowerSync, Nginx, React 19 + TypeScript (Vitest), Node.js 22, Bash.

**Spec:** `docs/superpowers/specs/2026-12-11-aws-free-tier-demo-design.md`

## Global Constraints

- All code, comments, docs, and commits in **English** (`AGENTS.md`).
- **Always Free / Free Tier discipline:** No NAT Gateway, ALB/NLB, Secrets Manager, customer-managed KMS keys, Route 53 hosted zones, Elastic IPs, CloudWatch Logs ingestion, detailed monitoring, RDS final snapshots, or Performance Insights.
- **No hardcoded secrets or default passwords** in templates, compose files, scripts, or docs.
- **Strict `/portal` bundle isolation:** Never import `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite` into `web/src/auth/`, `web/src/portal/`, or `web/src/shared/`; `web/src/ops/__tests__/bundle-isolation.test.ts` must pass after `npm run build`.
- **JSDoc required** on all exported TypeScript symbols (`AGENTS.md`).
- **PostgreSQL 17 + TLS `verify-full`** using the RDS global CA bundle (`global-bundle.pem`) for both `kinet-api` and `powersync`.
- **Bash scripts** must run on Linux, macOS, WSL, and Git Bash (`set -euo pipefail`, no `jq` dependency—use AWS CLI `--query`/`--output text` or `node`).
- **Live AWS target:** AWS profile `default`, region `us-east-1`, Docker Hub namespace `kaitoy`, budget alert `$3` USD to `antonio_sanchez_mod101y@hotmail.co.jp`.

## Review Focus

1. **Multi-line `JWT_PRIVATE_KEY_PEM` rendering on EC2:** Naive `.env` templating breaks PEM newlines and crashes `kinet-api` on startup. Pin this in Task 3's local rehearsal by verifying `kinet-api` boots with a real RSA-2048 PKCS#8 PEM and serves a valid RS256 JWK on `/.well-known/jwks.json`.
2. **Nginx SPA fallback returning `200 text/html` for missing `/demo.json`:** Without an explicit `location = /demo.json` rule, `LoginPage` receives HTML instead of 404. Pin this in Task 1 by testing `LoginPage` against both 404 and non-JSON/malformed responses, and configuring `location = /demo.json { try_files $uri =404; add_header Cache-Control "no-store"; }`.
3. **RDS non-superuser `db-init.sql` idempotency & publication ownership:** Running `db-init.sql` twice must succeed without error, `kinet_app` must own both `public` schema and the `powersync` publication before `kinet-api` migrations run, and `powersync_repl` must have `SELECT` on migrated tables via `ALTER DEFAULT PRIVILEGES`. Pin this in Task 3's local non-superuser Postgres 17 rehearsal.
4. **`demo-reset.sql` must use `DELETE` (not `TRUNCATE`) and preserve admin + demo accounts:** `TRUNCATE` does not replicate cleanly to PowerSync buckets, and wiping all users would lock out the admin/demo accounts. Pin this in Task 3's rehearsal by running `demo-reset.sql` twice and verifying ticket rows are zeroed, sequences reset to 1, non-demo users are deleted, and admin + demo users remain active.
5. **CloudFront forwarding `Authorization` header and `kinet_refresh` cookie + PowerSync streaming:** `CachingDisabled` + `AllViewer` must forward both `Authorization` and cookies without caching, and `/powersync/sync/stream` must stream checkpoints cleanly. Pin this in Task 7's live `verify.sh` run via `scripts/e2e-verify.mjs` against the CloudFront `AppUrl`.

---

### Task 1: Opt-in Login-Page Demo Panel & Nginx `/demo.json` Route

**Files:**
- Modify: `web/src/auth/LoginPage.tsx`
- Modify: `web/src/styles.css`
- Modify: `infra/nginx/default.conf`
- Test: `web/src/auth/__tests__/auth-routing.test.tsx`

**Interfaces:**
- Consumes: `GET /demo.json` returning `{ notice?: string; accounts: Array<{ label: string; email: string; password: string }> }`.
- Produces: Opt-in demo credentials panel in `LoginPage` (exported type `DemoConfig` and `DemoAccount` with JSDoc if exported, or internal helper) and `location = /demo.json` in `infra/nginx/default.conf`.

- [ ] **Step 1: Write failing tests in `web/src/auth/__tests__/auth-routing.test.tsx`**

Add tests covering:
1. When `GET /demo.json` returns 200 with valid `{ notice, accounts: [{ label: 'Operator', email, password }, { label: 'Requester', email, password }] }`, `LoginPage` renders the notice text and a button for each account; clicking an account button fills `#login-email` and `#login-password` and clears any previous validation/submit errors, without calling `/api/v1/auth/login`.
2. When `GET /demo.json` returns 404, non-JSON HTML (`200 text/html`), or malformed JSON (missing `accounts` array or empty accounts), `LoginPage` renders no demo panel and no errors.

- [ ] **Step 2: Run frontend tests to verify the new tests fail**

Run: `cd web && npm test -- --run src/auth/__tests__/auth-routing.test.tsx`
Expected: FAIL because `LoginPage` does not yet fetch or render `/demo.json`.

- [ ] **Step 3: Implement `/demo.json` fetch & demo panel in `web/src/auth/LoginPage.tsx`**

- Define validated parsing helper `parseDemoConfig(raw: unknown)` that requires `accounts` to be a non-empty array of `{ label, email, password }` non-empty strings and optional `notice` string.
- Fetch `/demo.json` once in a `useEffect` with `AbortController` cleanup; swallow network/JSON/404 errors silently.
- Render `<aside className="auth-demo-panel" aria-label="Demo accounts">` above the `<form>` only when `demoConfig` is non-null: show `demoConfig.notice` (if present) and a row per account with its label/email and a `type="button"` "Use" button that populates `email` and `password` and clears `emailError`, `passwordError`, `submitError`. Do not auto-submit.

- [ ] **Step 4: Add styles in `web/src/styles.css` and `/demo.json` route in `infra/nginx/default.conf`**

- In `web/src/styles.css` (`@layer components` near `.auth-card`), style `.auth-demo-panel`, `.auth-demo-notice`, `.auth-demo-list`, `.auth-demo-item`, `.auth-demo-meta` using existing CSS custom properties (`--color-surface-subtle` / `--color-border` / `--color-text-muted` / `--radius-md`) with logical properties (`margin-block-end`, `padding-block`, `padding-inline`).
- In `infra/nginx/default.conf`, add before `location /`:
  ```nginx
  # Optional public demo credentials metadata (404 when absent)
  location = /demo.json {
      try_files $uri =404;
      add_header Cache-Control "no-store";
  }
  ```

- [ ] **Step 5: Build and run full frontend test suite (including bundle isolation)**

Run: `cd web && npm run build && npm test -- --run`
Expected: TypeScript compiles cleanly, Vite build succeeds, and all Vitest tests including `auth-routing.test.tsx` and `bundle-isolation.test.ts` pass.

- [ ] **Step 6: Commit**

```bash
git add web/src/auth/LoginPage.tsx web/src/styles.css web/src/auth/__tests__/auth-routing.test.tsx infra/nginx/default.conf
git commit -m "feat(web): add opt-in public demo credentials panel on login page (#23)"
```

---

### Task 2: CloudFormation Infrastructure Template (`infra/aws/template.yaml`)

**Files:**
- Create: `infra/aws/template.yaml`

**Interfaces:**
- Consumes: SSM SecureString `<SsmPrefix>/db/master-password`, parameters `ProjectName`, `InstanceType`, `DbInstanceClass`, `DbEngineVersion`, `AmiId`, `CloudFrontPrefixListId`, `SsmPrefix`, `BudgetEmail`, `BudgetLimitUsd`.
- Produces: Stack outputs `AppUrl`, `InstanceId`, `DbEndpoint`, `DistributionId`, `Ec2PublicDnsName`.

- [ ] **Step 1: Author `infra/aws/template.yaml`**

Include:
- **Parameters:**
  - `ProjectName` (String, default `kinet-demo`)
  - `InstanceType` (String, default `t3.micro`)
  - `DbInstanceClass` (String, default `db.t4g.micro`)
  - `DbEngineVersion` (String, default `17.4`, overridable by `deploy.sh`)
  - `AmiId` (`AWS::SSM::Parameter::Value<AWS::EC2::Image::Id>`, default `/aws/service/ami-amazon-linux-latest/al2023-ami-kernel-default-x86_64`)
  - `CloudFrontPrefixListId` (String, required — resolved by `deploy.sh`)
  - `SsmPrefix` (String, default `/kinet-demo`)
  - `BudgetEmail` (String, default `""`)
  - `BudgetLimitUsd` (Number, default `3`)
- **Conditions:** `HasBudgetEmail: !Not [!Equals [!Ref BudgetEmail, ""]]`.
- **Network:** VPC (`10.42.0.0/16`, DNS support + hostnames enabled), 2 public subnets in `!Select [0/1, !GetAZs '']`, IGW + attachment, public route table (`0.0.0.0/0` -> IGW) associated with both subnets.
- **Security Groups:**
  - `Ec2SecurityGroup`: Ingress TCP 80 from `SourcePrefixListId: !Ref CloudFrontPrefixListId` only. Egress all. No SSH.
  - `RdsSecurityGroup`: Ingress TCP 5432 from `SourceSecurityGroupId: !Ref Ec2SecurityGroup` only.
- **RDS:**
  - `DbParameterGroup` (`Family: postgres17`): `rds.logical_replication: "1"`, `max_replication_slots: "10"`, `max_wal_senders: "10"`.
  - `DbSubnetGroup` across both subnets.
  - `DbInstance`: `Engine: postgres`, `EngineVersion: !Ref DbEngineVersion`, `DBInstanceClass: !Ref DbInstanceClass`, `AllocatedStorage: 20`, `StorageType: gp2`, `StorageEncrypted: true`, `PubliclyAccessible: false`, `MultiAZ: false`, `DBName: kinet`, `MasterUsername: kinet_master`, `MasterUserPassword: !Sub '{{resolve:ssm-secure:${SsmPrefix}/db/master-password}}'`, `BackupRetentionPeriod: 1`, `DeleteAutomatedBackups: true`, `EnablePerformanceInsights: false`, `MonitoringInterval: 0`, `DeletionProtection: false`, `DeletionPolicy: Delete`, `UpdateReplacePolicy: Delete`.
- **EC2:**
  - `Ec2Role` + `Ec2InstanceProfile`: `AmazonSSMManagedInstanceCore` managed policy + inline policy for `ssm:GetParameter`, `ssm:GetParameters`, `ssm:GetParametersByPath` on `arn:aws:ssm:${AWS::Region}:${AWS::AccountId}:parameter${SsmPrefix}/*` and `kms:Decrypt` conditioned on `kms:ViaService: ssm.${AWS::Region}.amazonaws.com`.
  - `Ec2Instance`: AL2023, 20 GB `gp3` root volume (`DeleteOnTermination: true`), `MetadataOptions` requiring IMDSv2 (`HttpTokens: required`), `AssociatePublicIpAddress: true`.
  - `UserData` (cloud-init bash):
    - Create 2 GB `/swapfile` (mode `0600`, added to `/etc/fstab`).
    - `dnf install -y docker` and `systemctl enable --now docker`.
    - Install pinned Docker Compose v2 plugin (`v2.32.4`) to `/usr/local/lib/docker/cli-plugins/docker-compose` (`chmod +x`).
    - Download RDS global CA bundle (`https://truststore.pki.rds.amazonaws.com/global/global-bundle.pem`) to `/opt/kinet/certs/global-bundle.pem`.
    - Create `/opt/kinet` directory (`chmod 700`).
- **CloudFront (`CloudFrontDistribution`):**
  - Origin `ec2-origin`: `DomainName: !GetAtt Ec2Instance.PublicDnsName`, `CustomOriginConfig` (`HTTPPort: 80`, `OriginProtocolPolicy: http-only`, `OriginReadTimeout: 60`, `OriginKeepaliveTimeout: 60`).
  - `PriceClass: PriceClass_100`, `HttpVersion: http2and3`, `ViewerCertificate: { CloudFrontDefaultCertificate: true }`.
  - `CacheBehaviors`: `/assets/*` -> `ViewerProtocolPolicy: redirect-to-https`, `AllowedMethods: [GET, HEAD]`, `Compress: true`, `CachePolicyId: 658327ea-f89d-4fab-a63d-7e88639e58f6` (`Managed-CachingOptimized`).
  - `DefaultCacheBehavior`: `ViewerProtocolPolicy: redirect-to-https`, `AllowedMethods: [GET, HEAD, OPTIONS, PUT, PATCH, POST, DELETE]`, `Compress: true`, `CachePolicyId: 4135ea2d-6df8-44a3-9df3-4b5a84be39ad` (`Managed-CachingDisabled`), `OriginRequestPolicyId: 216adef6-5c7f-47e4-b989-5492eafa07d3` (`Managed-AllViewer`).
- **Optional `CostBudget` (`AWS::Budgets::Budget`, `Condition: HasBudgetEmail`):** Monthly cost budget for `!Ref BudgetLimitUsd` USD with `ACTUAL >= 80%` and `FORECASTED >= 100%` email notifications to `!Ref BudgetEmail`.
- **Tags:** Tag all taggable resources with `Project: !Ref ProjectName` so `teardown.sh` can check for leftovers.
- **Outputs:** `AppUrl` (`!Sub 'https://${CloudFrontDistribution.DomainName}'`), `InstanceId`, `DbEndpoint` (`!GetAtt DbInstance.Endpoint.Address`), `DistributionId`, `Ec2PublicDnsName`.

- [ ] **Step 2: Validate the CloudFormation template**

Run: `aws cloudformation validate-template --template-body file://infra/aws/template.yaml --region us-east-1` (and `cfn-lint infra/aws/template.yaml` if installed).
Expected: Valid template JSON returned with exit code 0.

- [ ] **Step 3: Commit**

```bash
git add infra/aws/template.yaml
git commit -m "feat(aws): add CloudFormation template for Free Tier EC2, RDS, and CloudFront (#23)"
```

---

### Task 3: EC2 Runtime Compose Stack, PowerSync Config, and DB Bootstrap/Reset SQL

**Files:**
- Create: `infra/aws/docker-compose.yml`
- Create: `infra/aws/powersync.yaml`
- Create: `infra/aws/db-init.sql`
- Create: `infra/aws/demo-reset.sql`
- Create: `infra/aws/demo-reset.sh`

**Interfaces:**
- Consumes: `/opt/kinet/.env` (vars: `DOCKERHUB_NAMESPACE`, `IMAGE_TAG`, `POWERSYNC_TAG`, `DB_HOST`, `DB_MASTER_PASSWORD`, `DB_APP_PASSWORD`, `DB_REPL_PASSWORD`, `DB_STORAGE_PASSWORD`, `APP_URL`, `ADMIN_EMAIL`, `DEMO_OPERATOR_EMAIL`, `DEMO_REQUESTER_EMAIL`), `/opt/kinet/jwt-private.pem` or `.env` `JWT_PRIVATE_KEY_PEM`, `/opt/kinet/certs/global-bundle.pem`, `/opt/kinet/demo.json`, `/opt/kinet/sync-rules.yaml`.
- Produces: Working standalone Compose stack and idempotent SQL/shell reset scripts.

- [ ] **Step 1: Author `infra/aws/db-init.sql`**

Idempotent SQL run via `psql` as `kinet_master` with `-v ON_ERROR_STOP=1` and `-v app_password=... -v repl_password=... -v storage_password=...`:
1. Create/update `kinet_app` (`LOGIN`), grant `kinet_app` to `kinet_master` (required on RDS PostgreSQL 16+ before `ALTER DATABASE`/`ALTER SCHEMA` ownership transfer), set owner of database `kinet` and schema `public` to `kinet_app`.
2. Create publication `powersync` if missing and `ALTER PUBLICATION powersync OWNER TO kinet_app`.
3. Create/update `powersync_repl` (`LOGIN`), `GRANT rds_replication TO powersync_repl`, `GRANT CONNECT ON DATABASE kinet TO powersync_repl`, `GRANT USAGE ON SCHEMA public TO powersync_repl`, `GRANT SELECT ON ALL TABLES IN SCHEMA public TO powersync_repl`, `ALTER DEFAULT PRIVILEGES FOR ROLE kinet_app IN SCHEMA public GRANT SELECT ON TABLES TO powersync_repl`.
4. Create/update `powersync_storage` (`LOGIN`), grant `powersync_storage` to `kinet_master`, and use `SELECT 'CREATE DATABASE powersync_storage OWNER powersync_storage' WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'powersync_storage')\gexec`.

- [ ] **Step 2: Author `infra/aws/powersync.yaml`**

Configure PowerSync using `!env` tags (no secrets in file):
- `replication.connections[0]`: `type: postgresql`, `uri: !env POWERSYNC_REPL_URI`, `sslmode: verify-full`, `ca_cert: !env RDS_CA_CERT` (or `PGSSLROOTCERT=/certs/global-bundle.pem`—verify exact PowerSync field in local rehearsal).
- `storage`: `type: postgresql`, `uri: !env POWERSYNC_STORAGE_URI`, `sslmode: verify-full`.
- `port: 8080`, `sync_config.path: /config/sync-rules.yaml`, `client_auth.jwks_uri: http://kinet-api:8080/.well-known/jwks.json`, `client_auth.audience: [kinet-powersync]`, `system.logging.level: info`.

- [ ] **Step 3: Author `infra/aws/docker-compose.yml`**

Standalone Compose file (no local Postgres, no `build:`):
- `db-init`: `image: postgres:17`, `restart: "no"`, `mem_limit: 64m`, runs `psql` against `kinet` with `PGSSLMODE=verify-full`, `PGSSLROOTCERT=/certs/global-bundle.pem`, passing passwords via `-v` variables.
- `kinet-api`: `image: ${DOCKERHUB_NAMESPACE}/kinet-api:${IMAGE_TAG}`, `restart: unless-stopped`, `mem_limit: 192m`, mounts `/opt/kinet/certs/global-bundle.pem:/certs/global-bundle.pem:ro` and `/opt/kinet/jwt-private.pem:/run/secrets/jwt-private.pem:ro` (or loads multi-line `JWT_PRIVATE_KEY_PEM` cleanly via `env_file`—note: Compose v2 natively supports quoted multi-line values in `env_file`; verify in Step 5). `DATABASE_URL` uses `sslmode=verify-full&sslrootcert=/certs/global-bundle.pem`. `COOKIE_SECURE: "true"`, `CORS_ALLOWED_ORIGINS: "${APP_URL}"`. Depends on `db-init` (`service_completed_successfully`). Healthcheck `curl -fsS http://127.0.0.1:8080/readyz`.
- `powersync`: `image: journeyapps/powersync-service:${POWERSYNC_TAG:-latest}`, `restart: unless-stopped`, `mem_limit: 384m`, `NODE_OPTIONS: "--max-old-space-size=256"`, mounts `powersync.yaml`, `sync-rules.yaml`, and `certs/global-bundle.pem` read-only. Depends on `kinet-api` (`service_healthy`). Healthcheck `wget -q -O /dev/null http://127.0.0.1:8080/probes/readiness`.
- `kinet-web`: `image: ${DOCKERHUB_NAMESPACE}/kinet-web:${IMAGE_TAG}`, `restart: unless-stopped`, `mem_limit: 64m`, ports `"80:80"`, mounts `/opt/kinet/demo.json:/usr/share/nginx/html/demo.json:ro`. Depends on `kinet-api` & `powersync` (`service_healthy`). Healthcheck `wget -q -O /dev/null http://127.0.0.1:80/`.

- [ ] **Step 4: Author `infra/aws/demo-reset.sql` and `infra/aws/demo-reset.sh`**

- `demo-reset.sql`: inside `BEGIN; ... COMMIT;`:
  - `DELETE FROM ticket_audit_logs;`
  - `DELETE FROM ticket_links;`
  - `DELETE FROM ticket_comments;`
  - `DELETE FROM tickets;`
  - `ALTER SEQUENCE ticket_seq_incident RESTART WITH 1;` (and the other 5 `ticket_seq_*` sequences).
  - `DELETE FROM refresh_tokens;`
  - `DELETE FROM user_identities WHERE user_id NOT IN (SELECT id FROM users WHERE lower(trim(email)) IN (lower(trim(:'admin_email')), lower(trim(:'demo_operator_email')), lower(trim(:'demo_requester_email'))));`
  - `DELETE FROM user_credentials WHERE user_id NOT IN (...);`
  - `DELETE FROM users WHERE lower(trim(email)) NOT IN (...);`
- `demo-reset.sh`: runs on EC2 from `/opt/kinet`, sources `.env`, runs `demo-reset.sql` via `docker compose run --rm --no-deps postgres-client` (or `docker run --rm --network ... postgres:17 psql`), then runs `seed-demo.mjs` inside a short-lived `node:22-alpine` container on the compose network against `http://kinet-web`. Logs clearly and never stops the running services if reset fails.

- [ ] **Step 5: Validate Compose config and run local non-superuser Postgres 17 rehearsal**

1. Run `docker compose -f infra/aws/docker-compose.yml --env-file <temp-env> config` -> Expected: valid rendered YAML, exit 0.
2. Run a local rehearsal using a temporary `postgres:17` container with `wal_level=logical`, self-signed TLS cert, a non-superuser `kinet_master` role (`CREATEROLE CREATEDB`), and a mock `rds_replication` role (`REPLICATION`), executing `db-init.sql` twice, starting `kinet-api` + `powersync` + `kinet-web` with a real RSA-2048 PEM, verifying `/.well-known/jwks.json`, PowerSync readiness, and `demo-reset.sql` idempotency. Clean up the temporary container/network afterwards.

- [ ] **Step 6: Commit**

```bash
git add infra/aws/docker-compose.yml infra/aws/powersync.yaml infra/aws/db-init.sql infra/aws/demo-reset.sql infra/aws/demo-reset.sh
git commit -m "feat(aws): add EC2 compose stack, PowerSync config, and RDS init/reset SQL (#23)"
```

---

### Task 4: Idempotent Demo Data Seeder (`infra/aws/seed-demo.mjs`)

**Files:**
- Create: `infra/aws/seed-demo.mjs`

**Interfaces:**
- Consumes env vars: `KINET_WEB_URL`, `KINET_ADMIN_EMAIL`, `KINET_ADMIN_PASSWORD`, `DEMO_OPERATOR_EMAIL`, `DEMO_OPERATOR_NAME`, `DEMO_OPERATOR_PASSWORD`, `DEMO_REQUESTER_EMAIL`, `DEMO_REQUESTER_NAME`, `DEMO_REQUESTER_PASSWORD`.
- Produces: Ensures the demo operator and demo requester exist, are active, and have the expected passwords; seeds 12 realistic tickets across all 6 ticket types with public/internal comments and ticket links if not already seeded.

- [ ] **Step 1: Author `infra/aws/seed-demo.mjs`**

- Zero external dependencies (Node.js 22 built-in `fetch` and `node:crypto` for UUIDv7, matching `scripts/e2e-verify.mjs`).
- Step 1: Log in as admin (`POST /api/v1/auth/login`).
- Step 2: Upsert demo operator (`role: 'operator'`) and demo requester (`role: 'requester'`) via `GET /api/v1/users?q=...`, `POST /api/v1/users` (if missing), or `PATCH /api/v1/users/{id}` (`is_active: true`, `display_name`, `role`) + `POST /api/v1/users/{id}/reset-password` (if existing).
- Step 3: Check idempotency via `GET /api/v1/tickets/search?q=Checkout+API+502+errors` (or marker title). If found, log "Demo tickets already exist; skipping ticket seeding." and exit 0.
- Step 4: Log in as demo operator and upload 12 realistic ITSM tickets via `POST /api/v1/sync/upload`:
  - 3 `incident` (e.g., `new`, `in_progress`, `resolved`)
  - 2 `change_request` (`draft` / `scheduled` or valid statuses from `0005_custom_ticket_fields.sql`—verify exact seeded status keys from migration!)
  - 2 `problem`
  - 2 `release`
  - 2 `request` (assigned to `demoRequester.id` so logging into `/portal` immediately shows active requests)
  - 1 `inquiry` (assigned to `demoRequester.id` so `/portal` shows an inquiry too)
  - Add public & internal comments on several tickets and 3–4 `ticket_links` (`caused_by`, `resolved_by`, `included_in`, `related_to`).

- [ ] **Step 2: Syntax-check `infra/aws/seed-demo.mjs`**

Run: `node --check infra/aws/seed-demo.mjs`
Expected: Exit 0 with no output.

- [ ] **Step 3: Commit**

```bash
git add infra/aws/seed-demo.mjs
git commit -m "feat(aws): add idempotent demo account and ticket seeder (#23)"
```

---

### Task 5: Operational Shell Scripts (`lib.sh`, `demo.env.example`, `build-push.sh`, `deploy.sh`, `seed.sh`, `verify.sh`, `teardown.sh`)

**Files:**
- Create: `infra/aws/demo.env.example`
- Create: `infra/aws/lib.sh`
- Create: `infra/aws/build-push.sh`
- Create: `infra/aws/deploy.sh`
- Create: `infra/aws/seed.sh`
- Create: `infra/aws/verify.sh`
- Create: `infra/aws/teardown.sh`
- Modify: `.gitignore` (add `infra/aws/demo.env`)

**Interfaces:**
- `lib.sh` exports: `load_demo_env`, `require_cmd`, `aws_cli`, `ensure_ssm_secret`, `get_ssm_param`, `get_stack_output`, `wait_ssm_online`, `run_ssm_script`, `resolve_free_tier_instance_type`, `resolve_cf_prefix_list_id`.
- Scripts accept `[TAG]` (`build-push.sh`, `deploy.sh`), `[--demo-data]` (`seed.sh`), `[--yes]` (`teardown.sh`).

- [ ] **Step 1: Add `infra/aws/demo.env` to `.gitignore` and create `infra/aws/demo.env.example`**

Include documented variables: `PROJECT_NAME`, `AWS_REGION`, `AWS_PROFILE`, `DOCKERHUB_NAMESPACE`, `IMAGE_TAG`, `POWERSYNC_TAG`, `INSTANCE_TYPE` (empty = auto-detect), `DB_INSTANCE_CLASS`, `DB_ENGINE_VERSION`, `ADMIN_EMAIL`, `ADMIN_NAME`, `DEMO_OPERATOR_EMAIL`, `DEMO_OPERATOR_NAME`, `DEMO_REQUESTER_EMAIL`, `DEMO_REQUESTER_NAME`, `DEMO_RESET_ONCALENDAR`, `BUDGET_EMAIL`, `BUDGET_LIMIT_USD`.

- [ ] **Step 2: Create `infra/aws/lib.sh`**

Implement shared helpers with `set -euo pipefail`, Windows Git Bash path-conversion guard (`MSYS_NO_PATHCONV=1` for SSM parameter names starting with `/`), `run_ssm_script` that polls `get-command-invocation` until terminal state, prints stdout/stderr, and exits non-zero on failure.

- [ ] **Step 3: Create `build-push.sh`, `deploy.sh`, `seed.sh`, `verify.sh`, `teardown.sh`**

- `build-push.sh [TAG]`: computes default tag (`git rev-parse --short HEAD` + `-dirty` if dirty), builds `linux/amd64` with `docker buildx build --platform linux/amd64 --push` for both `kinet-api` and `kinet-web` (tagging `:$TAG` and `:latest`).
- `deploy.sh [TAG]`:
  1. Preflight (`aws sts get-caller-identity`, `docker manifest inspect` for both images).
  2. Create missing SSM SecureStrings (`db/master-password`, `db/app-password`, `db/replication-password`, `db/storage-password`, `jwt/private-key-pem`, `admin/password`, `demo/operator-password`, `demo/requester-password`). Never overwrite existing ones.
  3. Resolve `InstanceType` (auto-detect free-tier x86_64 preferring `t3.micro`, then `t2.micro` if unset) and `CloudFrontPrefixListId`.
  4. `aws cloudformation deploy --stack-name "$PROJECT_NAME" --template-file infra/aws/template.yaml --capabilities CAPABILITY_NAMED_IAM ...`.
  5. Wait for SSM agent online on `InstanceId` and wait for cloud-init (`cloud-init status --wait`).
  6. Send rollout script via SSM Run Command: write `docker-compose.yml`, `powersync.yaml`, `sync-rules.yaml`, `db-init.sql`, `demo-reset.sql`, `demo-reset.sh`, `seed-demo.mjs` (base64-encoded), fetch secrets from SSM on EC2 to render `/opt/kinet/.env` (`0600`), `/opt/kinet/jwt-private.pem` (`0600`), and `/opt/kinet/demo.json` (`0644`), install/enable systemd unit & timer `kinet-demo-reset.{service,timer}`, run `docker compose pull && docker compose up -d --remove-orphans`.
  7. Poll `https://<AppUrl>/readyz` until HTTP 200 (with timeout), then print `AppUrl` and next steps.
- `seed.sh [--demo-data]`: runs `kinet-api seed-admin` via SSM Run Command using SSM `admin/password`; when `--demo-data` is passed, runs `node infra/aws/seed-demo.mjs` against `AppUrl` with credentials fetched from SSM.
- `verify.sh`: checks `/healthz`, `/readyz`, `/.well-known/jwks.json`, `/demo.json` via `curl`, then runs `node scripts/e2e-verify.mjs` with `KINET_WEB_URL="$APP_URL" KINET_API_URL="$APP_URL"` and admin/demo-operator credentials from SSM, then prints a short manual browser checklist.
- `teardown.sh [--yes]`: prompts unless `--yes`, deletes CloudFormation stack (if it exists) and waits for `stack-delete-complete`, deletes all SSM parameters under `/$PROJECT_NAME/`, queries `aws resourcegroupstaggingapi get-resources --tag-filters Key=Project,Values=$PROJECT_NAME`, and exits non-zero if any billable resources remain.

- [ ] **Step 4: Syntax-check all shell scripts**

Run: `bash -n infra/aws/*.sh` (and `shellcheck infra/aws/*.sh` if installed).
Expected: Exit 0 with no syntax errors or warnings.

- [ ] **Step 5: Commit**

```bash
git add .gitignore infra/aws/demo.env.example infra/aws/lib.sh infra/aws/build-push.sh infra/aws/deploy.sh infra/aws/seed.sh infra/aws/verify.sh infra/aws/teardown.sh
git commit -m "feat(aws): add build, deploy, seed, verify, and teardown scripts (#23)"
```

---

### Task 6: Step-by-Step Guide & Repository Docs (`infra/aws/README.md`, `README.md`, `AGENTS.md`)

**Files:**
- Create: `infra/aws/README.md`
- Modify: `README.md`
- Modify: `AGENTS.md`

- [ ] **Step 1: Write `infra/aws/README.md`**

Cover all sections from spec §5.8 in clear English:
- Architecture overview (EC2 + RDS PG 17 + CloudFront + SSM, why PowerSync storage shares the RDS instance and trade-offs).
- Prerequisites (AWS account, AWS CLI v2, optional Session Manager plugin, Docker + buildx, Docker Hub login, bash/WSL/Git Bash, `openssl`, Node.js 22).
- AWS Free Tier & cost notes (legacy 12-month vs. post-2025-07-15 credit Free Plan, Always Free vs. non-Always-Free components, public IPv4 cost after free allowance, Budgets alert recommendation).
- Step-by-step deployment (`demo.env`, `build-push.sh`, `deploy.sh`, `seed.sh --demo-data`, `verify.sh`, retrieving admin password from SSM, opening the demo URL).
- Public demo accounts & daily reset (how `/demo.json` works, daily 03:00 JST reset, manual reset command).
- Day-2 operations (redeploying a new tag, Session Manager shell access, viewing Docker Compose logs, recovering from EC2 stop/start).
- Troubleshooting (`rds.logical_replication` pending reboot, `rds_replication` / publication permissions, PowerSync TLS / CA bundle, JWKS fetch, CloudFront 502/504 & streaming keepalive, OOM/swap, Docker Hub rate limits).
- Complete teardown (`teardown.sh` and verifying zero leftover resources).

- [ ] **Step 2: Update root `README.md` and `AGENTS.md`**

- Add a concise pointer to `infra/aws/README.md` in `README.md`.
- Update `AGENTS.md`'s toolchain version pin table / "Files to update together" to include `infra/aws/template.yaml` (PostgreSQL 17, Docker Compose plugin) and `infra/aws/docker-compose.yml` (PowerSync image).

- [ ] **Step 3: Commit**

```bash
git add infra/aws/README.md README.md AGENTS.md
git commit -m "docs(aws): add AWS Free Tier demo deployment guide and update repo docs (#23)"
```

---

### Task 7: Live AWS Deployment, End-to-End Verification, Teardown Proof & Final Demo Launch

**Files:**
- Untracked local config: `infra/aws/demo.env` (git-ignored)

- [ ] **Step 1: Create local `infra/aws/demo.env` for the live run**

Set `AWS_REGION=us-east-1`, `AWS_PROFILE=default`, `DOCKERHUB_NAMESPACE=kaitoy`, `BUDGET_EMAIL=antonio_sanchez_mod101y@hotmail.co.jp`, `BUDGET_LIMIT_USD=3`.

- [ ] **Step 2: Build and push images to Docker Hub**

Run: `bash infra/aws/build-push.sh`
Expected: Both `kaitoy/kinet-api:<tag>` and `kaitoy/kinet-web:<tag>` (plus `:latest`) pushed for `linux/amd64`.

- [ ] **Step 3: Deploy stack and seed admin + demo data**

Run: `bash infra/aws/deploy.sh` followed by `bash infra/aws/seed.sh --demo-data`
Expected: CloudFormation stack `CREATE_COMPLETE`, containers healthy, `https://<id>.cloudfront.net/readyz` returns 200, admin & demo accounts + 12 tickets seeded.

- [ ] **Step 4: Run full-stack verification (`verify.sh`) and manual reset check**

1. Run: `bash infra/aws/verify.sh` -> Expected: all 8 E2E stages pass against CloudFront URL (including PowerSync streaming and `/demo.json`).
2. Trigger manual reset via SSM (`systemctl start kinet-demo-reset.service`) and confirm the demo tickets and accounts are cleanly restored (and E2E test artifacts are wiped).

- [ ] **Step 5: Prove clean teardown (`teardown.sh --yes`)**

Run: `bash infra/aws/teardown.sh --yes`
Expected: CloudFormation stack deleted, SSM parameters deleted, leftover resource check reports 0 resources.

- [ ] **Step 6: Re-deploy and seed the live public demo for the user**

Run: `bash infra/aws/deploy.sh` -> `bash infra/aws/seed.sh --demo-data` -> curl check of `/readyz` and `/demo.json`.
Note: Do **not** run `e2e-verify.mjs` after the final seed (or run manual reset right after) so the public demo stays clean without E2E test clutter.

- [ ] **Step 7: Fix any issues uncovered during live deployment, commit fixes, and run final static checks**

If any template/script/config adjustments were needed during live validation, commit them cleanly and re-run `cd web && npm run build && npm test -- --run`, `bash -n infra/aws/*.sh`, and `aws cloudformation validate-template`.
