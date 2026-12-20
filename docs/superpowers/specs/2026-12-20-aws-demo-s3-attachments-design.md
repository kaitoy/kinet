# AWS Demo S3 Attachment Storage Design

## Intent & Goal

Enable ticket and comment file attachments (up to 1 GiB via chunked multipart upload) in the AWS Free Tier demo environment (`infra/aws/`), backed by a CloudFormation-managed Amazon S3 bucket accessed via the EC2 instance role.

## Approaches Considered

1. **CloudFormation-managed S3 bucket + EC2 instance role (Selected)**
   - Provisions a dedicated private S3 bucket inside `infra/aws/template.yaml` and grants `Ec2Role` least-privilege access via IMDSv2 (no static access keys).
   - Preserves the single-command `deploy.sh` / `teardown.sh` lifecycle and keeps EC2 RAM usage unchanged on `t3.micro` (1 GB RAM).
   - Retains `demo.env` override support (`STORAGE_BUCKET`, `STORAGE_ENDPOINT`, `STORAGE_REGION`) for external S3-compatible buckets.
2. **Bundled `adobe/s3mock` container on EC2 (Rejected)**
   - Java-based `s3mock` competes with PostgreSQL, PowerSync, `kinet-api`, and `kinet-web` on a 1 GB RAM `t3.micro` instance, risking OOM kills.
3. **Externally provisioned bucket with static keys (Rejected)**
   - Breaks the self-contained CloudFormation lifecycle and introduces long-lived credentials to manage.

## Approved Design

- **CloudFormation (`infra/aws/template.yaml`)**
  - Add `AttachmentBucket` (`AWS::S3::Bucket`):
    - Auto-generated unique name (no hardcoded `BucketName`).
    - All four `PublicAccessBlockConfiguration` flags set to `true`.
    - Server-side encryption (`SSEAlgorithm: AES256`).
    - Lifecycle rule: expire objects after `2` days (`ExpirationInDays: 2`) and abort incomplete multipart uploads after `1` day (`DaysAfterInitiation: 1`).
    - Tagged with `Project: !Ref ProjectName` and `Name: !Sub '${ProjectName}-attachments'`.
  - Add `AttachmentBucketPolicy` (`AWS::S3::BucketPolicy`) denying all requests where `aws:SecureTransport` is `false`.
  - Add `AccessAttachmentBucket` inline policy to `Ec2Role`:
    - Bucket ARN: `s3:ListBucket`, `s3:ListBucketMultipartUploads`.
    - Object ARN (`/*`): `s3:GetObject`, `s3:PutObject`, `s3:DeleteObject`, `s3:AbortMultipartUpload`, `s3:ListMultipartUploadParts`.
  - Set `HttpPutResponseHopLimit: 2` in `Ec2Instance.MetadataOptions` (in-place update, no replacement) so the containerized `kinet-api` process can obtain IMDSv2 credentials across the Docker bridge.
  - Export stack output `AttachmentBucketName`.

- **Deployment & Runtime Configuration (`infra/aws/lib.sh`, `infra/aws/demo.env.example`, `infra/aws/deploy.sh`, `infra/aws/docker-compose.yml`)**
  - Defaults in `lib.sh`: `ATTACHMENT_MAX_BYTES=1073741824` (1 GiB), `ATTACHMENT_UPLOAD_CONCURRENCY=2` (bounded for `kinet-api`'s `192m` memory limit on `t3.micro`), optional `STORAGE_*` overrides.
  - `deploy.sh` reads `AttachmentBucketName` from CloudFormation outputs when `STORAGE_BUCKET` is not explicitly set, defaults `STORAGE_REGION` to `AWS_REGION`, and writes `STORAGE_*`, `ATTACHMENT_MAX_BYTES`, and `ATTACHMENT_UPLOAD_CONCURRENCY` to `/opt/kinet/.env` (`0600`).
  - `infra/aws/docker-compose.yml` uses defaults `ATTACHMENT_MAX_BYTES:-1073741824` and `ATTACHMENT_UPLOAD_CONCURRENCY:-2`.

- **Daily Demo Reset (`infra/aws/demo-reset.sql`, `infra/aws/demo-reset.sh`)**
  - `demo-reset.sql`: add `DELETE FROM attachment_upload_sessions;` before `DELETE FROM ticket_attachments;` and `DELETE FROM tickets;` (required because `attachment_upload_sessions.ticket_id` and `uploaded_by` have non-cascading foreign keys).
  - `demo-reset.sh`: after the SQL reset, when `STORAGE_BUCKET` is non-empty, delete all objects (`aws s3 rm --recursive`) and abort all in-progress multipart uploads in the bucket (supporting optional `STORAGE_ENDPOINT` and explicit credentials if overridden).

- **Stack Teardown (`infra/aws/teardown.sh`)**
  - Before calling `cloudformation delete-stack`, read `AttachmentBucketName` from the stack outputs (if present), verify the bucket exists, delete all objects, and abort all in-progress multipart uploads so CloudFormation can delete the bucket cleanly.

- **Documentation**
  - Update `infra/aws/README.md`, `website/docs/operations/deployment.md`, and `website/i18n/ja/docusaurus-plugin-content-docs/current/operations/deployment.md` to document the S3 attachment bucket, 1 GiB limit, 2-day lifecycle, and daily reset cleanup.

## Constraints & Non-Goals

- No changes to `crates/kinet-api` or `web/` application code (`AmazonS3Builder::from_env()` already supports IMDSv2 and `ca-certificates` is installed in the runtime image).
- No changes to the user's git-ignored `infra/aws/demo.env` (existing overrides remain untouched; defaults apply automatically).
- All documentation and comments in English except `website/i18n/ja/`.
