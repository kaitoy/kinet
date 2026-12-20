---
title: Configuration reference
description: Complete reference of environment variables for kinet-api, optional Decision API suggestions, Docker Compose, and PowerSync.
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
| `COOKIE_SECURE` | `false` | `true` or `false` | Adds the `Secure` attribute to the `kinet_refresh` cookie. Set `true` behind HTTPS. |
| `CORS_ALLOWED_ORIGINS` | *(empty — disabled)* | Comma-separated origins (wildcard `*` rejected) | Allowed origins for credentialed CORS. Compose sets `http://localhost:3000,http://localhost:5173`. |
| `JWT_PRIVATE_KEY_PEM` | *(unset — ephemeral 2048-bit RSA keypair)* | RSA >=2048-bit PKCS#8 or PKCS#1 PEM (`\n` escapes supported) | Active RS256 signing private key. Required in production and across multiple replicas. |
| `JWT_PUBLIC_KEY_PEM` | *(unset — derived from private key)* | SPKI or PKCS#1 PEM | Optional public key verified against `JWT_PRIVATE_KEY_PEM` at startup. |
| `JWT_SECONDARY_PUBLIC_KEY_PEM` | *(unset)* | SPKI or PKCS#1 PEM | Previous public key published alongside the active key in `/.well-known/jwks.json` during zero-downtime key rotation. |
| `RUST_LOG` | `kinet_api=info,tower_http=info` | Tracing filter syntax | Controls structured log verbosity. |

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
| `ATTACHMENT_MAX_BYTES` | `1073741824` (1 GiB) | `1`–`52428800000` (up to 10,000 × 5 MiB parts) | Maximum accepted file size in bytes. Files larger than 5 MiB are uploaded in 5 MiB chunks, keeping Nginx `client_max_body_size` small (`10m` for standard uploads and `6m` with request buffering disabled for streaming part uploads in the bundled `kinet-web`). |
| `ATTACHMENT_UPLOAD_CONCURRENCY` | `4` | Integer `1`–`32` | Maximum number of simultaneous upload parts held in memory across `kinet-api`. |

The credentials need `s3:PutObject`, `s3:GetObject`, `s3:DeleteObject`, and `s3:AbortMultipartUpload` on the bucket. HTML, SVG, JavaScript, and executable files are always rejected, and downloads are served with `Content-Disposition`, `X-Content-Type-Options: nosniff`, and a sandboxing `Content-Security-Policy`.

:::tip
Configure an `AbortIncompleteMultipartUpload` lifecycle rule on the bucket (for example, expiring incomplete multipart uploads after 1 day) as defense-in-depth to clean up any abandoned upload parts.
:::

When someone clicks a download icon, the browser receives a link that is valid for 60 seconds and opens it with its own download manager, so even very large files are streamed straight to disk with visible progress. These links carry a `token` query parameter: if your reverse proxy or load balancer logs full URLs, those log lines contain short-lived download tokens. Download responses also send `X-Accel-Buffering: no` so Nginx relays them without spooling to its temporary files.

## Docker Compose variables

| Variable | Default | Description |
|---|---|---|
| `KINET_WEB_PORT` | `3000` | Host port bound to `kinet-web` (Nginx). |
| `KINET_API_PORT` | `8080` | Host port bound to `kinet-api`. |
| `POWERSYNC_PORT` | `8081` | Host port bound to `powersync`. |
| `POSTGRES_PORT` | `5432` | Host port bound to primary `postgres`. |
| `KINET_DATABASE_URL` | `postgres://kinet:kinet@postgres:5432/kinet` | Overrides `DATABASE_URL` passed to `kinet-api` in Compose. |
| `STORAGE_*`, `ATTACHMENT_MAX_BYTES`, `ATTACHMENT_UPLOAD_CONCURRENCY` | Bundled `object-storage` service | Override to point the local stack at another bucket; set `STORAGE_BUCKET=` (empty) to disable attachments. |

## PowerSync configuration (`powersync.yaml`)

PowerSync loads its YAML config from `POWERSYNC_CONFIG_PATH` (`/config/powersync.yaml` in Compose). Key settings:

| Key | Local Compose Value | Purpose |
|---|---|---|
| `replication.connections[0]` | `postgresql://kinet:kinet@postgres:5432/kinet` | Primary PostgreSQL 17 logical replication source. |
| `storage` | `postgresql://powersync:powersync@postgres-powersync-storage:5432/powersync_storage` | Dedicated PostgreSQL database for PowerSync bucket storage. |
| `port` | `8080` | Internal HTTP/WebSocket listen port. |
| `sync_config.path` | `/config/sync-rules.yaml` | Path to the PowerSync sync rules file. |
| `client_auth.jwks_uri` | `http://kinet-api:8080/.well-known/jwks.json` | JWKS URL used to verify operator RS256 tokens. |
| `client_auth.audience` | `["kinet-powersync"]` | Required JWT `aud` claim. |
| `system.logging.level` | `info` | PowerSync log level. |
