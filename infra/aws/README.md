# Deploying a `kinet` Public Demo on AWS Free Tier (EC2 + CloudFront)

This directory contains a self-contained CloudFormation template, runtime Docker Compose configuration, and bash scripts to launch a publicly reachable `kinet` demo environment on a single AWS EC2 instance (`t3.micro`) behind CloudFront within Free Tier / Always Free limits, and tear it down cleanly when finished.

## Architecture

```text
Browser (HTTPS)
   │
   ▼
Amazon CloudFront (*.cloudfront.net, Always Free tier)
   │  HTTP :80 (EC2 security group restricted to CloudFront origin-facing prefix list)
   ▼
Amazon EC2 (t3.micro / t2.micro, Amazon Linux 2023, 1 GB RAM + 2 GB swap, Docker Compose)
   ├── kinet-web   (Nginx reverse proxy + React SPA + /demo.json, 64m limit)
   ├── kinet-api   (Rust / Axum API + migrations, persistent RS256 key, 192m limit)
   │      └── Amazon S3 (private encrypted attachment bucket, IMDSv2 via EC2 role, 1 GiB max upload, 2-day lifecycle)
   ├── powersync   (PowerSync sync service, Node heap capped, 384m limit)
   └── postgres    (PostgreSQL 17, low-memory tuned, logical replication, 256m limit)
       ├── database: kinet              (owned by kinet_app; publication: powersync)
       └── database: powersync_storage  (owned by powersync_storage)
```

### Design choices & trade-offs

- **Prebuilt images from Docker Hub (`kaitoy/kinet-api`, `kaitoy/kinet-web`):** A 1 GB RAM Free Tier EC2 instance cannot build Rust or Vite bundles without OOM-ing. `build-push.sh` builds `linux/amd64` images locally and pushes them; EC2 only pulls.
- **Single memory-tuned PostgreSQL 17 container on EC2 (no RDS):** Running one `postgres:17` container hosting both `kinet` and `powersync_storage` eliminates RDS costs and cuts stack provisioning/teardown time. To fit comfortably on a 1 GB `t3.micro` alongside `powersync`, `kinet-api`, and `kinet-web`, Postgres is constrained with `mem_limit: 256m`, `shm_size: 96m`, `shared_buffers=48MB`, `work_mem=2MB`, `maintenance_work_mem=32MB`, `max_connections=60`, `max_parallel_workers=2`, and `max_slot_wal_keep_size=512MB`, backed by a 2 GB `/swapfile`. The trade-off is that DB state lives on EC2 EBS (acceptable for a demo that resets daily) and shares host resources.
- **HTTPS via CloudFront without a custom domain:** The Operator Workbench stores WA-SQLite in browser OPFS, which requires a secure HTTPS context, and `kinet-api` sets `Secure` on the refresh cookie (`COOKIE_SECURE=true`). CloudFront provides HTTPS on `*.cloudfront.net` inside the Always Free allowance without requiring a custom domain or Route 53 hosted zone.
- **Private S3 bucket for attachments (zero static credentials):** CloudFormation provisions an encrypted, public-access-blocked Amazon S3 bucket (`AttachmentBucket`) with TLS-only access and a 2-day expiration / 1-day incomplete-multipart-abort lifecycle rule. `kinet-api` authenticates through the EC2 instance role via IMDSv2 (`HttpPutResponseHopLimit: 2`), supporting up to 1 GiB chunked multipart uploads (concurrency capped at `2` to stay within `kinet-api`'s 192m memory limit).
- **No SSH keys or open port 22:** Shell access and deployments use AWS Systems Manager (SSM Run Command and Session Manager).

## AWS Free Tier & Cost Control Notes

AWS updated its Free Tier program on **July 15, 2025**:

- **Accounts created on or after July 15, 2025 (Free Plan):** Receive up to $200 in Free Plan credits valid for 6 months. `t3.micro` / `t2.micro` EC2 instances are eligible, and running PostgreSQL inside Docker Compose avoids separate RDS hourly/storage charges.
- **Accounts created before July 15, 2025 (Legacy Free Tier):** Receive 750 hours/month of `t2.micro` (or `t3.micro` where `t2.micro` is unavailable) EC2 + 30 GB EBS + 5 GB S3 Standard storage for 12 months.
- **Always Free components used here:** CloudFormation, CloudFront (1 TB data transfer out + 10M requests/month), SSM Parameter Store (Standard tier), SSM Session Manager / Run Command, and AWS Budgets (first 2 budgets).
- **Attachment storage cost guardrails:** The S3 attachment bucket expires objects after 2 days and aborts incomplete multipart uploads after 1 day; the daily reset job also purges uploaded objects and in-progress multipart uploads every night.
- **Paid components intentionally avoided:** No RDS, no NAT Gateway, no ALB/NLB, no Secrets Manager, no customer-managed KMS keys, no Route 53 hosted zones, no Elastic IPs, and no CloudWatch Logs ingestion.
- **Watch out for public IPv4 charges:** Once your free 750 hours/month EC2 public IPv4 allowance (or Free Plan credits) expires, an EC2 public IPv4 address costs ~$3.60/month. Always configure `BUDGET_EMAIL` and `BUDGET_LIMIT_USD` in `demo.env`, and run `teardown.sh` when you no longer need the demo.

## Prerequisites

1. **AWS account & AWS CLI v2** authenticated (`aws sts get-caller-identity` succeeds).
2. **Docker Desktop / Docker Engine** with `buildx` enabled and logged into Docker Hub (`docker login`).
3. **Bash** (Linux, macOS, WSL, or Git Bash on Windows), **`openssl`**, **`curl`**, and **Node.js 22+**.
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
- `BUDGET_EMAIL` and `BUDGET_LIMIT_USD` (recommended: set an alert email and a low USD cap such as `3`)

### 2. Build and push `linux/amd64` images

```bash
bash infra/aws/build-push.sh
```

This builds `crates/kinet-api/Dockerfile` and `web/Dockerfile` for `linux/amd64` and pushes `${DOCKERHUB_NAMESPACE}/kinet-api:<tag>` and `${DOCKERHUB_NAMESPACE}/kinet-web:<tag>` (plus `:latest`).

### 3. Provision AWS infrastructure and deploy the stack

```bash
bash infra/aws/deploy.sh
```

`deploy.sh` performs six phases:
1. Verifies AWS credentials and checks that both images exist on Docker Hub.
2. Generates strong random passwords and a persistent RSA-2048 PKCS#8 private key in SSM Parameter Store under `/<PROJECT_NAME>/` (existing parameters are preserved on redeploys).
3. Resolves a Free-Tier-eligible x86_64 EC2 instance type and the regional CloudFront origin-facing prefix list.
4. Deploys `infra/aws/template.yaml` via CloudFormation (including the private `AttachmentBucket` S3 bucket and EC2 instance role permissions).
5. Sends the Compose files, PowerSync config, PostgreSQL bootstrap/reset SQL, and daily reset systemd timer to EC2 via SSM Run Command, renders `/opt/kinet/.env` (`0600`, including `STORAGE_BUCKET`, `STORAGE_REGION`, `ATTACHMENT_MAX_BYTES=1073741824`, and `ATTACHMENT_UPLOAD_CONCURRENCY=2`), `/opt/kinet/jwt.env` (`0600`), `/opt/kinet/decision.env` (`0600`), `/opt/kinet/storage.env` (`0600`), and `/opt/kinet/demo.json` (`0644`), and runs `docker compose up -d`.
6. Polls `https://<distribution>.cloudfront.net/readyz` until HTTP `200`.

### 4. Seed the administrator and public demo data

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

This checks `/healthz`, `/readyz`, `/.well-known/jwks.json`, and `/demo.json` through CloudFront, then runs `scripts/e2e-verify.mjs` against the CloudFront URL (covering auth, RBAC, live PowerSync sync streaming, conflict merge, requester portal isolation, S3 attachment upload/download and chunked multipart uploads, archive search/reopen, and zero-WASM bundle isolation).

> **Note:** `scripts/e2e-verify.mjs` creates temporary test users and tickets. After running `verify.sh` on a public demo, trigger a manual demo reset (below) to restore the clean 12-ticket dataset.

## Public Demo Accounts & Daily Reset

- The login page (`/login`) fetches `/demo.json` and displays one-click **Use** buttons for the **Operator** (`operator@demo.kinet.invalid`) and **Requester** (`requester@demo.kinet.invalid`) accounts. Neither account has `admin` privileges (user management and schema customization remain restricted to the secret admin account).
- A systemd timer (`kinet-demo-reset.timer`) on EC2 runs `/opt/kinet/demo-reset.sh` daily (default: `03:00 Asia/Tokyo`). It deletes visitor-created tickets, upload sessions, attachment metadata, and non-demo users using `DELETE` (so PowerSync replicates the removals cleanly), purges S3 attachment objects and incomplete multipart uploads in the bucket, resets ticket sequences, and re-runs `seed-demo.mjs`.
- To trigger a manual reset immediately via SSM:

```bash
INSTANCE_ID=$(aws cloudformation describe-stacks --stack-name kinet-demo --region us-east-1 --query "Stacks[0].Outputs[?OutputKey=='InstanceId'].OutputValue | [0]" --output text)
aws ssm send-command --region us-east-1 --instance-ids "$INSTANCE_ID" \
  --document-name AWS-RunShellScript \
  --parameters 'commands=["systemctl start kinet-demo-reset.service"]'
```

## Day-2 Operations

- **Deploy a new image tag:** Push with `bash infra/aws/build-push.sh <tag>` and roll out with `bash infra/aws/deploy.sh <tag>`. Existing SSM secrets and the `postgres_data` Docker volume are preserved.
- **Interactive shell (no SSH):** `aws ssm start-session --target <InstanceId> --region <region>`
- **View container logs:** Inside Session Manager, run `sudo docker compose -f /opt/kinet/docker-compose.yml logs -f --tail=100`.
- **After stopping/starting EC2:** Stopping and starting EC2 assigns a new public DNS name, which breaks the CloudFront origin until updated. Re-run `bash infra/aws/deploy.sh` to update the CloudFront origin automatically.

## Troubleshooting

- **`wal_level=logical` / replication slot errors:** Check `docker compose logs postgres` and `docker compose logs db-init` on EC2. `db-init.sql` must complete before `kinet-api` runs migrations so `kinet_app` owns the `powersync` publication and `powersync_repl` has the `REPLICATION` attribute and `SELECT` privileges.
- **Disk usage / WAL growth:** `postgres` caps unconsumed replication WAL via `max_slot_wal_keep_size=512MB` and `max_wal_size=256MB`. Check free space on EC2 with `df -h` and replication slots via `docker compose exec postgres psql -U kinet_master -d kinet -c "SELECT slot_name, active, pg_size_pretty(pg_wal_lsn_diff(pg_current_wal_lsn(), restart_lsn)) FROM pg_replication_slots;"`.
- **CloudFront `502` or `504`:** Check that `kinet-web` is healthy on port 80 (`docker compose ps`), that `Ec2SecurityGroup` allows TCP 80 from the region's `com.amazonaws.global.cloudfront.origin-facing` prefix list, and that the CloudFront origin matches the current `Ec2Instance.PublicDnsName`.
- **Out-of-memory (OOM) on 1 GB RAM:** Confirm the 2 GB `/swapfile` is active (`swapon --show`) and container memory limits are applied (`docker stats --no-stream`). If traffic outgrows `t3.micro`, set `INSTANCE_TYPE=t3.small` in `demo.env` for 2 GB RAM.
- **Docker Hub rate limits or private repos:** Create `/<PROJECT_NAME>/dockerhub/token` as an SSM SecureString containing a Docker Hub access token; `deploy.sh` will automatically run `docker login` on EC2.
- **AI field & link suggestions (Decision API / Jev):** Set `DECISION_API_PROVIDER` (e.g. `jev`, `microsoft`, or `gemini`) and any optional `DECISION_API_*` overrides in `infra/aws/demo.env`, then store the API key in SSM Parameter Store at `/<PROJECT_NAME>/decision-api/key` (or run `DECISION_API_KEY=<key> bash infra/aws/deploy.sh` once to upsert it into SSM). `deploy.sh` reads the key directly on EC2 into `/opt/kinet/decision.env` (`0600`).

## Teardown

To delete every AWS resource (EC2, VPC, security group, CloudFront distribution, Budget) and all SSM parameters under `/<PROJECT_NAME>/`:

```bash
bash infra/aws/teardown.sh
```

Pass `--yes` to skip the interactive confirmation prompt. `teardown.sh` empties `AttachmentBucket` (removing all objects and aborting incomplete multipart uploads), waits for CloudFormation stack deletion (typically 5–15 minutes because CloudFront disables the distribution before deleting it), removes all SSM parameters, and queries the AWS Resource Groups Tagging API to verify zero resources tagged `Project=<PROJECT_NAME>` remain.
