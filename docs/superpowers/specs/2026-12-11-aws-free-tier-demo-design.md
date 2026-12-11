# AWS Free Tier Demo Environment (EC2 + RDS + CloudFront) — Design Document (#23)

## 1. Intent & Why

`kinet` currently runs only through the local Docker Compose stack (`docker-compose.yml`). There is no way to put a publicly reachable demo in front of people. Issue #23 asks for reproducible scripts and a guide that launch a `kinet` demo on AWS using Amazon EC2 and Amazon RDS for PostgreSQL 17, with logical replication working end-to-end for PowerSync, at (near) zero cost, and that tear everything down cleanly afterwards.

The owner's decisions:

- **Guide location:** `infra/aws/README.md` (English). Moving it into the bilingual Docusaurus manual is deferred to issue #16, because `website/` does not exist yet.
- **Images:** built locally and pushed to the owner's Docker Hub namespace (`kaitoy`). EC2 only pulls prebuilt images and never builds.
- **Cost policy:** use AWS **Always Free** offerings wherever possible. EC2, RDS, and public IPv4 are *not* Always Free: they are covered by the legacy 12-month Free Tier (accounts created before 2025-07-15) or by Free Plan credits (accounts created on or after 2025-07-15). Every *other* building block must be Always Free or free-of-charge, and no paid-by-default component may be introduced.
- **Approach:** a single CloudFormation stack plus thin bash wrapper scripts, with CloudFront in front of EC2 to provide HTTPS without a custom domain (see §4).
- **Audience:** the demo is **public**: anyone with the URL can try it. Visitors need shared, published demo logins, and the data must be reset periodically because anyone can modify it.
- **Live deployment:** the implementing agent performs the real AWS deployment and verification (with the owner's AWS credentials and Docker Hub login), not just static checks.

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- One command to build and push images (`kaitoy/kinet-api`, `kaitoy/kinet-web`).
- One command to provision or update the whole environment and roll out a given image tag.
- One command to seed the initial administrator, and an optional command to seed demo data so the demo is usable immediately.
- One command to verify the deployment (health probes, JWKS, PowerSync streaming, `/ops`, `/portal`) by reusing `scripts/e2e-verify.mjs`.
- One command to tear down every AWS resource and every SSM parameter the scripts created.
- HTTPS on a public URL (`https://<id>.cloudfront.net`) without a custom domain. This is required: the Operator Workbench stores WA-SQLite in OPFS, which needs a secure context, and the refresh cookie is `Secure` when `COOKIE_SECURE=true`.
- A step-by-step English guide in `infra/aws/README.md`.
- Public visitor access: a shared **demo operator** and a shared **demo requester** account. Their credentials are shown on the login page with one-click "fill in" buttons, and only when the deployment provides them (§5.9).
- Automatic **daily demo reset** that wipes visitor-made data and restores the demo dataset and demo accounts (§5.9).
- A live deployment on AWS, left running for the owner, with a successful `verify.sh` run.

### Non-Goals
- Production-grade topology: Multi-AZ, autoscaling, load balancers, backups beyond the free allowance, blue/green deploys.
- CI/CD image publishing (images are built and pushed from the developer's machine).
- Docusaurus manual pages in English and Japanese (follow-up under #16; the README is written so it can be ported).
- Custom domain / Let's Encrypt support. CloudFront's default domain already gives HTTPS.
- Backend (`kinet-api`) code changes. Demo data and resets go through the existing public REST/upload APIs, the `seed-admin`/`seed-operator` CLI, and SQL. The only application change is the opt-in login-page demo hint in `kinet-web` (§5.9).
- Abuse protection beyond the daily reset and role limits (no rate limiting, CAPTCHA, or per-visitor sandboxes).

### Anti-Goals (a failure even if it technically works)
- Any paid-by-default component: NAT Gateway, ALB/NLB, Secrets Manager, customer-managed KMS keys, Route 53 hosted zones, Elastic IPs left unattached, CloudWatch Logs ingestion, detailed monitoring, RDS final snapshots, or Performance Insights beyond the free retention.
- Default or hardcoded passwords anywhere (templates, compose files, scripts, README examples).
- RDS reachable from the internet (`PubliclyAccessible: true`, or `5432` open beyond the EC2 security group).
- Ephemeral JWT keys in the demo (sessions breaking on every container restart).
- Publishing admin credentials, or giving a public demo account the `admin` role. That would let visitors deactivate users, reset passwords, or change the ticket schema.
- Building Rust or Node on the 1 GB instance.
- Teardown that leaves billable resources behind.

## 3. Constraints

1. **Instance sizing.** EC2 must use a Free-Tier-eligible type. Eligibility differs by account type and region (legacy accounts: `t2.micro`, or `t3.micro` where `t2.micro` is unavailable; Free Plan accounts: `t3.micro`, `t3.small`, `t4g.*`, …). `deploy.sh` auto-detects it with `aws ec2 describe-instance-types --filters Name=free-tier-eligible,Values=true`, keeps x86_64 types only (images are `linux/amd64`), and prefers `t3.micro`, then `t2.micro`. An explicit override parameter exists. All of these types have 1 GB RAM: set up a 2 GB swap file and give containers memory limits.
2. **RDS sizing.** Single-AZ `db.t4g.micro` (overridable to `db.t3.micro`), PostgreSQL 17 (`EngineVersion` parameter, default the latest 17.x available), 20 GB `gp2`, automated backups retained for 1 day, no final snapshot on delete, `DeleteAutomatedBackups: true`, Performance Insights off, enhanced monitoring off.
3. **EBS.** Root volume of 20 GB `gp3` (within the 30 GB EBS free allowance).
4. **Logical replication on RDS.** A custom DB parameter group (family `postgres17`) sets `rds.logical_replication = 1`, `max_replication_slots = 10`, and `max_wal_senders = 10`. These are static parameters, so the instance must come up with the group attached; CloudFormation does this on creation.
5. **RDS privileges.** There is no superuser. The master user has `rds_superuser`. `pg_trgm` is a trusted extension, so the owning role can create it. The replication role needs `GRANT rds_replication`.
6. **Existing migrations** (`crates/kinet-api/migrations/0002`, `0005`) create `pg_trgm` and *add tables to the `powersync` publication only if it already exists*. The publication must therefore exist, owned by the role that runs migrations, **before** `kinet-api` first starts.
7. **PowerSync TLS.** The PowerSync Postgres connection supports `sslmode` `verify-full`, `verify-ca`, or `disable` (there is no `require`). Use `verify-full` with the RDS global CA bundle (`https://truststore.pki.rds.amazonaws.com/global/global-bundle.pem`), downloaded on EC2 at bootstrap and mounted read-only. `kinet-api` (SQLx) uses the same bundle (`sslmode=verify-full&sslrootcert=…`).
8. **Same-origin frontend.** `kinet-web` calls `/api/*`, `/powersync/*`, `/.well-known/*`, `/healthz`, and `/readyz` relative to its own origin (`web/src/ops/sync/connector.ts` defaults to `/powersync`). Nginx in the `kinet-web` image proxies these to the compose service names `kinet-api:8080` and `powersync:8080`, so those names must be kept.
9. **Operator OS.** The owner works on Windows. Scripts are bash (Linux, macOS, WSL, or Git Bash), require AWS CLI v2, Docker with buildx, `openssl`, and Node.js 22 (for seeding demo data and verification). No other tools (no Terraform, no `jq` dependency unless unavoidable; prefer `--query`/`--output text`).
10. **Repository conventions** (`AGENTS.md`): English everywhere, toolchain pins updated together (the PostgreSQL row must now also list `infra/aws/template.yaml`), docs/tests in the same change.

## 4. Approaches Considered

| # | Approach | Trade-offs | Verdict |
|---|---|---|---|
| 1 | **CloudFormation stack + thin bash wrappers + CloudFront for HTTPS** | Every AWS resource is in one template, and teardown is a single `delete-stack`. CloudFormation and CloudFront (1 TB egress, 10 M requests per month) are Always Free. No domain needed. The CloudFront→EC2 leg is plain HTTP over the internet (mitigated by restricting port 80 to CloudFront's origin-facing prefix list). Long-lived PowerSync streams through CloudFront need early validation. | **Chosen** |
| 2 | Pure AWS CLI scripts + Caddy/Let's Encrypt on EC2 | Closest to the issue's wording. Requires a custom domain (Route 53 adds $0.50/month), and teardown must track or tag-discover every resource, which makes leftovers likely. | Rejected |
| 3 | Terraform | Extra tool install plus state file management, for no advantage over (1) at this scale. | Rejected |

## 5. Design

### 5.1 Topology

```mermaid
flowchart LR
  user["Browser"] -->|HTTPS| cf["CloudFront (default *.cloudfront.net cert)"]
  cf -->|"HTTP :80 (origin-facing prefix list only)"| ec2
  subgraph vpc["Dedicated VPC (2 public subnets, IGW, no NAT)"]
    subgraph ec2["EC2 t3.micro / t2.micro (AL2023, Docker Compose, 2 GB swap)"]
      web["kinet-web (nginx)"] --> api["kinet-api"]
      web --> ps["powersync"]
      ps -->|JWKS| api
    end
    rds[("RDS PostgreSQL 17 db.t4g.micro<br/>DB kinet + DB powersync_storage")]
    api -->|"TLS verify-full :5432"| rds
    ps -->|"logical replication + storage, TLS"| rds
  end
  ssm["SSM Parameter Store (SecureString)"] -.->|"read at deploy via instance role"| ec2
```

### 5.2 Repository layout (new files)

```text
infra/aws/
├── README.md               # Step-by-step guide (prereqs, free-tier notes, deploy, seed, verify, troubleshoot, teardown)
├── template.yaml           # CloudFormation: VPC, subnets, IGW, SGs, RDS param group + subnet group + instance,
│                           #   EC2 + instance profile, CloudFront distribution, optional AWS Budgets budget
├── docker-compose.yml      # Standalone EC2 runtime stack (db-init, kinet-api, powersync, kinet-web) — no local Postgres
├── powersync.yaml          # PowerSync config using `!env` tags (no secrets in file)
├── db-init.sql             # Idempotent RDS bootstrap (roles, storage DB, grants, publication)
├── demo.env.example        # User-editable settings (stack name, region, Docker Hub namespace, tag, emails …)
├── build-push.sh           # docker buildx build --platform linux/amd64 + push
├── deploy.sh               # secrets → stack deploy → app rollout via SSM Run Command
├── seed.sh                 # seed-admin (+ --demo-data → seed-demo.mjs)
├── seed-demo.mjs           # Demo users/tickets through public APIs (idempotent)
├── verify.sh               # curl probes + scripts/e2e-verify.mjs against the CloudFront URL
├── teardown.sh             # delete-stack + delete SSM parameters + leftover check
├── demo-reset.sh           # Runs on EC2 (systemd timer): wipe visitor data, re-run seed-demo
├── demo-reset.sql          # Idempotent wipe of ticket data and non-demo users
└── lib.sh                  # Shared helpers (config loading, SSM, send-command wait, logging)
```

`infra/powersync/sync-rules.yaml` stays the single source of sync rules. `deploy.sh` ships it to EC2 unchanged.

The compose file is **standalone** rather than an override of the root `docker-compose.yml`. The root file defines `postgres` and `postgres-powersync-storage` services and `build:` sections that must not exist on EC2, and Compose overrides cannot cleanly remove services.

### 5.3 CloudFormation template (`template.yaml`)

Parameters (non-exhaustive): `ProjectName` (default `kinet-demo`), `InstanceType`, `DbInstanceClass` (default `db.t4g.micro`), `DbEngineVersion`, `AmiId` (type `AWS::SSM::Parameter::Value<AWS::EC2::Image::Id>`, default `/aws/service/ami-amazon-linux-latest/al2023-ami-kernel-default-x86_64`), `CloudFrontPrefixListId` (looked up by `deploy.sh` from `com.amazonaws.global.cloudfront.origin-facing`), `SsmPrefix`, `BudgetEmail` (optional; budget created only when non-empty), `BudgetLimitUsd` (default `1`).

Resources:
- **Network:** VPC, two public subnets in two AZs (the RDS subnet group requires two), IGW, and route table. No NAT Gateway.
- **Security groups:**
  - `Ec2Sg`: inbound TCP 80 only from `CloudFrontPrefixListId`. No SSH ingress.
  - `RdsSg`: inbound TCP 5432 only from `Ec2Sg`.
- **RDS:** `DBParameterGroup` (§3.4), `DBSubnetGroup`, and `DBInstance` with `PubliclyAccessible: false`, `StorageEncrypted: true` (AWS-managed key, free), `DBName: kinet`, `MasterUsername: kinet_master`, and `MasterUserPassword: '{{resolve:ssm-secure:<prefix>/db/master-password}}'`. `DeletionPolicy`/`UpdateReplacePolicy: Delete` with no final snapshot.
- **EC2:** instance profile with `AmazonSSMManagedInstanceCore` plus `ssm:GetParameter(s)`/`GetParametersByPath` and `kms:Decrypt` (via `aws/ssm`) scoped to `SsmPrefix`. 20 GB gp3 root volume, IMDSv2 required, public IP auto-assigned. User data installs Docker and the Compose v2 plugin (pinned version from GitHub releases, since AL2023 does not package it), creates a 2 GB swap file, downloads the RDS CA bundle to `/opt/kinet/certs/`, and creates `/opt/kinet/`. It does **not** start the app; rollout belongs to `deploy.sh`, so redeploys and first deploys follow the same path.
- **CloudFront distribution:**
  - Origin: the EC2 public DNS name, HTTP-only, port 80, origin read timeout 60 s (the default maximum).
  - Viewer: redirect HTTP to HTTPS, default certificate, `PriceClass_100`, HTTP/2 and HTTP/3.
  - Behaviors:
    - `/assets/*`: managed `CachingOptimized` policy.
    - Default `*`: managed `CachingDisabled` policy plus the `AllViewer` origin request policy, so cookies, query strings, and `Authorization` reach the origin.
  - All methods allowed. Compression on.
- **Optional `AWS::Budgets::Budget`:** monthly cost budget with an email alert at 80% actual and 100% forecast.
- **Outputs:** `AppUrl` (`https://<distribution>.cloudfront.net`), `InstanceId`, `DbEndpoint`, `DistributionId`.

Note: the EC2 public DNS name changes if the instance is stopped and started. The guide says to re-run `deploy.sh` (or avoid stop/start); the template must make that recovery path work. No Elastic IP is used.

### 5.4 Secrets (SSM Parameter Store, standard tier, SecureString)

CloudFormation cannot create `SecureString` parameters, so `deploy.sh` creates any that are missing and **never overwrites existing ones**. That keeps the JWT key and passwords stable across redeploys. Values are generated locally with `openssl`:

| Parameter (under `/<ProjectName>/`) | Content |
|---|---|
| `db/master-password` | Random password for `kinet_master` |
| `db/app-password` | Random password for `kinet_app` |
| `db/replication-password` | Random password for `powersync_repl` |
| `db/storage-password` | Random password for `powersync_storage` |
| `jwt/private-key-pem` | RSA-2048 PKCS#8 PEM (`openssl genpkey`), well under the 4 KB standard limit |
| `admin/password` | Random initial admin password (read back by the user via the CLI; the README shows how) |
| `dockerhub/token` | *Optional*, only when images are private |

`teardown.sh` deletes the entire `/<ProjectName>/` path.

### 5.5 Database bootstrap (`db-init.sql`)

This runs on every rollout as a one-shot `db-init` compose service (`postgres:17` image, `psql` as `kinet_master`, `ON_ERROR_STOP=1`, `sslmode=verify-full`). It must be idempotent:

1. Create role `kinet_app` (LOGIN) if it is missing and set its password. Make it the owner of database `kinet` and schema `public` (PostgreSQL 15+ no longer grants `CREATE` on `public` to everyone).
2. Create publication `powersync` if it is missing, and set its owner to `kinet_app` so migrations can run `ALTER PUBLICATION … ADD TABLE`.
3. Create role `powersync_repl` (LOGIN) if it is missing and set its password. `GRANT rds_replication`, `GRANT CONNECT` on `kinet`, `GRANT USAGE` on schema `public`. Grant `SELECT` on all current tables, and `ALTER DEFAULT PRIVILEGES FOR ROLE kinet_app … GRANT SELECT ON TABLES` for future ones.
4. Create role `powersync_storage` (LOGIN) and database `powersync_storage` owned by it if they are missing. `CREATE DATABASE` cannot run inside a transaction or `DO` block, so use psql's `\gexec` pattern.

`kinet-api` connects as `kinet_app`, not the master user. Compose ordering is `db-init` (`service_completed_successfully`), then `kinet-api` (healthy, migrations done), then `powersync`, then `kinet-web`.

### 5.6 EC2 runtime stack (`infra/aws/docker-compose.yml`)

- Images:
  - `${DOCKERHUB_NAMESPACE}/kinet-api:${IMAGE_TAG}`
  - `${DOCKERHUB_NAMESPACE}/kinet-web:${IMAGE_TAG}`
  - `journeyapps/powersync-service:${POWERSYNC_TAG:-latest}`
- `kinet-web` publishes host port 80. Nothing else is published on the host.
- `kinet-api` environment:
  - `DATABASE_URL` points at RDS as `kinet_app` with `sslmode=verify-full&sslrootcert=/certs/global-bundle.pem`.
  - `JWT_PRIVATE_KEY_PEM` comes from SSM.
  - `COOKIE_SECURE=true`.
  - `CORS_ALLOWED_ORIGINS` is set to the CloudFront `AppUrl`.
  - `JWT_ISSUER` uses the default.
- `powersync` mounts `powersync.yaml`, `sync-rules.yaml`, and the CA bundle read-only. `powersync.yaml` uses `!env` for:
  - the replication URI, user, and password
  - the storage URI and password
  - the CA bundle path or content
  - `client_auth.jwks_uri: http://kinet-api:8080/.well-known/jwks.json` (internal)
  - audience `kinet-powersync`
- Memory: each service gets `mem_limit` (indicative: api 192 MB, powersync 384 MB, web 64 MB, db-init 64 MB), plus a Node heap cap for PowerSync (`NODE_OPTIONS=--max-old-space-size=…`). The builder tunes the numbers after observing real usage; the stack must stay up on 1 GB RAM + 2 GB swap.
- Healthchecks mirror the root compose file.
- `.env` and secret material on the host: rendered by the rollout step into `/opt/kinet/.env` (mode `0600`, root-owned) from SSM. The multi-line PEM must survive rendering intact; the builder picks a mechanism that works, such as a double-quoted multi-line `.env` value or a mounted file read by a small entrypoint wrapper, and verifies it.

### 5.7 Scripts

All scripts load `infra/aws/demo.env` (copied from `demo.env.example`; git-ignored) and accept overrides from environment variables. They `set -euo pipefail`, print each phase, and are safe to re-run.

- **`build-push.sh [TAG]`:** `TAG` defaults to `git rev-parse --short HEAD`, with a `-dirty` suffix when the tree is dirty. Builds `linux/amd64` images from `crates/kinet-api/Dockerfile` (context `crates/kinet-api`) and `web/Dockerfile` (context repo root), tags `${DOCKERHUB_NAMESPACE}/kinet-{api,web}:${TAG}` and `:latest`, and pushes. Assumes `docker login` has been done.
- **`deploy.sh [TAG]`:**
  1. Preflight: AWS identity and region, required tools, and that both image tags exist on Docker Hub (`docker manifest inspect`).
  2. Ensure SSM secrets (§5.4).
  3. Resolve the free-tier instance type (§3.1) and the CloudFront prefix list ID.
  4. `aws cloudformation deploy` (create or update) and wait.
  5. Read the stack outputs.
  6. Roll out with `aws ssm send-command` (`AWS-RunShellScript`) on the instance, waiting for the SSM agent to come online first:
     - write `docker-compose.yml`, `powersync.yaml`, `sync-rules.yaml`, and `db-init.sql` into `/opt/kinet/`;
     - render `.env` from SSM plus the stack outputs;
     - optionally `docker login` with the Docker Hub token;
     - run `docker compose pull && docker compose up -d --remove-orphans`.
  7. Wait until `https://<AppUrl>/readyz` returns 200 through CloudFront, then print the URL and next steps. Command output and status are surfaced, and a failed rollout exits non-zero.
- **`seed.sh [--demo-data]`:** runs `kinet-api seed-admin --email $ADMIN_EMAIL --name … --password <from SSM>` via `send-command` (`docker compose exec`/`run`). It is idempotent: an already-existing admin is not a failure. With `--demo-data`, it then runs `node infra/aws/seed-demo.mjs` locally against `AppUrl`.
- **`seed-demo.mjs`:** logs in as the admin and creates demo accounts and tickets through public APIs only (the same endpoints `scripts/e2e-verify.mjs` uses):
  - One operator and one requester, with passwords generated and stored in SSM, or printed.
  - Around 10–15 tickets across all six ticket types, with comments and links, in varied statuses.
  - It skips itself if a marker ticket or the demo users already exist.
- **`verify.sh`:**
  - `curl` checks of `/healthz`, `/readyz`, and `/.well-known/jwks.json` via CloudFront.
  - Then `node scripts/e2e-verify.mjs` with `KINET_WEB_URL=KINET_API_URL=<AppUrl>` and the admin credentials from SSM. This covers PowerSync streaming through CloudFront, `/portal` isolation, and the rest of the existing checks.
  - The README notes that e2e-verify leaves test users and tickets behind.
  - It also prints a short manual browser checklist: log in at `/ops` and see the tickets sync; log in at `/portal` as the requester.
- **`teardown.sh [--yes]`:**
  1. Confirm, unless `--yes` is given.
  2. `aws cloudformation delete-stack` and wait. CloudFront disable-then-delete takes a while, and progress is shown.
  3. Delete the SSM path.
  4. Leftover check: query the Resource Groups Tagging API for anything still tagged `Project=<ProjectName>`, report it, and exit non-zero if anything billable remains.
  5. Handle the case where the stack is already gone.

### 5.8 Guide (`infra/aws/README.md`)

The guide covers:
- **Prerequisites:** AWS account, AWS CLI v2 configured, Session Manager plugin (optional, for interactive shells), Docker + buildx, a Docker Hub login to `kaitoy` (or another namespace), bash/WSL/Git Bash, `openssl`, Node.js 22.
- **Cost and free-tier notes:**
  - Legacy versus Free Plan accounts.
  - What is *not* Always Free (EC2, RDS, public IPv4 after the free 750 h/month allowance, data beyond the free allowances) and what is (CloudFront allowance, SSM standard parameters, CloudFormation, Session Manager, Budgets).
  - Recommend `BudgetEmail` and tearing down after demos.
- **Steps:** configure `demo.env`, build and push, deploy, seed, verify, retrieve the admin password, open the URL.
- **Operations:** redeploying a new tag, shell access through Session Manager (`aws ssm start-session`), viewing logs (`docker compose logs` via Session Manager), and what to do after an instance stop/start.
- **Troubleshooting:**
  - `rds.logical_replication` not applied: parameter group pending reboot.
  - `permission denied for publication` or missing `rds_replication`.
  - PowerSync TLS / CA bundle errors.
  - JWKS fetch failures.
  - CloudFront 502/504 (origin SG / prefix list, origin DNS changed).
  - Streams dropping (keepalive versus the 60 s origin timeout).
  - OOM / swap.
  - Docker Hub rate limits or private repos.
- **Teardown** and how to confirm nothing remains.

Root `README.md` gets a one-line pointer to the guide. `AGENTS.md`'s toolchain table and "files to update together" gain `infra/aws/` entries (PostgreSQL engine version, PowerSync tag, Compose plugin pin).

### 5.9 Public demo access and daily reset

**Accounts.** There are three accounts:
- The **admin** is secret: its password lives only in SSM and is used by scripts.
- The **demo operator** (role `operator`) and **demo requester** (role `requester`) are public.

Emails come from `demo.env`, defaulting to `operator@demo.kinet.invalid` and `requester@demo.kinet.invalid`. Passwords are generated once by `deploy.sh`, stored in SSM (`demo/operator-password`, `demo/requester-password`), and are *intentionally public*.

Operators and requesters cannot manage users, change passwords, or edit the ticket schema: those endpoints require `AdminUser`, and no self-service password endpoint exists. The worst a visitor can do is create, edit, or close tickets and comments, which the reset undoes.

**Login-page hint (the only app change).**
- `kinet-web` gets an opt-in, runtime-configured demo panel. `LoginPage` (in `web/src/auth/`, outside the PowerSync bundle) fetches `/demo.json` once.
- If the response is a valid JSON document like this one, it renders a panel above the form:

  ```json
  { "notice": "Public demo — data resets daily at 03:00 JST.",
    "accounts": [ { "label": "Operator", "email": "…", "password": "…" },
                  { "label": "Requester", "email": "…", "password": "…" } ] }
  ```

  The panel lists each account with a button that fills the email and password fields; it does not auto-submit.
- A `404`, network error, or invalid JSON shows nothing, so local and dev behavior is unchanged.
- `infra/nginx/default.conf` gains `location = /demo.json { try_files $uri =404; add_header Cache-Control "no-store"; }`. Without it, the SPA fallback would return `index.html` with a 200.
- On EC2, the rollout renders `/opt/kinet/demo.json` from SSM, and compose mounts it read-only into the nginx html root.
- The panel follows `DESIGN.md` (portal/auth sub-theme, shared tokens and components, accessible buttons) and gets component tests. `bundle-isolation.test.ts` must keep passing.

**Daily reset.**
- A systemd timer on EC2 (installed by the rollout, schedule `DEMO_RESET_ONCALENDAR`, default `*-*-* 03:00:00 Asia/Tokyo`) runs `/opt/kinet/demo-reset.sh`:
  1. Run `demo-reset.sql` as `kinet_app` in one transaction. It `DELETE`s (not `TRUNCATE`, so the deletes replicate to PowerSync clients) all ticket-derived rows (tickets, comments, links, ticket audit logs, and any other ticket-scoped tables found in the migrations). It also deletes every user except the admin and the two demo accounts, and revokes all refresh sessions.
  2. Run `seed-demo.mjs` inside a short-lived `node:22-alpine` container on the compose network, against `http://kinet-web` and authenticated as the admin. It re-upserts the demo operator (or uses `seed-operator`) and the demo requester (admin user API, password reset to the SSM value, re-activated), then re-creates the demo dataset.
- Schema customizations (admin-only) are not touched.
- `seed.sh --demo-data` runs the same `seed-demo.mjs` for the first seeding.
- The reset logs to the journal. A failed reset must not take the stack down.
- The README documents the reset and how to trigger it manually with `aws ssm send-command` / `systemctl start`.

## 6. Verification Strategy

- **Static (no AWS needed), run in the change:**
  - `cfn-lint infra/aws/template.yaml`
  - `shellcheck infra/aws/*.sh`
  - `docker compose -f infra/aws/docker-compose.yml config` with a sample env
  - `node --check infra/aws/seed-demo.mjs`
  - Existing repo checks if any shared file changes.
- **Local rehearsal (no AWS needed):** run `infra/aws/docker-compose.yml` against a local Postgres 17 that mimics RDS. The Postgres has `wal_level=logical`, a `kinet_master` role without superuser, a stand-in `rds_replication` role, and self-signed TLS. Run `db-init.sql`, kinet-api migrations, PowerSync replication, and `scripts/e2e-verify.mjs`. This validates the bootstrap SQL, the privilege model, the `!env` config, and the PEM rendering before spending AWS time.
- **Live AWS run (performed by the implementing agent):**
  1. Run `build-push.sh`, `deploy.sh`, `seed.sh --demo-data`, and `verify.sh`.
  2. Check through the CloudFront URL that `/demo.json` shows on the login page and that the demo operator sees synced tickets in `/ops`.
  3. Trigger one manual demo reset and re-verify.
  4. Prove teardown: run `teardown.sh` with a clean leftover check, then `deploy.sh` again so the owner is left with a running public demo. If the owner prefers, the final redeploy can be skipped.

## 7. Risks to Retire Early

1. **PowerSync streaming through CloudFront.** The origin response timeout (60 s) also applies between packets. PowerSync must emit keepalive data more often than that. Validate on the first live deploy; if it fails, request the 180 s quota or adjust the PowerSync keepalive configuration.
2. **`Authorization` forwarding** with `CachingDisabled` + `AllViewer`. If it is not forwarded, switch the default behavior to a custom zero-TTL cache policy that includes `Authorization`.
3. **PowerSync storage on the same RDS instance** (a separate database on the same server as the replication source). Confirm against PowerSync documentation or behavior. Fallback: a local `postgres:17` storage container on EC2 with a tight memory limit, documented as a trade-off.
4. **Public abuse.** Visitors can spam tickets between resets. Accepted: CloudFront's free allowance absorbs normal traffic, the budget alert covers surprises, and the daily reset limits damage.
5. **Memory pressure** on 1 GB with PowerSync (Node). Tune the limits and swap; if it is unworkable, the documented fallback is `t3.small` on Free Plan accounts (credit-funded).

## 8. Left to the Builder

Exact CloudFormation resource names and CIDRs; the Compose plugin version pin; memory limit numbers; the `.env`/PEM rendering mechanism; the demo dataset content; the send-command transport details (inline heredoc versus base64 chunks); script flag names beyond those listed; README wording and structure within §5.8.
