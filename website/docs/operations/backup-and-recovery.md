---
title: Backup & recovery
description: Backing up the primary PostgreSQL database, recovering PowerSync bucket storage and logical replication slots, and restoring service cleanly.
---

# Backup & recovery

kinet stores all authoritative state in the primary PostgreSQL 17 database (`kinet`). PowerSync's bucket storage (`powersync_storage`) and operator browser OPFS caches are derived caches that rebuild automatically from the primary database.

## What to back up

| Asset | Required? | Strategy |
|---|---|---|
| **Primary PostgreSQL (`kinet`)** | **Yes (critical)** | Automated daily snapshots + continuous WAL archiving for Point-in-Time Recovery (PITR). |
| **Attachment bucket (`STORAGE_BUCKET`)** | **Yes, when attachments are enabled** | Enable bucket versioning or replication with your storage provider. Restore it together with the primary database so attachment records and files stay consistent. |
| **RS256 private key (`JWT_PRIVATE_KEY_PEM`)** | **Recommended** | Stored in your secret manager. If lost, generating a new key simply requires users to sign in again; no ticket data is lost. |
| **PowerSync config & sync rules (`powersync.yaml`, `sync-rules.yaml`)** | **Yes** | Keep in version control / infrastructure-as-code. |
| **PowerSync bucket storage (`powersync_storage`)** | **Optional** | Derived from `kinet`. Can be wiped and resynced from scratch after a primary restore. |

## Logical backup example (`pg_dump`)

For scheduled logical backups of the primary database:

```bash
pg_dump --format=custom --no-owner --no-acl "$DATABASE_URL" > kinet-$(date -u +%Y%m%dT%H%M%SZ).dump
```

For production deployments, pair logical backups with physical base backups and continuous WAL archiving (or managed RDS automated backups with PITR) to minimize Recovery Point Objective (RPO).

## Restoring the primary database

When restoring `kinet` from a backup or performing a Point-in-Time Recovery:

1. **Stop `kinet-api` and `powersync`** so no new writes or stale sync deltas occur during restoration.
2. **Restore the `kinet` database** into PostgreSQL 17 (with `wal_level=logical` and `pg_trgm` enabled).
3. **Verify the `powersync` publication**: Starting `kinet-api` runs migrations idempotently, or you can verify `SELECT pubname FROM pg_publication WHERE pubname = 'powersync';`.
4. **Reset `powersync_storage`**: Because the restored primary has a new WAL timeline, clear or recreate the `powersync_storage` database and drop any stale replication slot on the primary so PowerSync performs a clean initial snapshot from the restored database.
5. **Start `kinet-api`, wait for `/readyz` (`200 OK`), then start `powersync` and `kinet-web`**. If you restored a `pg_dump` into a new PostgreSQL cluster, this start also makes sure that the restored notifications are not sent to connected AI agents again, so do not restore while `kinet-api` is running.
6. **Verify client reconciliation**: Connected Operator Workbench browsers automatically reconcile their local OPFS SQLite state against the fresh PowerSync stream.

:::warning
Never restore an older `powersync_storage` backup alongside a newer `kinet` primary backup (or vice versa). Whenever the primary database is restored to a different timeline, reset `powersync_storage` so PowerSync rebuilds its buckets cleanly from the authoritative primary.
:::
