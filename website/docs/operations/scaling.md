---
title: High availability & scaling
description: Scaling stateless kinet-api replicas, PostgreSQL 17 HA failover, PowerSync bucket storage isolation, and reverse proxy considerations.
---

# High availability & scaling

kinet is architected so each tier can scale independently without introducing sticky sessions or shared local disk state on API nodes.

## Scaling `kinet-api` horizontally

`kinet-api` is completely stateless:

- **Shared signing key**: Pass the same `JWT_PRIVATE_KEY_PEM` (and optional `JWT_SECONDARY_PUBLIC_KEY_PEM` during rotation) to every replica.
- **No sticky sessions required**: Access tokens are verified locally via RSA public keys, refresh tokens are validated in PostgreSQL, and optimistic locking + 3-way conflict merging execute inside PostgreSQL transactions.
- **Coordinated background archive job**: Every replica schedules the 24-hour archive task, but execution is guarded by a PostgreSQL transaction advisory lock (`pg_try_advisory_xact_lock`) so only one replica archives tickets per cycle.
- **Automation rules**: Every replica looks for changes that [automation rules](../guides/automation.md) have not handled yet, but a transaction advisory lock lets only one work at a time. If that replica stops, another one continues, and each change is handled once.
- **Connection pooling**: Each `kinet-api` replica opens up to 20 PostgreSQL connections. Size `max_connections` (or place PgBouncer in transaction mode in front of non-replication traffic) accordingly when running many replicas.
- **Events for AI agents**: [Event streams](../guides/ai-agents.md#events) can be open on any replica and continue on another one. Replicas tell each other about new notifications through PostgreSQL `LISTEN`/`NOTIFY`, for which each keeps one of its connections. `LISTEN` does not work through PgBouncer in transaction mode; agents then get events up to 30 seconds late, but none are lost.

## Scaling `kinet-web` and reverse proxies

`kinet-web` serves immutable static assets and proxies `/api/*`, `/mcp`, `/.well-known/*`, and `/powersync/*`:

- Run multiple `kinet-web` replicas behind your load balancer with standard health checks against `/healthz` and `/readyz`.
- Ensure your outer load balancer / ingress controller supports long-lived streaming connections for `/powersync/*` (idle timeout >= 3600s, response buffering disabled, HTTP/1.1 WebSocket upgrade headers preserved).
- Event streams of AI agents on `/mcp` are long-lived too. Disable response buffering and keep the idle timeout at 60 seconds or more; kinet sends something at least every 30 seconds.

## PostgreSQL 17 HA and logical replication failover

PostgreSQL 17 natively supports **failover logical replication slots** (`sync_replication_slots`), allowing PowerSync to resume streaming after a primary-to-standby failover without losing WAL position:

- Enable `wal_level=logical`, `max_replication_slots >= 10`, and `max_wal_senders >= 10` on both primary and standby nodes.
- Keep `powersync_storage` on a separate database or separate PostgreSQL instance so PowerSync's bucket writes do not impact primary ticket latency.
- Monitor replication lag and WAL retention (`pg_replication_slots`) so a stopped PowerSync instance cannot cause unbounded WAL disk growth on the primary database.

## Scaling PowerSync

- Because the Operator Workbench caches active tickets locally in OPFS SQLite and archives tickets closed for more than `ARCHIVE_AFTER_DAYS` (default 90 days), steady-state sync traffic stays proportional to **active writes**, not total historical ticket volume.
- Keep `ARCHIVE_AFTER_DAYS` tuned to your operational window so each operator browser syncs only active and recently closed tickets.
- For high-concurrency operator teams, place PowerSync behind a streaming-capable load balancer backed by a properly sized `powersync_storage` PostgreSQL instance.
