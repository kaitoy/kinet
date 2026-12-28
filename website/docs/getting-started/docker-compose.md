---
title: Docker Compose
description: Services, host ports, volumes, and local development overrides in docker-compose.yml.
---

# Docker Compose

The root `docker-compose.yml` runs a self-contained six-service stack for local evaluation, testing, and development.

## Services

| Service | Image / Build | Default Host Port (`127.0.0.1`) | Role |
|---|---|---|---|
| `postgres` | `postgres:17` | `127.0.0.1:5432` | Primary application database configured with `wal_level=logical`, `max_replication_slots=10`, and `max_wal_senders=10`. |
| `postgres-powersync-storage` | `postgres:17` | *(internal only)* | Dedicated PostgreSQL database storing PowerSync sync bucket state, isolated from the primary database. |
| `kinet-api` | Built from `crates/kinet-api` | `127.0.0.1:8080` | Rust API server handling authentication, JWKS, sync uploads, archive search, portal REST endpoints, and the daily archive scheduler. |
| `object-storage` | `adobe/s3mock:latest` | *(internal only)* | Local S3-compatible storage holding ticket attachments in the `kinet-attachments` bucket. For development only; use AWS S3, Cloudflare R2, or MinIO in production (see [Configuration reference](../operations/configuration.md#attachment-storage-optional)). |
| `powersync` | `journeyapps/powersync-service:latest` | `127.0.0.1:8081` | Replicates active rows from `postgres` logical replication to connected Operator Workbench browsers. |
| `kinet-web` | Built from `web/` (Nginx) | `127.0.0.1:3000` | Single-origin Nginx reverse proxy serving the SPA and routing `/api/*`, `/.well-known/*`, and `/powersync/*`. |

All published ports bind exclusively to `127.0.0.1` so the local stack is never exposed on external network interfaces by default. Container logs are rotated automatically (`max-size: 10m`, `max-file: 3`).

## Overriding host ports and database passwords

If any default host port conflicts with another service on your machine—or if you want to use custom local PostgreSQL passwords—override them with environment variables when running Compose:

```bash
KINET_WEB_PORT=3100 \
KINET_API_PORT=8090 \
POWERSYNC_PORT=8091 \
POSTGRES_PORT=5433 \
POSTGRES_PASSWORD=local-strong-pw \
POWERSYNC_STORAGE_PASSWORD=local-storage-pw \
docker compose up -d
```

`POSTGRES_PASSWORD` and `POWERSYNC_STORAGE_PASSWORD` propagate automatically to `postgres`, `postgres-powersync-storage`, `kinet-api`, and `powersync`. (Note that PostgreSQL applies `POSTGRES_PASSWORD` only when initializing a fresh data volume; run `docker compose down -v` first if changing passwords on an existing local volume.)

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
