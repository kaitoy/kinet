---
title: Docker Compose
description: Services, host ports, volumes, and local development overrides in docker-compose.yml.
---

# Docker Compose

The root `docker-compose.yml` runs a self-contained six-service stack for local evaluation, testing, and development.

## Services

| Service | Image / Build | Default Host Port | Role |
|---|---|---|---|
| `postgres` | `postgres:17` | `5432` | Primary application database configured with `wal_level=logical`, `max_replication_slots=10`, and `max_wal_senders=10`. |
| `postgres-powersync-storage` | `postgres:17` | *(internal only)* | Dedicated PostgreSQL database storing PowerSync sync bucket state, isolated from the primary database. |
| `kinet-api` | Built from `crates/kinet-api` | `8080` | Rust API server handling authentication, JWKS, sync uploads, archive search, portal REST endpoints, and the daily archive scheduler. |
| `object-storage` | `adobe/s3mock:latest` | *(internal only)* | Local S3-compatible storage holding ticket attachments in the `kinet-attachments` bucket. For development only; use AWS S3, Cloudflare R2, or MinIO in production (see [Configuration reference](../operations/configuration.md#attachment-storage-optional)). |
| `powersync` | `journeyapps/powersync-service:latest` | `8081` | Replicates active rows from `postgres` logical replication to connected Operator Workbench browsers. |
| `kinet-web` | Built from `web/` (Nginx) | `3000` | Single-origin Nginx reverse proxy serving the SPA and routing `/api/*`, `/.well-known/*`, and `/powersync/*`. |

## Overriding host ports

If any default host port conflicts with another service on your machine, override it with environment variables when running Compose:

```bash
KINET_WEB_PORT=3100 \
KINET_API_PORT=8090 \
POWERSYNC_PORT=8091 \
POSTGRES_PORT=5433 \
docker compose up -d
```

If you change `KINET_WEB_PORT`, also update `CORS_ALLOWED_ORIGINS` if you access the API cross-origin from another port. By default, browser requests go through `kinet-web` on the same origin.

## Persistent volumes

Compose stores database state in Docker volumes so tickets and users survive container restarts:

- Stop services while preserving data:

```bash
docker compose down
```

- Stop services and wipe all local databases, attachment files, and PowerSync bucket state for a clean slate:

```bash
docker compose down -v
```

:::caution
Because `JWT_PRIVATE_KEY_PEM` is unset in the default Compose configuration, restarting `kinet-api` generates a new ephemeral signing key and requires active browser sessions to refresh or sign in again. For persistent keys across restarts, configure `JWT_PRIVATE_KEY_PEM` as described in [Configuration reference](../operations/configuration.md).
:::

## Checking service health

All services define health checks so dependent containers wait until prerequisites are ready:

- `kinet-api` waits for `postgres` to accept connections.
- `powersync` waits for `postgres`, `postgres-powersync-storage`, and `kinet-api` (`/healthz` and `/.well-known/jwks.json`).
- `kinet-web` waits for `kinet-api` and `powersync`.

Inspect logs for any individual service with:

```bash
docker compose logs -f kinet-api
docker compose logs -f powersync
```
