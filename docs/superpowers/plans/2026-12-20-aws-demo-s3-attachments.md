# AWS Demo S3 Attachment Storage Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Provision a CloudFormation-managed Amazon S3 bucket for ticket and comment attachments (up to 1 GiB, 2-day lifecycle) in the AWS Free Tier demo stack, wired end-to-end through EC2 IMDSv2, deployment, daily reset, teardown, and bilingual docs.

**Architecture:** `infra/aws/template.yaml` creates a private encrypted S3 bucket (`AttachmentBucket`) with TLS enforcement and a 2-day expiration / 1-day multipart abort lifecycle rule, grants least-privilege S3 permissions to `Ec2Role`, and bumps `Ec2Instance.MetadataOptions.HttpPutResponseHopLimit` to `2` so the containerized `kinet-api` fetches IAM credentials over IMDSv2 without static keys. `deploy.sh`, `demo-reset.sh`, `demo-reset.sql`, and `teardown.sh` wire the bucket into `/opt/kinet/.env`, purge objects and multipart sessions on daily reset, and empty the bucket before stack deletion.

**Tech Stack:** AWS CloudFormation (YAML), Bash, Docker Compose, PostgreSQL SQL, AWS CLI v2, Docusaurus (`website/`).

**Spec:** `docs/superpowers/specs/2026-12-20-aws-demo-s3-attachments-design.md`

## Global Constraints

- Attachment size limit default in the AWS demo stack: `1073741824` bytes (1 GiB).
- Attachment upload concurrency default in the AWS demo stack: `2` (sized for `kinet-api`'s `192m` memory limit on `t3.micro`).
- S3 bucket lifecycle: `ExpirationInDays: 2`, `AbortIncompleteMultipartUpload.DaysAfterInitiation: 1`.
- Zero static AWS credentials in the default configuration: `kinet-api` authenticates via `Ec2Role` over IMDSv2 (`HttpTokens: required`, `HttpPutResponseHopLimit: 2`).
- Do not modify `crates/kinet-api`, `web/`, or the git-ignored `infra/aws/demo.env`.
- All documentation, code comments, and commit messages in English, except Japanese manual updates under `website/i18n/ja/`.

## Review Focus

- **Container IMDSv2 hop limit:** Without `HttpPutResponseHopLimit: 2` on `Ec2Instance.MetadataOptions`, `kinet-api` inside the Docker bridge network cannot obtain IMDSv2 tokens and every upload fails with credential errors.
- **Non-cascading FK on `attachment_upload_sessions`:** `0008_attachment_upload_sessions.sql` defines `ticket_id REFERENCES tickets(id)` and `uploaded_by REFERENCES users(id)` without `ON DELETE CASCADE`; `demo-reset.sql` must delete `attachment_upload_sessions` before `tickets` or daily reset fails whenever any upload session exists.
- **Incomplete multipart uploads blocking bucket deletion:** S3 rejects `DeleteBucket` if either objects or in-progress multipart uploads remain; `teardown.sh` (and `demo-reset.sh`) must both remove objects and abort all multipart uploads.
- **Backwards-compatible teardown on legacy stacks:** Older stacks deployed before this change lack the `AttachmentBucketName` output; `teardown.sh` must skip bucket cleanup cleanly when the output is absent or the bucket is already deleted.
- **Optional external bucket overrides in `demo.env`:** If a user sets `STORAGE_BUCKET` (and optionally `STORAGE_ENDPOINT` / `STORAGE_REGION` / credentials) in `demo.env`, `deploy.sh` must honor those overrides instead of forcing the stack output, and `demo-reset.sh` must pass `--endpoint-url` when `STORAGE_ENDPOINT` is non-empty.

---

### Task 1: Provision S3 Bucket, Bucket Policy, IAM Permissions, and IMDSv2 Hop Limit in CloudFormation

**Files:**
- Modify: `infra/aws/template.yaml`

**Interfaces:**
- Produces: CloudFormation stack output `AttachmentBucketName` (String, physical S3 bucket name) and `Ec2Role` permissions on `AttachmentBucket` (`s3:ListBucket`, `s3:ListBucketMultipartUploads`, `s3:GetObject`, `s3:PutObject`, `s3:DeleteObject`, `s3:AbortMultipartUpload`, `s3:ListMultipartUploadParts`).

- [ ] **Step 1: Update `infra/aws/template.yaml` description and `Ec2Instance.MetadataOptions`**

Update the top-level `Description` to mention the S3 attachment bucket, and set `HttpPutResponseHopLimit: 2` under `Ec2Instance.Properties.MetadataOptions` (preserving `HttpTokens: required` and `HttpEndpoint: enabled`).

- [ ] **Step 2: Add `AttachmentBucket` and `AttachmentBucketPolicy` resources and `AttachmentBucketName` output**

Add under `Resources`:
- `AttachmentBucket` (`AWS::S3::Bucket`):
  - `BucketEncryption.ServerSideEncryptionConfiguration`: `SSEAlgorithm: AES256`
  - `PublicAccessBlockConfiguration`: `BlockPublicAcls: true`, `BlockPublicPolicy: true`, `IgnorePublicAcls: true`, `RestrictPublicBuckets: true`
  - `LifecycleConfiguration.Rules`: single `Enabled` rule `ExpireDemoAttachments` with `ExpirationInDays: 2` and `AbortIncompleteMultipartUpload.DaysAfterInitiation: 1`
  - `Tags`: `Name: !Sub '${ProjectName}-attachments'`, `Project: !Ref ProjectName`
- `AttachmentBucketPolicy` (`AWS::S3::BucketPolicy`):
  - `Bucket: !Ref AttachmentBucket`
  - Deny `s3:*` for `Principal: '*'` on `!GetAtt AttachmentBucket.Arn` and `!Sub '${AttachmentBucket.Arn}/*'` when `Bool: { 'aws:SecureTransport': 'false' }`.

Add inline policy `AccessAttachmentBucket` to `Ec2Role.Properties.Policies`:
- Bucket ARN (`!GetAtt AttachmentBucket.Arn`): `s3:ListBucket`, `s3:ListBucketMultipartUploads`.
- Object ARN (`!Sub '${AttachmentBucket.Arn}/*'`): `s3:GetObject`, `s3:PutObject`, `s3:DeleteObject`, `s3:AbortMultipartUpload`, `s3:ListMultipartUploadParts`.

Add under `Outputs`:
- `AttachmentBucketName` with `Value: !Ref AttachmentBucket`.

- [ ] **Step 3: Validate `infra/aws/template.yaml` syntax and required properties**

Run a verification command checking YAML parsing (supporting CloudFormation intrinsic tags `!Ref`, `!Sub`, `!GetAtt`, `!Not`, `!Equals`, `!Select`, `!GetAZs`) and asserting:
- `Ec2Instance.Properties.MetadataOptions.HttpPutResponseHopLimit == 2`
- `AttachmentBucket` has all 4 public access block flags `true`, `ExpirationInDays == 2`, `DaysAfterInitiation == 1`, and `Project` tag
- `AttachmentBucketPolicy` denies `aws:SecureTransport: 'false'`
- `Ec2Role` includes `AccessAttachmentBucket` with all 7 S3 actions
- `Outputs.AttachmentBucketName` exists

Expected: PASS (exit code 0, all assertions hold).

- [ ] **Step 4: Commit Task 1**

```bash
git add infra/aws/template.yaml
git commit -m "feat(aws): add S3 attachment bucket and IMDSv2 container access to demo stack"
```

---

### Task 2: Wire S3 Storage and Attachment Limits into `lib.sh`, `demo.env.example`, `docker-compose.yml`, and `deploy.sh`

**Files:**
- Modify: `infra/aws/lib.sh`
- Modify: `infra/aws/demo.env.example`
- Modify: `infra/aws/docker-compose.yml`
- Modify: `infra/aws/deploy.sh`

**Interfaces:**
- Consumes: CloudFormation output `AttachmentBucketName` from Task 1.
- Produces: `/opt/kinet/.env` keys `STORAGE_ENDPOINT`, `STORAGE_BUCKET`, `STORAGE_REGION`, `STORAGE_ACCESS_KEY_ID`, `STORAGE_SECRET_ACCESS_KEY`, `ATTACHMENT_MAX_BYTES`, `ATTACHMENT_UPLOAD_CONCURRENCY`, consumed by `infra/aws/docker-compose.yml` and `infra/aws/demo-reset.sh`.

- [ ] **Step 1: Update `infra/aws/lib.sh` defaults in `load_demo_env`**

Export defaults:
- `STORAGE_ENDPOINT="${STORAGE_ENDPOINT:-}"`
- `STORAGE_BUCKET="${STORAGE_BUCKET:-}"`
- `STORAGE_REGION="${STORAGE_REGION:-}"`
- `STORAGE_ACCESS_KEY_ID="${STORAGE_ACCESS_KEY_ID:-}"`
- `STORAGE_SECRET_ACCESS_KEY="${STORAGE_SECRET_ACCESS_KEY:-}"`
- `ATTACHMENT_MAX_BYTES="${ATTACHMENT_MAX_BYTES:-1073741824}"`
- `ATTACHMENT_UPLOAD_CONCURRENCY="${ATTACHMENT_UPLOAD_CONCURRENCY:-2}"`

- [ ] **Step 2: Document optional overrides in `infra/aws/demo.env.example`**

Add a commented S3 attachment section showing `STORAGE_BUCKET=` (leave empty to use the CloudFormation-managed S3 bucket), `STORAGE_ENDPOINT=`, `STORAGE_REGION=`, `STORAGE_ACCESS_KEY_ID=`, `STORAGE_SECRET_ACCESS_KEY=`, `ATTACHMENT_MAX_BYTES=1073741824`, and `ATTACHMENT_UPLOAD_CONCURRENCY=2`.

- [ ] **Step 3: Update defaults in `infra/aws/docker-compose.yml`**

Set `ATTACHMENT_MAX_BYTES: "${ATTACHMENT_MAX_BYTES:-1073741824}"` and `ATTACHMENT_UPLOAD_CONCURRENCY: "${ATTACHMENT_UPLOAD_CONCURRENCY:-2}"` under `services.kinet-api.environment`.

- [ ] **Step 4: Update `infra/aws/deploy.sh` to resolve and render storage settings into `/opt/kinet/.env`**

After `cloudformation deploy`:
- Resolve `EFFECTIVE_STORAGE_BUCKET="${STORAGE_BUCKET:-$(get_stack_output AttachmentBucketName)}"` and `EFFECTIVE_STORAGE_REGION="${STORAGE_REGION:-${AWS_REGION}}"`.
- Log `AttachmentBucket=${EFFECTIVE_STORAGE_BUCKET}`.
- Pass `STORAGE_ENDPOINT`, `STORAGE_BUCKET="${EFFECTIVE_STORAGE_BUCKET}"`, `STORAGE_REGION="${EFFECTIVE_STORAGE_REGION}"`, `STORAGE_ACCESS_KEY_ID`, `STORAGE_SECRET_ACCESS_KEY`, `ATTACHMENT_MAX_BYTES`, and `ATTACHMENT_UPLOAD_CONCURRENCY` into the remote rollout script and append all 7 keys to `env_lines` written into `/opt/kinet/.env` (`0600`).

- [ ] **Step 5: Verify shell syntax, Compose interpolation, and env defaults**

Run:
1. `bash -n infra/aws/lib.sh infra/aws/deploy.sh`
2. `bash -c 'source infra/aws/lib.sh; DEMO_ENV_FILE=/dev/null load_demo_env; printf "%s %s\n" "$ATTACHMENT_MAX_BYTES" "$ATTACHMENT_UPLOAD_CONCURRENCY"'` -> Expected: `1073741824 2`
3. `docker compose -f infra/aws/docker-compose.yml config` with placeholder env vars -> Expected: exit 0, rendered `kinet-api` environment contains `STORAGE_BUCKET`, `STORAGE_REGION`, `ATTACHMENT_MAX_BYTES: "1073741824"`, `ATTACHMENT_UPLOAD_CONCURRENCY: "2"`.

- [ ] **Step 6: Commit Task 2**

```bash
git add infra/aws/lib.sh infra/aws/demo.env.example infra/aws/docker-compose.yml infra/aws/deploy.sh
git commit -m "feat(aws): wire S3 attachment bucket and limits into demo deploy"
```

---

### Task 3: Clean Up Upload Sessions and S3 Objects in Daily Reset and Stack Teardown

**Files:**
- Modify: `infra/aws/demo-reset.sql`
- Modify: `infra/aws/demo-reset.sh`
- Modify: `infra/aws/teardown.sh`

**Interfaces:**
- Consumes: `/opt/kinet/.env` (`STORAGE_BUCKET`, `STORAGE_REGION`, `STORAGE_ENDPOINT`, `STORAGE_ACCESS_KEY_ID`, `STORAGE_SECRET_ACCESS_KEY`) in `demo-reset.sh`, and CloudFormation output `AttachmentBucketName` in `teardown.sh`.
- Produces: Clean DB + empty S3 bucket on daily reset; empty S3 bucket prior to `cloudformation delete-stack` on teardown.

- [ ] **Step 1: Update `infra/aws/demo-reset.sql`**

Add `DELETE FROM attachment_upload_sessions;` immediately before `DELETE FROM ticket_attachments;` and update the comment above `DELETE FROM ticket_attachments;` to explain that `demo-reset.sh` purges objects and incomplete multipart uploads in `STORAGE_BUCKET` (with the bucket's 2-day lifecycle rule as a safety net).

- [ ] **Step 2: Update `infra/aws/demo-reset.sh` to purge S3 objects and abort multipart uploads**

After step 1 (SQL reset) and before step 2 (re-seeding), if `${STORAGE_BUCKET:-}` is non-empty:
- Build `AWS_ARGS=(--region "${STORAGE_REGION:-us-east-1}")` and append `--endpoint-url "${STORAGE_ENDPOINT}"` when `${STORAGE_ENDPOINT:-}` is non-empty.
- Scope optional static credentials (`AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY`) only when `${STORAGE_ACCESS_KEY_ID:-}` is non-empty, leaving IMDSv2 active by default.
- Run `aws "${AWS_ARGS[@]}" s3 rm "s3://${STORAGE_BUCKET}" --recursive`.
- Abort any in-progress multipart uploads by querying `aws "${AWS_ARGS[@]}" s3api list-multipart-uploads --bucket "${STORAGE_BUCKET}" --output json` and iterating with `python3` to invoke `aws ... s3api abort-multipart-upload --bucket ... --key ... --upload-id ...` (handles arbitrary keys safely and exits cleanly when `Uploads` is empty).

- [ ] **Step 3: Update `infra/aws/teardown.sh` to empty `AttachmentBucket` before deleting the stack**

Inside Step 1 (when `describe-stacks` succeeds):
- Query `AttachmentBucketName` stack output (defaulting to empty if absent or `None`, so legacy stacks still tear down cleanly).
- If non-empty and `aws_cli s3api head-bucket --bucket "$ATTACHMENT_BUCKET" >/dev/null 2>&1` succeeds:
  - Delete all objects via `aws_cli s3 rm "s3://${ATTACHMENT_BUCKET}" --recursive`.
  - Abort all in-progress multipart uploads via `aws_cli s3api list-multipart-uploads --bucket "$ATTACHMENT_BUCKET" --output json` + loop invoking `aws_cli s3api abort-multipart-upload` (using `node` or `python3` — note `teardown.sh` only requires `aws`, so handle JSON via `python3` or `aws --query 'Uploads[].[Key,UploadId]' --output text` with `IFS=$'\t'` and a `None` guard so `teardown.sh` adds zero new tool dependencies!).
- Then proceed with `aws_cli cloudformation delete-stack` and `wait stack-delete-complete`.

- [ ] **Step 4: Verify script syntax, SQL FK ordering, and teardown compatibility**

Run:
1. `bash -n infra/aws/demo-reset.sh infra/aws/teardown.sh` -> Expected: exit 0.
2. Verify every table in `crates/kinet-api/migrations/*.sql` with a `REFERENCES tickets` or `REFERENCES users` FK is deleted in FK-safe order in `infra/aws/demo-reset.sql` (`ticket_audit_logs`, `ticket_links`, `attachment_upload_sessions`, `ticket_attachments`, `ticket_comments`, `tickets`, `refresh_tokens`, `user_identities`, `user_credentials`, `users`).
3. Verify `demo-reset.sh` handles both empty and non-empty `STORAGE_BUCKET` and `STORAGE_ENDPOINT` without unbound variable errors under `set -u`.

- [ ] **Step 5: Commit Task 3**

```bash
git add infra/aws/demo-reset.sql infra/aws/demo-reset.sh infra/aws/teardown.sh
git commit -m "feat(aws): purge S3 attachments and upload sessions on reset and teardown"
```

---

### Task 4: Update AWS Demo Documentation and Bilingual Manual Site (`en` & `ja`)

**Files:**
- Modify: `infra/aws/README.md`
- Modify: `website/docs/operations/deployment.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/operations/deployment.md`

**Interfaces:**
- Consumes: All behavior finalized in Tasks 1–3.
- Produces: Synchronized developer README and bilingual user/operator deployment guides.

- [ ] **Step 1: Update `infra/aws/README.md`**

Document:
- Architecture diagram: add Amazon S3 (`AttachmentBucket`, private, SSE-S3, 2-day lifecycle, IMDSv2 via EC2 role, 1 GiB max upload).
- AWS Free Tier & Cost Control Notes: note S3 usage (covered by Free Plan credits / 5 GB Legacy Free Tier) and 2-day lifecycle + daily reset cleanup.
- Step-by-Step Deployment (`deploy.sh` & `verify.sh`): mention automatic S3 bucket wiring and that `verify.sh` exercises attachment upload/download and chunked multipart upload.
- Public Demo Accounts & Daily Reset: mention that `demo-reset.sh` also purges S3 attachment objects and aborts incomplete multipart uploads.
- Teardown: note that `teardown.sh` empties `AttachmentBucket` before deleting the CloudFormation stack.

- [ ] **Step 2: Update English and Japanese manual deployment pages**

Update both:
- `website/docs/operations/deployment.md` (under `## AWS deployment reference (\`infra/aws/\`)`)
- `website/i18n/ja/docusaurus-plugin-content-docs/current/operations/deployment.md` (under `## AWS デプロイリファレンス (\`infra/aws/\`) {#aws-deployment-reference-infraaws}`)

Add a bullet describing the CloudFormation-managed private **Amazon S3** bucket for ticket and comment attachments (EC2 instance role authentication, 2-day lifecycle rule, daily reset cleanup, automatic bucket emptying on teardown). Keep existing `{#anchor}` heading IDs intact.

- [ ] **Step 3: Build bilingual manual site to verify zero broken links or errors**

Run:
```bash
cd website && npm run build
```
Expected: exit 0 for both `en` and `ja` locales.

- [ ] **Step 4: Commit Task 4**

```bash
git add infra/aws/README.md website/docs/operations/deployment.md website/i18n/ja/docusaurus-plugin-content-docs/current/operations/deployment.md
git commit -m "docs(aws): document S3 attachment bucket in demo README and bilingual manual"
```
