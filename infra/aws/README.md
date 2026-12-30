# Deploying a `kinet` Public Demo on AWS (EC2 Spot ASG + CloudFront)

This directory contains a self-contained CloudFormation template, runtime Docker Compose configuration, and bash scripts to launch a publicly reachable `kinet` demo environment on a self-healing single-node AWS Auto Scaling Group (`Desired=1`, `MixedInstancesPolicy` with Spot across `t3.micro` / `t3a.micro` / `t2.micro` by default, or On-Demand via `USE_SPOT=false`) behind CloudFront, and tear it down cleanly when finished.

## Architecture

```text
Browser (HTTPS)
   │
   ▼
Amazon CloudFront (*.cloudfront.net, or CUSTOM_DOMAIN + *.CUSTOM_DOMAIN with free us-east-1 ACM cert)
   │  HTTP :80 over IPv6 (EC2 security group restricted to CloudFront origin-facing prefix list)
   ▼
Origin ENI with a stable IPv6 address (auto-attached by EC2 UserData on every Spot replacement)
   │
   ▼
Auto Scaling Group (Desired=1, single AZ, MixedInstancesPolicy: t3.micro / t3a.micro / t2.micro Spot)
   └── Amazon EC2 (AL2023, 1 GB RAM + 2 GB swap, Docker Compose, self-bootstraps from deploy S3 bucket)
       ├── kinet-web   (Nginx reverse proxy + React SPA, 64m limit)
       ├── kinet-api   (Rust / Axum API + migrations, persistent RS256 key, 192m limit)
       │      ├── Amazon S3 (private encrypted attachment bucket, IMDSv2 via EC2 role, 1 GiB max upload, 2-day lifecycle)
       │      └── smtp-bridge (optional Rust SMTP-to-Resend HTTPS sidecar, 24m limit, enabled by SMTP_RESEND_BRIDGE=true)
       ├── powersync   (PowerSync sync service, Node heap capped, 384m limit)
       └── postgres    (PostgreSQL 17, low-memory tuned, logical replication, 256m limit)
           ├── database: kinet              (owned by kinet_app; publication: powersync)
           └── database: powersync_storage  (owned by powersync_storage)
```

### Design choices & trade-offs

- **Self-healing Spot Auto Scaling Group (`MixedInstancesPolicy`) + stable origin ENI (default):** By default (`USE_SPOT=true`), `template.yaml` runs a `MinSize=1 / MaxSize=1 / DesiredCapacity=1` Auto Scaling Group in one public subnet using `SpotAllocationStrategy: price-capacity-optimized` over `SPOT_INSTANCE_TYPES` (default: `t3.micro,t3a.micro,t2.micro`). If AWS reclaims a Spot instance, the ASG automatically launches a replacement in an available instance type. On boot, `UserData` attaches the stable origin network interface (`OriginNetworkInterface`), pulls the deployment bundle from the private `DeployBundleBucket`, runs `bootstrap.sh` to start Docker Compose, and idempotently seeds the admin and demo accounts/tickets—restoring the public demo automatically within a few minutes with zero manual intervention. Set `USE_SPOT=false` in `demo.env` to run On-Demand instead.

- **No public IPv4 address:** A public IPv4 address costs ~$3.60/month, more than the Spot instance itself, so the instance has only a free private IPv4 and public IPv6 addresses. Visitors are unaffected: browsers connect to CloudFront over IPv4 or IPv6, and only the CloudFront-to-EC2 leg is IPv6-only. The consequences are:
  - The origin ENI cannot leave its Availability Zone, so the stack runs in a single AZ. If no candidate Spot type has capacity there, the demo stays down until capacity returns or you redeploy with `USE_SPOT=false`.
  - Everything the instance reaches on the internet must support IPv6. GitHub does not, so `deploy.sh` mirrors the Docker Compose plugin through `DeployBundleBucket`. S3 in the stack's own region also works over IPv4 through a free gateway endpoint.
  - A custom `DECISION_API_BASE_URL` or `STORAGE_ENDPOINT` must point to an IPv6-capable host, and a custom `STORAGE_BUCKET` must be in the stack's region.
  - CloudFormation does not expose the ENI's public DNS name, so a small Lambda-backed custom resource looks it up during stack updates.
- **Prebuilt images from Docker Hub (`kaitoy/kinet-api`, `kaitoy/kinet-web`, `kaitoy/kinet-resend-smtp-bridge`):** A 1 GB RAM Free Tier EC2 instance cannot build Rust or Vite bundles without OOM-ing. `build-push.sh` builds `linux/amd64` images locally and pushes them; EC2 only pulls.
- **Single memory-tuned PostgreSQL 17 container on EC2 (no RDS):** Running one `postgres:17` container hosting both `kinet` and `powersync_storage` eliminates RDS costs and cuts stack provisioning/teardown time. To fit comfortably on a 1 GB `t3.micro` alongside `powersync`, `kinet-api`, and `kinet-web`, Postgres is constrained with `mem_limit: 256m`, `shm_size: 96m`, `shared_buffers=48MB`, `work_mem=2MB`, `maintenance_work_mem=32MB`, `max_connections=60`, `max_parallel_workers=2`, and `max_slot_wal_keep_size=512MB`, backed by a 2 GB `/swapfile`. The trade-off is that DB state lives on EC2 EBS (acceptable for a demo that resets daily) and shares host resources.
- **HTTPS via CloudFront (default `*.cloudfront.net` or optional custom + wildcard domain):** The Operator Workbench stores WA-SQLite in browser OPFS, which requires a secure HTTPS context, and `kinet-api` sets `Secure` on the refresh cookie (`COOKIE_SECURE=true`). Out of the box, CloudFront provides free HTTPS on `*.cloudfront.net` without a custom domain or Route 53 hosted zone. Setting `CUSTOM_DOMAIN` (e.g. `kinet-demo.kaitoy.xyz`) in `demo.env` attaches a free `us-east-1` ACM wildcard certificate (`<domain>` and `*.<domain>`) to CloudFront and sets `APP_BASE_URL=https://<domain>` on `kinet-api` while CloudFront's `Managed-AllViewer` policy forwards the `Host` header—enabling per-tenant subdomain sign-in (`https://<tenant>.<domain>/login`) with zero DNS API tokens stored on EC2 or in SSM and zero Route 53 cost. If your DNS is hosted on Cloudflare, set all three CNAME records (ACM validation, apex, and wildcard) to **DNS only (gray cloud / Proxied = Off)** because Cloudflare's Free Universal SSL only covers first-level wildcards (`*.kaitoy.xyz`), not second-level wildcards (`*.kinet-demo.kaitoy.xyz`), and skipping Cloudflare's proxy avoids double-proxying PowerSync streams.
- **Private S3 bucket for attachments (zero static credentials):** CloudFormation provisions an encrypted, public-access-blocked Amazon S3 bucket (`AttachmentBucket`) with TLS-only access and a 2-day expiration / 1-day incomplete-multipart-abort lifecycle rule. `kinet-api` authenticates through the EC2 instance role via IMDSv2 (`HttpPutResponseHopLimit: 2`), supporting up to 1 GiB chunked multipart uploads (concurrency capped at `2` to stay within `kinet-api`'s 192m memory limit).
- **No SSH keys or open port 22:** Shell access and deployments use AWS Systems Manager (SSM Run Command and Session Manager).

## AWS Spot, Free Tier & Cost Control Notes

- **Spot vs. Legacy Free Tier:**
  - **After Free Tier (or on the post-July-15-2025 $200 Free Plan credits):** Spot via ASG `MixedInstancesPolicy` (`USE_SPOT=true`, default) typically cuts EC2 compute costs by 60–70% compared to On-Demand (e.g. `t3.micro`/`t3a.micro` drops from ~$7.6/mo to ~$2.3–3.0/mo; `t3.small`/`t3a.small` drops from ~$15.2/mo to ~$4.5/mo). Note that fixed infrastructure costs—the 20 GB `gp3` EBS volume (~$1.60/mo)—are unaffected by Spot pricing. The Auto Scaling Group itself has no additional charge.
  - **Accounts on Legacy Free Tier (created before July 15, 2025, within first 12 months):** The 750 hours/month `t2.micro`/`t3.micro` EC2 Free Tier allowance applies **only to On-Demand instances**, not Spot. Set `USE_SPOT=false` in `demo.env` if you want to use your Legacy Free Tier EC2 hours.
- **Always Free components used here:** CloudFormation, CloudFront (1 TB data transfer out + 10M requests/month), SSM Parameter Store (Standard tier), SSM Session Manager / Run Command, Lambda (one short lookup per stack create or origin change), S3 gateway endpoint, and AWS Budgets (first 2 budgets).
- **Attachment storage cost guardrails:** The S3 attachment bucket expires objects after 2 days and aborts incomplete multipart uploads after 1 day; the daily reset job also purges uploaded objects and in-progress multipart uploads every night.
- **Paid components intentionally avoided:** No RDS, no NAT Gateway, no ALB/NLB, no Secrets Manager, no customer-managed KMS keys, no Route 53 hosted zones, and no CloudWatch Logs ingestion.
- **Set a cost alert:** Always configure `BUDGET_EMAIL` and `BUDGET_LIMIT_USD` in `demo.env`, and run `teardown.sh` when you no longer need the demo.

## Prerequisites

1. **AWS account & AWS CLI v2** authenticated (`aws sts get-caller-identity` succeeds).
2. **Docker Desktop / Docker Engine** with `buildx` enabled and logged into Docker Hub (`docker login`).
3. **Bash** (Linux, macOS, WSL, or Git Bash on Windows), **`openssl`**, **`curl`**, and **Node.js 26+**.
4. *(Optional)* AWS **Session Manager plugin** if you want interactive shell access (`aws ssm start-session`).

## Step-by-Step Deployment

### 1. Configure `infra/aws/demo.env`

Copy the example config (git-ignored) and edit it for your environment:

```bash
cp infra/aws/demo.env.example infra/aws/demo.env
```

Key settings in `infra/aws/demo.env`:

- `AWS_REGION` (e.g. `us-east-1`) and `AWS_PROFILE` (e.g. `default`)
- `DOCKERHUB_NAMESPACE` (e.g. `kaitoy`)
- `SPOT_INSTANCE_TYPES` (default `t3.micro,t3a.micro,t2.micro`; up to 4 comma-separated x86_64 types), `USE_SPOT` (default `true`; set `false` for On-Demand), and optional `SPOT_MAX_PRICE`
- `CUSTOM_DOMAIN` (optional, e.g. `kinet-demo.kaitoy.xyz`; leave empty for `*.cloudfront.net`) and optional `ACM_CERTIFICATE_ARN` (if reusing a pre-existing `us-east-1` ACM certificate covering both `<domain>` and `*.<domain>`)
- `BUDGET_EMAIL` and `BUDGET_LIMIT_USD` (recommended: set an alert email and a low USD cap such as `3`)

### 2. Build and push `linux/amd64` images

```bash
bash infra/aws/build-push.sh
```

This builds `crates/kinet-api/Dockerfile`, `web/Dockerfile`, and `crates/resend-smtp-bridge/Dockerfile` for `linux/amd64` and pushes `${DOCKERHUB_NAMESPACE}/kinet-api:<tag>`, `${DOCKERHUB_NAMESPACE}/kinet-web:<tag>`, and `${DOCKERHUB_NAMESPACE}/kinet-resend-smtp-bridge:<tag>` (plus `:latest`).

### 3. Provision AWS infrastructure and deploy the stack

```bash
bash infra/aws/deploy.sh
```

`deploy.sh` performs six phases:
1. Verifies AWS credentials and checks that both images exist on Docker Hub.
2. Generates strong random passwords and a persistent RSA-2048 PKCS#8 private key in SSM Parameter Store under `/<PROJECT_NAME>/` (existing parameters are preserved on redeploys).
3. Resolves regional x86_64 candidate instance types from `SPOT_INSTANCE_TYPES` (or `INSTANCE_TYPE`) and the regional CloudFront IPv6 origin-facing prefix list. When `CUSTOM_DOMAIN` is set, also ensures an issued `us-east-1` ACM certificate covering `<CUSTOM_DOMAIN>` and `*.<CUSTOM_DOMAIN>` (requesting one on first run, printing the DNS-validation CNAME, and waiting for ACM validation).
4. Deploys `infra/aws/template.yaml` via CloudFormation (dual-stack VPC, `Ec2AutoScalingGroup` with `MixedInstancesPolicy`, `OriginNetworkInterface`, `DeployBundleBucket`, `AttachmentBucket`, and CloudFront—with custom domain aliases and ACM certificate when `CUSTOM_DOMAIN` is set). Prints the two CloudFront CNAME records to add in your DNS provider when `CUSTOM_DOMAIN` is set.
5. Uploads the deployment bundle (`docker-compose.yml`, PowerSync config, PostgreSQL SQL, daily reset timer, `seed-demo.mjs`, `config.env`, `bootstrap.sh`, and the Docker Compose plugin) to `DeployBundleBucket`, triggers an ASG instance refresh automatically if `USE_SPOT` or candidate instance types changed (or the running instance has no IPv6 address), and invokes `bootstrap.sh` on the active EC2 instance via SSM Run Command to pull images, start containers, and idempotently seed admin + demo data.
6. Polls `${APP_URL}/readyz` (`https://<CUSTOM_DOMAIN>/readyz` or `https://<distribution>.cloudfront.net/readyz`) until HTTP `200`.

#### External DNS records (e.g. Cloudflare) when `CUSTOM_DOMAIN` is set

Add these three `CNAME` records once in your parent DNS zone (for example `kaitoy.xyz`)—**all with Proxy status = DNS only (gray cloud)** on Cloudflare:

| Type | Name | Target | Proxy status (Cloudflare) |
|---|---|---|---|
| `CNAME` | `_<hash>.<CUSTOM_DOMAIN>` *(printed by `deploy.sh` in Phase 3)* | `_<hash>.<id>.acm-validations.aws` *(printed by `deploy.sh`)* | **DNS only (gray cloud)** |
| `CNAME` | `<CUSTOM_DOMAIN>` *(e.g. `kinet-demo`)* | `<distribution>.cloudfront.net` *(printed by `deploy.sh` in Phase 4)* | **DNS only (gray cloud)** |
| `CNAME` | `*.<CUSTOM_DOMAIN>` *(e.g. `*.kinet-demo`)* | `<distribution>.cloudfront.net` *(printed by `deploy.sh` in Phase 4)* | **DNS only (gray cloud)** |

Once these three records exist, ACM automatically renews the wildcard certificate and CloudFront's domain remains stable across EC2 Spot replacements and Day-2 deployments.

### 4. *(Optional)* Re-seed administrator and demo data manually

`bootstrap.sh` automatically runs idempotent admin and demo seeding when `AUTO_SEED_DEMO=true` (the default). You can also re-run seeding manually at any time:

```bash
bash infra/aws/seed.sh --demo-data
```

This runs `kinet-api seed-admin` on EC2 using the SSM admin password, then runs `infra/aws/seed-demo.mjs` to create the public **Demo Operator** and **Demo Requester** accounts and 12 realistic tickets across all 6 ITSM ticket types (with comments and links).

To retrieve the secret administrator password later:

```bash
aws ssm get-parameter --name /kinet-demo/admin/password --with-decryption --query Parameter.Value --output text --region us-east-1
```

### 5. Verify the deployment end-to-end

```bash
bash infra/aws/verify.sh
```

This checks `/healthz`, `/readyz`, and `/.well-known/jwks.json` through CloudFront; when a custom domain is configured, it also verifies `/api/v1/auth/login-options` on both the apex host and `https://default.<CUSTOM_DOMAIN>` and confirms password sign-in on `https://default.<CUSTOM_DOMAIN>` without sending a `tenant` field. It then runs `scripts/e2e-verify.mjs` against the live URL (covering auth, RBAC, live PowerSync sync streaming, conflict merge, requester portal isolation, S3 attachment upload/download and chunked multipart uploads, archive search/reopen, and zero-WASM bundle isolation).

> **Note:** `scripts/e2e-verify.mjs` creates temporary test users and tickets. After running `verify.sh` on a public demo, trigger a manual demo reset (below) to restore the clean 12-ticket dataset.

## Seeded Demo Accounts & Daily Reset

- When `AUTO_SEED_DEMO=true` (the default), `bootstrap.sh` and `seed.sh --demo-data` seed the **Operator** (`operator@demo.kinet.invalid`) and **Requester** (`requester@demo.kinet.invalid`) accounts in the `default` tenant along with 12 sample tickets. Their generated passwords are stored only in SSM Parameter Store (`/<PROJECT_NAME>/demo/operator-password-v2` and `/<PROJECT_NAME>/demo/requester-password-v2`) and are not exposed on `/login`. Upgrading an older stack automatically creates the `-v2` parameters, resets both accounts, and removes the legacy unversioned parameters. Neither account has `admin` privileges (user management and schema customization remain restricted to the administrator account).
- A systemd timer (`kinet-demo-reset.timer`) on EC2 runs `/opt/kinet/demo-reset.sh` daily (default: `03:00 Asia/Tokyo`), with automatic retries on transient failures. It acquires table locks to prevent concurrent writes from racing the reset, deletes visitor-created tickets, upload sessions, attachment metadata, non-demo users (except super admins), pending sign-ups, and every tenant except `default` using `DELETE` (so PowerSync replicates the removals cleanly), purges S3 attachment objects and incomplete multipart uploads in the bucket, resets ticket sequences, and re-runs `seed-demo.mjs`.
- To trigger a manual reset immediately via SSM:

```bash
ASG_NAME=$(aws cloudformation describe-stacks --stack-name kinet-demo --region us-east-1 --query "Stacks[0].Outputs[?OutputKey=='AutoScalingGroupName'].OutputValue | [0]" --output text)
INSTANCE_ID=$(aws ec2 describe-instances --region us-east-1 --filters "Name=tag:aws:autoscaling:groupName,Values=${ASG_NAME}" "Name=instance-state-name,Values=running" --query "Reservations[0].Instances[0].InstanceId" --output text)
aws ssm send-command --region us-east-1 --instance-ids "$INSTANCE_ID" \
  --document-name AWS-RunShellScript \
  --parameters 'commands=["systemctl start kinet-demo-reset.service"]'
```

## Day-2 Operations

- **Deploy a new image tag:** Push with `bash infra/aws/build-push.sh <tag>` and roll out with `bash infra/aws/deploy.sh <tag>`. Existing SSM secrets and the `postgres_data` Docker volume on the running EC2 instance are preserved, and the S3 deploy bundle is updated so future Spot replacements boot directly onto `<tag>`.
- **Interactive shell (no SSH):** Resolve the active instance ID from `AutoScalingGroupName` (above) and run `aws ssm start-session --target <InstanceId> --region <region>`.
- **View container logs:** Inside Session Manager, run `sudo docker compose -f /opt/kinet/docker-compose.yml logs -f --tail=100`.
- **After Spot interruption:** The Auto Scaling Group automatically launches a replacement EC2 instance using an available candidate type (`price-capacity-optimized`), attaches the stable origin ENI, runs `bootstrap.sh` from `DeployBundleBucket`, and restores the seeded demo state with zero manual intervention.
- **Switching between Spot and On-Demand (or changing `SPOT_INSTANCE_TYPES` / `INSTANCE_TYPE`):** Update `demo.env` and re-run `bash infra/aws/deploy.sh`. When the running instance no longer matches the requested purchase mode or candidate types, `deploy.sh` automatically triggers an ASG Instance Refresh (`MinHealthyPercentage: 0`) while keeping the same origin address and CloudFront distribution.
- **Upgrading a stack that still uses an Elastic IP:** Re-run `bash infra/aws/deploy.sh`. The CloudFront URL stays the same, but the instance is replaced: the demo is down for several minutes and its database is re-seeded.

## Troubleshooting

- **`wal_level=logical` / replication slot errors:** Check `docker compose logs postgres` and `docker compose logs db-init` on EC2. `db-init.sql` must complete before `kinet-api` runs migrations so `kinet_app` owns the `powersync` publication and `powersync_repl` has the `REPLICATION` attribute and `SELECT` privileges.
- **Disk usage / WAL & log growth:** `postgres` caps unconsumed replication WAL via `max_slot_wal_keep_size=512MB` and `max_wal_size=256MB`, and Docker rotates container logs at `10m` × `3` files per container (configured in both `/etc/docker/daemon.json` and `infra/aws/docker-compose.yml`). Check free space on EC2 with `df -h` and replication slots via `docker compose exec postgres psql -U kinet_master -d kinet -c "SELECT slot_name, active, pg_size_pretty(pg_wal_lsn_diff(pg_current_wal_lsn(), restart_lsn)) FROM pg_replication_slots;"`.
- **CloudFront `502` or `504`:** Check that `kinet-web` is healthy on port 80 (`docker compose ps`), that `Ec2SecurityGroup` allows TCP 80 from the region's `com.amazonaws.global.ipv6.cloudfront.origin-facing` prefix list, that the CloudFront origin matches the `OriginDomainName` stack output, and that the origin ENI is attached to the running instance (`aws ec2 describe-network-interfaces --filters Name=tag:Name,Values=<PROJECT_NAME>-origin-eni`).
- **Out-of-memory (OOM) on 1 GB RAM:** Confirm the 2 GB `/swapfile` is active (`swapon --show`) and container memory limits are applied (`docker stats --no-stream`). If traffic outgrows `t3.micro`, set `INSTANCE_TYPE=t3.small` in `demo.env` for 2 GB RAM.
- **Docker Hub rate limits or private repos:** Create `/<PROJECT_NAME>/dockerhub/token` as an SSM SecureString containing a Docker Hub access token; `deploy.sh` will automatically run `docker login` on EC2.
- **AI field & link suggestions (Decision API / Jev):** Set `DECISION_API_PROVIDER` (e.g. `jev`, `microsoft`, or `gemini`) and any optional `DECISION_API_*` overrides in `infra/aws/demo.env`, then store the API key in SSM Parameter Store at `/<PROJECT_NAME>/decision-api/key` (or run `DECISION_API_KEY=<key> bash infra/aws/deploy.sh` once to upsert it into SSM). `deploy.sh` reads the key directly on EC2 into `/opt/kinet/decision.env` (`0600`).
- **Outbound email and self-service sign-up:** Set the `SMTP_*` values in `infra/aws/demo.env` and store the relay password in SSM Parameter Store at `/<PROJECT_NAME>/smtp/password` (or run `SMTP_PASSWORD=<password> bash infra/aws/deploy.sh` once to upsert it into SSM). A direct SMTP relay must be reachable over IPv6. If you use **Resend** (whose `smtp.resend.com` is IPv4-only), set `SMTP_RESEND_BRIDGE=true` alongside `SMTP_FROM_EMAIL`, optional `SMTP_FROM_NAME`, and your Resend API key in `SMTP_PASSWORD` (SSM `/<PROJECT_NAME>/smtp/password`): `bootstrap.sh` activates the local 24m Rust `smtp-bridge` sidecar (which forwards over IPv6 to `https://api.resend.com/emails`) and automatically wires `SMTP_ENABLED`, `SMTP_HOST`, `SMTP_PORT`, `SMTP_SECURITY`, and `SMTP_USERNAME`. To also let visitors create tenants, set `SIGNUP_ENABLED=true` and a `MAX_TENANTS` limit. Tenants other than `default` last only until the daily reset.
- **Sign-up CAPTCHA (Cloudflare Turnstile, hCaptcha, or Google Cloud reCAPTCHA Enterprise):** Set `CAPTCHA_PROVIDER` (e.g. `turnstile`), `CAPTCHA_SITE_KEY`, and any provider-specific options (`CAPTCHA_PROJECT_ID`, `CAPTCHA_RECAPTCHA_MODE`, `CAPTCHA_MIN_SCORE`) in `infra/aws/demo.env`, then store the secret key (or Google Cloud API key) in SSM Parameter Store at `/<PROJECT_NAME>/captcha/secret-key` (or run `CAPTCHA_SECRET_KEY=<key> bash infra/aws/deploy.sh` once to upsert it into SSM). `bootstrap.sh` reads the secret directly on EC2 into `/opt/kinet/captcha.env` (`0600`), so it survives container recreates, daily resets, and Spot replacements without being stored in the S3 deploy bundle.

## Teardown

To delete every AWS resource (Auto Scaling Group, EC2 instance, origin network interface, VPC, security group, S3 attachment and deploy-bundle buckets, CloudFront distribution, Budget) and all SSM parameters under `/<PROJECT_NAME>/`:

```bash
bash infra/aws/teardown.sh
```

Pass `--yes` to skip the interactive confirmation prompt. `teardown.sh` empties both `AttachmentBucket` and `DeployBundleBucket` (removing all objects and aborting incomplete multipart uploads), waits for CloudFormation stack deletion (typically 5–15 minutes because CloudFront disables the distribution before deleting it), deletes any deploy-managed `us-east-1` ACM certificate created by `deploy.sh` (leaving externally supplied `ACM_CERTIFICATE_ARN` certificates untouched), removes all SSM parameters, and queries the AWS Resource Groups Tagging API (including `us-east-1` when `AWS_REGION` differs) to verify zero active resources tagged `Project=<PROJECT_NAME>` remain.
