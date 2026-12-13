# Deploying a `kinet` Public Demo on AWS Free Tier (EC2 + RDS + CloudFront)

This directory contains a self-contained CloudFormation template, runtime Docker Compose configuration, and bash scripts to launch a publicly reachable `kinet` demo environment on AWS within Free Tier / Always Free limits, and tear it down cleanly when finished.

## Architecture

```text
Browser (HTTPS)
   │
   ▼
Amazon CloudFront (*.cloudfront.net, Always Free tier)
   │  HTTP :80 (EC2 security group restricted to CloudFront origin-facing prefix list)
   ▼
Amazon EC2 (t3.micro / t2.micro, Amazon Linux 2023, 2 GB swap, Docker Compose)
   ├── kinet-web   (Nginx reverse proxy + React SPA + /demo.json)
   ├── kinet-api   (Rust / Axum API + migrations, persistent RS256 key)
   └── powersync   (PowerSync sync service, Node heap capped)
   │  TLS verify-full :5432 (RDS SG restricted to EC2 SG only, not publicly accessible)
   ▼
Amazon RDS for PostgreSQL 17 (db.t4g.micro, Single-AZ, 20 GB gp2, logical replication)
   ├── database: kinet              (owned by kinet_app; publication: powersync)
   └── database: powersync_storage  (owned by powersync_storage)
```

### Design choices & trade-offs

- **Prebuilt images from Docker Hub (`kaitoy/kinet-api`, `kaitoy/kinet-web`):** A 1 GB RAM Free Tier EC2 instance cannot build Rust or Vite bundles without OOM-ing. `build-push.sh` builds `linux/amd64` images locally and pushes them; EC2 only pulls.
- **PowerSync bucket storage on the same RDS instance:** Hosting `powersync_storage` as a second logical database on the Single-AZ RDS instance avoids running a local PostgreSQL container on the 1 GB EC2 host. The trade-off is sharing RDS IOPS and connections with the primary `kinet` database, which is fine for demo workloads.
- **HTTPS via CloudFront without a custom domain:** The Operator Workbench stores WA-SQLite in browser OPFS, which requires a secure HTTPS context, and `kinet-api` sets `Secure` on the refresh cookie (`COOKIE_SECURE=true`). CloudFront provides HTTPS on `*.cloudfront.net` inside the Always Free allowance without requiring a custom domain or Route 53 hosted zone.
- **No SSH keys or open port 22:** Shell access and deployments use AWS Systems Manager (SSM Run Command and Session Manager).

## AWS Free Tier & Cost Control Notes

AWS updated its Free Tier program on **July 15, 2025**:

- **Accounts created on or after July 15, 2025 (Free Plan):** Receive up to $200 in Free Plan credits valid for 6 months. `t3.micro` / `t2.micro` EC2 and Single-AZ `db.t4g.micro` / `db.t3.micro` RDS PostgreSQL 17 are eligible.
- **Accounts created before July 15, 2025 (Legacy Free Tier):** Receive 750 hours/month of `t2.micro` (or `t3.micro` where `t2.micro` is unavailable) EC2 and 750 hours/month of Single-AZ `db.t3.micro` / `db.t4g.micro` RDS + 20 GB storage for 12 months.
- **Always Free components used here:** CloudFormation, CloudFront (1 TB data transfer out + 10M requests/month), SSM Parameter Store (Standard tier), SSM Session Manager / Run Command, and AWS Budgets (first 2 budgets).
- **Paid components intentionally avoided:** No NAT Gateway, no ALB/NLB, no Secrets Manager, no customer-managed KMS keys, no Route 53 hosted zones, no Elastic IPs, no CloudWatch Logs ingestion, no Performance Insights, and no RDS final snapshots.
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
3. Resolves a Free-Tier-eligible x86_64 EC2 instance type, the regional CloudFront origin-facing prefix list, and the latest RDS PostgreSQL 17 minor version.
4. Deploys `infra/aws/template.yaml` via CloudFormation.
5. Sends the Compose files, PowerSync config, RDS bootstrap/reset SQL, and daily reset systemd timer to EC2 via SSM Run Command, renders `/opt/kinet/.env` (`0600`), `/opt/kinet/jwt.env` (`0600`), `/opt/kinet/decision.env` (`0600`), and `/opt/kinet/demo.json` (`0644`), and runs `docker compose up -d`.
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

This checks `/healthz`, `/readyz`, `/.well-known/jwks.json`, and `/demo.json` through CloudFront, then runs `scripts/e2e-verify.mjs` against the CloudFront URL (covering auth, RBAC, live PowerSync sync streaming, conflict merge, requester portal isolation, archive search/reopen, and zero-WASM bundle isolation).

> **Note:** `scripts/e2e-verify.mjs` creates temporary test users and tickets. After running `verify.sh` on a public demo, trigger a manual demo reset (below) to restore the clean 12-ticket dataset.

## Public Demo Accounts & Daily Reset

- The login page (`/login`) fetches `/demo.json` and displays one-click **Use** buttons for the **Operator** (`operator@demo.kinet.invalid`) and **Requester** (`requester@demo.kinet.invalid`) accounts. Neither account has `admin` privileges (user management and schema customization remain restricted to the secret admin account).
- A systemd timer (`kinet-demo-reset.timer`) on EC2 runs `/opt/kinet/demo-reset.sh` daily (default: `03:00 Asia/Tokyo`). It deletes visitor-created tickets and non-demo users using `DELETE` (so PowerSync replicates the removals cleanly), resets ticket sequences, and re-runs `seed-demo.mjs`.
- To trigger a manual reset immediately via SSM:

```bash
INSTANCE_ID=$(aws cloudformation describe-stacks --stack-name kinet-demo --region us-east-1 --query "Stacks[0].Outputs[?OutputKey=='InstanceId'].OutputValue | [0]" --output text)
aws ssm send-command --region us-east-1 --instance-ids "$INSTANCE_ID" \
  --document-name AWS-RunShellScript \
  --parameters 'commands=["systemctl start kinet-demo-reset.service"]'
```

## Day-2 Operations

- **Deploy a new image tag:** Push with `bash infra/aws/build-push.sh <tag>` and roll out with `bash infra/aws/deploy.sh <tag>`. Existing SSM secrets and RDS data are preserved.
- **Interactive shell (no SSH):** `aws ssm start-session --target <InstanceId> --region <region>`
- **View container logs:** Inside Session Manager, run `sudo docker compose -f /opt/kinet/docker-compose.yml logs -f --tail=100`.
- **After stopping/starting EC2:** Stopping and starting EC2 assigns a new public DNS name, which breaks the CloudFront origin until updated. Re-run `bash infra/aws/deploy.sh` to update the CloudFront origin automatically.

## Troubleshooting

- **`rds.logical_replication` not enabled / PowerSync cannot create replication slot:** Confirm the RDS instance parameter group status is `in-sync` (not `pending-reboot`). CloudFormation attaches `DbParameterGroup` on creation, so a fresh stack should be `in-sync` immediately; if modified later, reboot the RDS instance.
- **`permission denied for publication` or `rds_replication` errors:** Check `docker compose logs db-init` on EC2. `db-init.sql` must complete before `kinet-api` runs migrations so `kinet_app` owns the `powersync` publication and `powersync_repl` has `rds_replication` + `SELECT` privileges.
- **PowerSync TLS / CA certificate errors:** Verify `/opt/kinet/certs/global-bundle.pem` exists and is non-empty on EC2, and that `PGSSLROOTCERT` and `NODE_EXTRA_CA_CERTS` point to `/certs/global-bundle.pem`.
- **CloudFront `502` or `504`:** Check that `kinet-web` is healthy on port 80 (`docker compose ps`), that `Ec2SecurityGroup` allows TCP 80 from the region's `com.amazonaws.global.cloudfront.origin-facing` prefix list, and that the CloudFront origin matches the current `Ec2Instance.PublicDnsName`.
- **Out-of-memory (OOM) on 1 GB RAM:** Confirm the 2 GB `/swapfile` is active (`swapon --show`) and container memory limits are applied (`docker stats --no-stream`). On Free Plan accounts with credits, you can set `INSTANCE_TYPE=t3.small` in `demo.env`.
- **Docker Hub rate limits or private repos:** Create `/<PROJECT_NAME>/dockerhub/token` as an SSM SecureString containing a Docker Hub access token; `deploy.sh` will automatically run `docker login` on EC2.
- **AI field & link suggestions (Decision API / Jev):** Set `DECISION_API_PROVIDER` (e.g. `jev`, `microsoft`, or `gemini`) and any optional `DECISION_API_*` overrides in `infra/aws/demo.env`, then store the API key in SSM Parameter Store at `/<PROJECT_NAME>/decision-api/key` (or run `DECISION_API_KEY=<key> bash infra/aws/deploy.sh` once to upsert it into SSM). `deploy.sh` reads the key directly on EC2 into `/opt/kinet/decision.env` (`0600`).

## Teardown

To delete every AWS resource (EC2, RDS, VPC, security groups, parameter groups, CloudFront distribution, Budget) and all SSM parameters under `/<PROJECT_NAME>/`:

```bash
bash infra/aws/teardown.sh
```

Pass `--yes` to skip the interactive confirmation prompt. `teardown.sh` waits for CloudFormation stack deletion (typically 10–20 minutes because CloudFront disables the distribution before deleting it), removes all SSM parameters, and queries the AWS Resource Groups Tagging API to verify zero resources tagged `Project=<PROJECT_NAME>` remain.
