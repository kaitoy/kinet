---
title: Configuration reference
description: Complete reference of environment variables for kinet-api, secret encryption, outbound email notifications, optional Decision API suggestions, attachment storage, Docker Compose, and PowerSync.
---

# Configuration reference

This page collects every environment variable and configuration file setting across kinet.

## `kinet-api` core environment variables

| Variable | Default | Valid Values / Constraints | Description |
|---|---|---|---|
| `DATABASE_URL` | *(required)* | Non-empty PostgreSQL URI | Primary PostgreSQL 17 connection URL (connection pool max: 20). |
| `HOST` | `0.0.0.0` | IP address or hostname | HTTP bind address. |
| `PORT` | `8080` | `0`–`65535` | HTTP listen port. |
| `JWT_ISSUER` | `kinet-api` | Non-empty string | `iss` claim stamped into RS256 access tokens. |
| `JWT_ACCESS_TTL_SECS` | `900` | `1`–`900` | Access token lifetime in seconds (maximum 15 minutes). |
| `REFRESH_TTL_DAYS` | `30` | `>= 1` | Refresh token and `kinet_refresh` cookie lifetime in days. |
| `ARCHIVE_AFTER_DAYS` | `90` | `>= 1` | Days after `closed_at` before the daily archive job archives closed tickets, comments, and eligible links. |
| `DB_STATEMENT_TIMEOUT_MS` | `15000` | `0`–`600000` | PostgreSQL `statement_timeout` in milliseconds applied to every API pool connection (`0` disables the timeout). The daily archive sweep clears this timeout for its own transaction so large sweeps can finish. |
| `SYNC_MAX_OPS_PER_BATCH` | `500` | `1`–`10000` | Maximum number of CRUD operations accepted in a single sync upload request. |
| `TENANT_MAX_TICKETS` | `50000` | `>= 1` | Maximum number of tickets (active and archived) a single tenant may store. |
| `TENANT_MAX_COMMENTS_PER_TICKET` | `2000` | `>= 1` | Maximum number of comments allowed on a single ticket. |
| `TENANT_MAX_USERS` | `1000` | `>= 1` | Maximum number of user accounts a single tenant may hold. |
| `NOTIFICATION_MAX_RECIPIENTS_PER_EVENT` | `200` | `1`–`5000` | Maximum number of recipients notified by a single ticket event (directly assigned, requesting, and watching users are prioritized first). |
| `NOTIFICATION_RETENTION_DAYS` | `90` | `1`–`3650` | Days to retain in-app notifications before the daily cleanup removes aged rows. |
| `COOKIE_SECURE` | `false` | `true` or `false` | Adds the `Secure` attribute to the `kinet_refresh` cookie. Set `true` behind HTTPS. |
| `CORS_ALLOWED_ORIGINS` | *(empty — disabled)* | Comma-separated origins (wildcard `*` rejected) | Allowed origins for credentialed CORS. Compose sets `http://localhost:3000,http://localhost:5173`. |
| `JWT_PRIVATE_KEY_PEM` | *(unset — ephemeral 2048-bit RSA keypair)* | RSA >=2048-bit PKCS#8 or PKCS#1 PEM (`\n` escapes supported) | Active RS256 signing private key. Required in production and across multiple replicas. |
| `JWT_PUBLIC_KEY_PEM` | *(unset — derived from private key)* | SPKI or PKCS#1 PEM | Optional public key verified against `JWT_PRIVATE_KEY_PEM` at startup. |
| `JWT_SECONDARY_PUBLIC_KEY_PEM` | *(unset)* | SPKI or PKCS#1 PEM | Previous public key published alongside the active key in `/.well-known/jwks.json` during zero-downtime key rotation. |
| `APP_BASE_URL` | *(unset)* | `http://` or `https://` origin only (no path, query, fragment, or userinfo; single trailing `/` stripped) | Main public address. Tenants' own addresses are [subdomains](./deployment.md#tenant-subdomains) of it. Also used for clickable ticket deep links (`/ops/tickets/{id}`, `/portal/tickets/{id}`) and email threading header domains. Invalid values fail startup. When unset, emails omit links. |
| `MCP_CLIENT_HOSTS` | `claude.ai` | Comma-separated host names | Whose MCP clients may [connect](../guides/ai-agents.md#other-clients) to `/mcp`: the hosts that serve their OAuth client metadata documents. Setting it replaces the default. The MCP server itself is on when `APP_BASE_URL` is set. |
| `SIGNUP_ENABLED` | `false` | `true` or `false` | Lets visitors [create their own tenant](../concepts/tenants.md#sign-up). Also needs `APP_BASE_URL` and working SMTP settings; until all three are in place, the sign-in page does not offer it. |
| `MAX_TENANTS` | *(unset)* | Integer of at least `1` | Most tenants the deployment may hold, counting `default` and inactive ones. At the limit, sign-up is no longer offered and super admins cannot add tenants. Existing tenants are unaffected. Unset means no limit. Set it when you open sign-up to the public. |
| `SIGNUP_MAX_EMAILS_PER_HOUR` | `60` | Integer `>= 1` | Maximum self-service sign-up confirmation emails sent across the deployment per rolling hour. |
| `SIGNUP_MAX_PER_IP_PER_HOUR` | `10` | Integer `>= 1` | Maximum self-service sign-up confirmation emails sent per client IP address per rolling hour. |
| `SIGNUP_MAX_COMPLETED_PER_EMAIL_PER_DAY` | `3` | Integer `>= 1` | Maximum completed self-service sign-ups per canonical email address (with local-part `+tag` aliases stripped) per rolling 24 hours. |
| `RUST_LOG` | `kinet_api=info,tower_http=info` | Tracing filter syntax | Controls structured log verbosity. |

## Sign-in rate limiting and password hashing {#sign-in-rate-limiting}

`kinet-api` bounds concurrent Argon2id password operations to protect API memory and tracks failed sign-in attempts in PostgreSQL to throttle brute-force guessing per account and per client IP.

| Variable | Default | Valid Values / Constraints | Description |
|---|---|---|---|
| `PASSWORD_HASH_MAX_CONCURRENT` | `4` | `1`–`32` | Maximum simultaneous Argon2id password hashing or verification operations across `kinet-api`. |
| `PASSWORD_HASH_ACQUIRE_TIMEOUT_MS` | `3000` | `100`–`30000` | Maximum milliseconds to wait for a password hashing slot before returning HTTP `503` with a `Retry-After` header. |
| `LOGIN_MAX_FAILED_ATTEMPTS` | `5` | `1`–`100` | Failed sign-in attempts per account (tenant and email) within `LOGIN_ATTEMPT_WINDOW_SECS` before temporary lockout engages. Cleared on successful sign-in. |
| `LOGIN_IP_MAX_FAILED_ATTEMPTS` | `20` | `1`–`1000` | Failed sign-in attempts per client IP address within `LOGIN_ATTEMPT_WINDOW_SECS` before temporary lockout engages across accounts. |
| `LOGIN_ATTEMPT_WINDOW_SECS` | `900` | `60`–`86400` | Window in seconds for counting failed sign-in attempts and resetting backoff after inactivity (default 15 minutes). |
| `LOGIN_LOCKOUT_BASE_SECS` | `60` | `1`–`86400` | Initial lockout duration in seconds once a failure threshold is reached. Subsequent failures within the window double the duration up to `LOGIN_LOCKOUT_MAX_SECS`. |
| `LOGIN_LOCKOUT_MAX_SECS` | `3600` | `LOGIN_LOCKOUT_BASE_SECS`–`86400` | Maximum progressive lockout duration in seconds (default 1 hour). |
| `TRUSTED_PROXY_HOPS` | `0` | `0`–`10` | Number of trusted reverse proxies in front of `kinet-api`. `0` ignores `X-Forwarded-For` and `X-Real-IP` and uses the direct peer address. Set to `1` behind a single reverse proxy (such as the bundled Nginx) or `2` behind a CDN and reverse proxy so client IPs are read right-to-left without trusting client-spoofed headers. The bundled Compose files already set it: `1` for the local stack, `2` for the AWS demo. |

## Input and query limits

To protect shared deployments from oversized payloads and expensive queries, `kinet-api` enforces the following built-in bounds:

- **Ticket text**: titles are limited to 500 characters, descriptions to 50,000 characters, and comments to 20,000 characters.
- **Custom details**: single-line text detail fields are limited to 500 characters, multi-line textarea detail fields to 4,000 characters, and the serialized `details` payload to 64 KiB.
- **List queries**: at most 20 `q` filters, 10 `s` sort fields, and 200 characters per `like` filter pattern. Text-heavy list endpoints (ticket lists, ticket search, comments, and audit logs) cap `limit` at 100 items per page, and ticket list responses return a 300-character description excerpt (open the ticket detail view for the full description).

## Secret encryption

`kinet-api` encrypts stored secrets (such as the SMTP relay password and sign-up CAPTCHA secret/API key) at rest using AES-256-GCM.

| Variable | Default | Valid Values / Constraints | Description |
|---|---|---|---|
| `SECRET_ENCRYPTION_KEY` | *(unset)* | 32-byte key encoded as URL-safe base64 (43–44 chars) | Primary encryption key. Invalid values fail startup immediately so a typo never falls back to a generated key. |
| `SECRET_KEY_FILE` | `.secret_key` | File path | Used when `SECRET_ENCRYPTION_KEY` is unset. If the file exists, its content is read and validated (invalid content fails startup). Otherwise, a fresh 32-byte key is generated and written (`0600` on Unix) with a warning reminding you to back it up or set `SECRET_ENCRYPTION_KEY`. |
| `SECRET_ENCRYPTION_KEY_FALLBACKS` | *(unset)* | Comma-separated 32-byte URL-safe base64 keys | Previous keys tried in order after the primary key when decrypting stored secrets during rotation. |

### Rotating the secret encryption key

1. Generate a new 32-byte URL-safe base64 key (for example, `openssl rand -base64 32 | tr '+/' '-_' | tr -d '='`).
2. Keep the previous primary key in `SECRET_ENCRYPTION_KEY_FALLBACKS`, set `SECRET_ENCRYPTION_KEY` to the new key, and roll out the same values to every `kinet-api` API and `email-worker` container.
3. On server startup (after migrations), `kinet-api` automatically detects any stored SMTP password or CAPTCHA secret key encrypted with a fallback key, re-encrypts it with the new primary key, and logs a warning confirming the rotation.
4. Once startup confirms rotation and all instances use the new primary key, remove the old key from `SECRET_ENCRYPTION_KEY_FALLBACKS`.

## Notification email (SMTP)

Outbound ticket notification emails are **disabled by default**. Super admins can configure SMTP settings under **Email Delivery** (see [Platform administration](../guides/platform-administration.md#email-delivery)), or override them with environment variables:

| Variable | Default | Valid Values / Constraints | Description |
|---|---|---|---|
| `SMTP_ENABLED` | *(unset — DB default `false`)* | `true` or `false` | Master switch for queuing and sending outbound emails. Never inferred from other `SMTP_*` variables. |
| `SMTP_HOST` | *(unset)* | Hostname or IP literal (no CR/LF) | SMTP relay host. Required when enabled. |
| `SMTP_PORT` | *(unset — DB default `587`)* | `1`–`65535` | SMTP relay TCP port. |
| `SMTP_SECURITY` | *(unset — DB default `starttls`)* | `none`, `starttls`, or `ssl` | Transport security mode (`STARTTLS` and `SSL/TLS` enforce TLS certificate verification). |
| `SMTP_USERNAME` | *(unset)* | String (no CR/LF) | Optional SMTP AUTH username. When non-empty and enabled, a password must be provided via env or already saved. |
| `SMTP_PASSWORD` | *(unset)* | Secret string | Optional SMTP AUTH password. Encrypted before saving and never returned or logged. |
| `SMTP_FROM_EMAIL` | *(unset)* | Valid email address | Sender address used in the `From` header. Required when enabled. |
| `SMTP_FROM_NAME` | *(unset)* | String (no CR/LF) | Optional sender display name used in the `From` header. |

Startup override rules:

- Overrides are re-applied on every `kinet-api` server startup (after migrations), **not** by `seed-admin`, `seed-operator`, or `kinet-api email-worker`.
- Only variables that are explicitly set and non-empty after trimming are applied; unset variables preserve whatever is currently saved in the database (including edits made through the UI).
- If any `SMTP_*` variable is malformed, would change `SMTP_HOST`, `SMTP_PORT`, `SMTP_USERNAME`, or weaken `SMTP_SECURITY` while keeping an already-stored password without supplying `SMTP_PASSWORD`, or the merged configuration would be unusable (for example, enabled without a host or `From` address, or a username without a password), `kinet-api` logs a warning listing **only the offending field names (never their values)** and leaves the saved settings untouched so startup continues normally.

## Sign-up CAPTCHA {#sign-up-captcha}

Self-service sign-up CAPTCHA verification is **disabled by default** (`none`). Super admins can configure it under **Sign-up CAPTCHA** (see [Platform administration](../guides/platform-administration.md#sign-up-captcha)), or override it on server startup with environment variables:

| Variable | Default | Valid Values / Constraints | Description |
|---|---|---|---|
| `CAPTCHA_PROVIDER` | *(unset — DB default `none`)* | `none`, `turnstile`, `hcaptcha`, or `recaptcha_enterprise` | Active CAPTCHA provider for public sign-up (`none` disables verification). |
| `CAPTCHA_SITE_KEY` | *(unset)* | String, up to 512 chars (no CR/LF) | Public site key rendered by the browser widget. Required when `CAPTCHA_PROVIDER` is not `none`. |
| `CAPTCHA_SECRET_KEY` | *(unset)* | Non-blank printable ASCII string, up to 4096 chars | Provider secret key (Turnstile / hCaptcha) or Google Cloud API key (reCAPTCHA Enterprise). Encrypted at rest with `SECRET_ENCRYPTION_KEY`, never returned or logged. Required when `CAPTCHA_PROVIDER` is not `none`. |
| `CAPTCHA_PROJECT_ID` | *(unset)* | ASCII letters, digits, hyphens, underscores (up to 256 chars) | Google Cloud project ID. Required when `CAPTCHA_PROVIDER=recaptcha_enterprise`. |
| `CAPTCHA_RECAPTCHA_MODE` | *(unset — DB default `checkbox`)* | `checkbox` or `score` | Widget and assessment mode for `recaptcha_enterprise`. |
| `CAPTCHA_MIN_SCORE` | *(unset — DB default `0.5`)* | Finite decimal `0.0`–`1.0` | Minimum accepted risk score when `CAPTCHA_PROVIDER=recaptcha_enterprise` and `CAPTCHA_RECAPTCHA_MODE=score`. |

Startup override rules match `SMTP_*`:

- Overrides are re-applied on every `kinet-api` server startup (after migrations).
- Only variables that are explicitly set and non-empty after trimming are applied; unset variables preserve the values saved in the database.
- If any `CAPTCHA_*` variable is invalid, enables a different provider or changes `CAPTCHA_PROJECT_ID` without supplying a new `CAPTCHA_SECRET_KEY` while a secret key is stored, or leaves an active provider incomplete, `kinet-api` logs a warning naming **only the offending field names (never their values)** and leaves the saved settings untouched.

## Outgoing email queue worker

These variables tune the HA-safe outbound email delivery worker. See [Email delivery worker process layout](./deployment.md#email-delivery-worker-process-layout) for running it in-process versus as a dedicated container.

| Variable | Default | Valid Values / Constraints | Description |
|---|---|---|---|
| `EMAIL_WORKER_IN_PROCESS` | `true` | `true` or `false` | Runs the email worker inside the `kinet-api` server process. Set `false` when running a dedicated `kinet-api email-worker` container. |
| `EMAIL_SEND_RATE_PER_SECOND` | `5.0` | `0.05`–`100.0` | Maximum messages per second handed to the SMTP relay. |
| `EMAIL_QUEUE_BATCH_SIZE` | `20` | `1`–`500` | Maximum queued emails claimed per drain pass. |
| `EMAIL_QUEUE_POLL_INTERVAL_SECONDS` | `5.0` | `0.5`–`300.0` | Sleep interval between drain passes and standby failover lock retries. |
| `EMAIL_MAX_ATTEMPTS` | `9` | `1`–`50` | Delivery attempts before temporary failures become **Failed** dead letters. |
| `EMAIL_SENT_RETENTION_DAYS` | `30` | `1`–`3650` | Days to retain **Sent** delivery records before automatic cleanup. **Failed** dead letters are never auto-purged. |
| `EMAIL_MAX_PER_TENANT_PER_DAY` | `500` | `1`–`1000000` | Maximum outbound notification and verification emails allowed per tenant in a rolling 24-hour window. |
| `EMAIL_MAX_PER_RECIPIENT_PER_DAY` | `50` | `1`–`100000` | Maximum outbound notification emails enqueued per recipient address within a tenant in a rolling 24-hour window. |
| `EMAIL_MAX_PENDING_PER_TENANT` | `500` | `1`–`1000000` | Maximum **Pending** outbound notification emails allowed per tenant at any time. |

The worker claims due messages fairly round-robin across tenants so heavy mail volume in one tenant cannot starve other tenants' deliveries.

## Decision API (optional)

AI triage suggestions (Priority, single-select detail fields, and Suggested Links) are **disabled by default** when both `DECISION_API_PROVIDER` and `DECISION_API_BASE_URL` are unset or empty.

| Variable | Default | Valid Values / Constraints | Description |
|---|---|---|---|
| `DECISION_API_PROVIDER` | Inferred from URL/model (fallback `jev`) | `jev`, `microsoft`, `gemini` (case-insensitive) | Selects provider preset for default URL, path, model, auth header, and context field. |
| `DECISION_API_BASE_URL` | `jev`: `https://api.typesafe.ai`; `gemini`: `https://generativelanguage.googleapis.com`; `microsoft`: **required** | `http://` or `https://` URL | Base URL or full endpoint URL. |
| `DECISION_API_PATH` | `jev`: `/v1/systemone`; `microsoft`: `/providers/microsoft/v1/systemone`; `gemini`: `/v1beta/decisions` | URL path | Overrides the endpoint path appended to the base URL. |
| `DECISION_API_KEY` | *(unset)* | Secret string | API key or bearer token sent in `DECISION_API_AUTH_HEADER` (redacted in logs). |
| `DECISION_API_MODEL` | `jev`: `jev-latest`; `microsoft`: `Decision-1.1`; `gemini`: `gemini-decision-1` | Model identifier | Model name sent in suggestion requests. |
| `DECISION_API_TIMEOUT_MS` | `5000` | `100`–`60000` | Upstream HTTP timeout in milliseconds. |
| `DECISION_API_AUTH_HEADER` | `jev`: `Authorization`; `microsoft`: `api-key`; `gemini`: `x-goog-api-key` | HTTP header name | Header carrying `DECISION_API_KEY` (`Bearer ` is prefixed automatically for `Authorization` when omitted). |
| `DECISION_API_CONTEXT_FIELD` | `jev`/`microsoft`: `state`; `gemini`: `input` | `state` or `input` | JSON field name carrying the ticket evaluation payload. |
| `SUGGESTIONS_MAX_PER_TENANT_PER_MINUTE` | `30` | Integer `1`–`10000` | Maximum Decision API suggestion evaluations permitted per tenant within a rolling 60-second window. Exceeding the limit returns HTTP `429 Too Many Requests` with a `Retry-After` header. |

## Attachment storage (optional)

Ticket and comment attachments are stored in S3-compatible object storage (AWS S3, Cloudflare R2, MinIO, or similar); only file metadata is kept in PostgreSQL and synced to operator browsers. Attachments are **disabled** when `STORAGE_BUCKET` is unset or empty, and the attachment controls are hidden in both workspaces.

Files are always uploaded and downloaded through `kinet-api`, so the bucket never needs to be public or reachable from browsers, and needs no CORS configuration.

| Variable | Default | Valid Values / Constraints | Description |
|---|---|---|---|
| `STORAGE_BUCKET` | *(unset)* | Bucket name | Enables attachments and selects the bucket. The bucket must already exist. |
| `STORAGE_ENDPOINT` | *(unset: AWS S3)* | `http://` or `https://` URL | Custom S3-compatible endpoint (for example `https://<account>.r2.cloudflarestorage.com` or `http://minio:9000`). Path-style requests are used. |
| `STORAGE_REGION` | `us-east-1` | Region name | Bucket region (use `auto` for Cloudflare R2). |
| `STORAGE_ACCESS_KEY_ID` | *(unset)* | Access key ID | Credentials for the bucket. When unset, the standard `AWS_*` environment variables or the instance role are used. |
| `STORAGE_SECRET_ACCESS_KEY` | *(unset)* | Secret string | Secret for `STORAGE_ACCESS_KEY_ID` (redacted in logs). |
| `ATTACHMENT_MAX_BYTES` | `1073741824` (1 GiB) | `1`–`52428800000` (up to 10,000 × 5 MiB parts) | Maximum accepted file size in bytes. Files larger than 5 MiB are uploaded in 5 MiB chunks, keeping Nginx `client_max_body_size` small (`10m` for standard uploads and `6m` with request buffering disabled for streaming part uploads in the bundled `kinet-web`). AI agents instead send a whole file in one request to `/api/v1/attachments/upload`, where a proxy in front of kinet must allow bodies up to this size. |
| `ATTACHMENT_UPLOAD_CONCURRENCY` | `4` | Integer `1`–`32` | Maximum number of simultaneous upload parts held in memory across `kinet-api`. |
| `ATTACHMENT_UPLOAD_PER_USER_CONCURRENCY` | `2` | Integer `1`–`32` | Maximum number of simultaneous attachment uploads held by a single user. A file sent by an AI agent counts as one upload, here and in the tenant limit below, until the whole file has arrived. Excess uploads wait up to 30 seconds for a free slot, then return HTTP `429`. |
| `ATTACHMENT_UPLOAD_PER_TENANT_CONCURRENCY` | `2` | Integer `1`–`32` | Maximum number of simultaneous attachment uploads held by a single tenant, preventing one tenant from starving global upload capacity. Excess uploads wait up to 30 seconds for a free slot, then return HTTP `429`. |
| `ATTACHMENT_UPLOAD_IDLE_TIMEOUT_SECS` | `15` | Integer `1`–`600` | Maximum idle gap in seconds between incoming chunks of an attachment upload before the request is rejected with HTTP `408`. |
| `ATTACHMENT_UPLOAD_TOTAL_TIMEOUT_SECS` | `120` | Integer `ATTACHMENT_UPLOAD_IDLE_TIMEOUT_SECS`–`3600` | Maximum total duration in seconds allowed to receive an attachment upload body before the request is rejected with HTTP `408`. |
| `TENANT_MAX_ATTACHMENT_BYTES` | `5368709120` (5 GiB) | Positive integer up to `i64::MAX` (`0` or unset uses the default) | Per-tenant attachment storage quota in bytes across stored attachments and active open upload sessions. Uploads that would exceed the quota are rejected with HTTP `413`. |
| `MAX_OPEN_UPLOAD_SESSIONS_PER_USER` | `5` | Integer `1`–`100` | Maximum number of active (non-expired) multipart upload sessions one user may hold open at a time. Additional session requests return HTTP `429`. |

The credentials need `s3:PutObject`, `s3:GetObject`, `s3:DeleteObject`, and `s3:AbortMultipartUpload` on the bucket. HTML, SVG, JavaScript, scripts, shortcuts, disk images, and executable files are always rejected (including filenames with trailing dots or whitespace), Unicode bidirectional control characters are stripped from filenames, and downloads are served with `Content-Disposition`, `X-Content-Type-Options: nosniff`, and a sandboxing `Content-Security-Policy`.

:::tip
Configure an `AbortIncompleteMultipartUpload` lifecycle rule on the bucket (for example, expiring incomplete multipart uploads after 1 day) as defense-in-depth to clean up any abandoned upload parts.
:::

When someone clicks a download icon, the browser receives a link that is valid for 60 seconds and opens it with its own download manager, so even very large files are streamed straight to disk with visible progress. These links carry a `token` query parameter: if your reverse proxy or load balancer logs full URLs, those log lines contain short-lived download tokens. The upload links given to AI agents (`/api/v1/attachments/upload`) carry a `token` as well. It is valid for 10 minutes, and until the agent has sent its file, anyone who can read the log could upload a different file of the same size under that user's name. Leave the query string of this path out of your logs, or restrict who can read them. Download responses also send `X-Accel-Buffering: no` so Nginx relays them without spooling to its temporary files.

## Docker Compose variables

| Variable | Default | Description |
|---|---|---|
| `KINET_WEB_PORT` | `3000` | Loopback (`127.0.0.1`) host port bound to `kinet-web` (Nginx). |
| `KINET_API_PORT` | `8080` | Loopback (`127.0.0.1`) host port bound to `kinet-api`. |
| `POWERSYNC_PORT` | `8081` | Loopback (`127.0.0.1`) host port bound to `powersync`. |
| `POSTGRES_PORT` | `5432` | Loopback (`127.0.0.1`) host port bound to primary `postgres`. |
| `POSTGRES_PASSWORD` | `kinet` | Password for primary `postgres`, propagated to `kinet-api` and `powersync` (`PS_REPL_URI`). |
| `POWERSYNC_STORAGE_PASSWORD` | `powersync` | Password for `postgres-powersync-storage`, propagated to `powersync` (`PS_STORAGE_URI`). |
| `KINET_DATABASE_URL` | `postgres://kinet:${POSTGRES_PASSWORD:-kinet}@postgres:5432/kinet` | Overrides `DATABASE_URL` passed to `kinet-api` in Compose. |
| `PS_REPL_URI` | `postgresql://kinet:${POSTGRES_PASSWORD:-kinet}@postgres:5432/kinet` | Overrides the primary replication URI read by `powersync`. |
| `PS_STORAGE_URI` | `postgresql://powersync:${POWERSYNC_STORAGE_PASSWORD:-powersync}@postgres-powersync-storage:5432/powersync_storage` | Overrides the bucket storage URI read by `powersync`. |
| `STORAGE_*`, `ATTACHMENT_*`, `TENANT_MAX_ATTACHMENT_BYTES`, `MAX_OPEN_UPLOAD_SESSIONS_PER_USER` | Bundled `object-storage` service | Override to point the local stack at another bucket or adjust attachment upload limits and quotas; set `STORAGE_BUCKET=` (empty) to disable attachments. |
| `APP_BASE_URL` | *(empty)* | Passed through to `kinet-api` for email deep links (defaults to `${APP_URL}` in `infra/aws/docker-compose.yml`). |
| `MCP_CLIENT_HOSTS` | *(empty)* | Passed through to `kinet-api` for MCP clients. |
| `SIGNUP_ENABLED`, `MAX_TENANTS` | *(empty)* | Passed through to `kinet-api` for self-service sign-up and the tenant limit. |
| `SECRET_ENCRYPTION_KEY`, `SECRET_KEY_FILE`, `SECRET_ENCRYPTION_KEY_FALLBACKS` | *(empty)* | Passed through to `kinet-api` for secret encryption and key rotation. |
| `SMTP_*` | *(empty — disabled)* | Optional startup overrides for outbound SMTP email settings. |
| `CAPTCHA_*` | *(empty — disabled)* | Optional startup overrides for self-service sign-up CAPTCHA verification. |
| `SMTP_RESEND_BRIDGE` | `false` (`infra/aws/`) | When `true` in `infra/aws/demo.env`, starts the local Rust `smtp-bridge` sidecar so the IPv6-only AWS deployment can deliver mail via Resend's HTTPS API (`https://api.resend.com/emails`) using the Resend API key stored in `SMTP_PASSWORD`, and automatically wires `kinet-api`'s SMTP host, port, security, username, and enabled flag to it. |
| `EMAIL_*` | *(empty — built-in defaults)* | Optional tuning variables for the outbound email delivery worker. |

## PowerSync configuration (`powersync.yaml`)

PowerSync loads its YAML config from `POWERSYNC_CONFIG_PATH` (`/config/powersync.yaml` in Compose). Key settings:

| Key | Local Compose Value | Purpose |
|---|---|---|
| `replication.connections[0]` | `!env PS_REPL_URI` (default `postgresql://kinet:${POSTGRES_PASSWORD:-kinet}@postgres:5432/kinet`) | Primary PostgreSQL 17 logical replication source. |
| `storage` | `!env PS_STORAGE_URI` (default `postgresql://powersync:${POWERSYNC_STORAGE_PASSWORD:-powersync}@postgres-powersync-storage:5432/powersync_storage`) | Dedicated PostgreSQL database for PowerSync bucket storage. |
| `port` | `8080` | Internal HTTP/WebSocket listen port. |
| `sync_config.path` | `/config/sync-rules.yaml` | Path to the PowerSync sync rules file. |
| `client_auth.jwks_uri` | `http://kinet-api:8080/.well-known/jwks.json` | JWKS URL used to verify operator RS256 tokens. |
| `client_auth.audience` | `["kinet-powersync"]` | Required JWT `aud` claim. |
| `system.logging.level` | `info` | PowerSync log level. |
