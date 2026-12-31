---
title: Database & replication
description: PostgreSQL 17 logical replication setup, isolated PowerSync bucket storage, trigram archive indexing, and the daily archive scheduler.
---

# Database & replication

kinet relies on **PostgreSQL 17** for both its authoritative application database and PowerSync's isolated sync bucket storage.

## Two isolated databases

| Database | Purpose | Backup priority |
|---|---|---|
| **Primary (`kinet`)** | Authoritative data: users, identities, refresh tokens, connected AI apps, unconfirmed sign-ups, tickets, comments, links, audit logs, custom field definitions and options. | **Critical** — must be backed up continuously. |
| **PowerSync storage (`powersync_storage`)** | Derived sync bucket state maintained by PowerSync Service. | **Rebuildable** — can be recreated from the primary database if lost. |

Separating `powersync_storage` onto its own database (or dedicated PostgreSQL instance in production) ensures PowerSync's bucket compaction and checkpoint writes never compete for I/O or locks with live ticket transactions.

## Logical replication requirements

The primary PostgreSQL 17 instance must enable logical replication:

| Setting | Minimum Value | Purpose |
|---|---|---|
| `wal_level` | `logical` | Emits row-level change records for PowerSync. |
| `max_replication_slots` | `10` (or higher) | Holds the replication slot used by PowerSync (plus headroom for failover/maintenance). |
| `max_wal_senders` | `10` (or higher) | Serves WAL sender connections to PowerSync and any read replicas. |

On initialization, kinet requires the `pg_trgm` extension and a publication named `powersync`. Automatic database migrations run on `kinet-api` startup and ensure the active tables (`users`, `tickets`, `ticket_comments`, `ticket_links`, `ticket_watchers`, `ticket_attachments`, `user_groups`, `user_group_members`, `ticket_queues`, `ticket_field_definitions`, and `ticket_field_options`) are attached to the `powersync` publication.

## Full-history search indexing

While active operator queues run on local SQLite, **Archive Search** (`GET /api/v1/tickets/search`) queries PostgreSQL directly across 100,000+ tickets. PostgreSQL trigram (`pg_trgm`) GIN indexes accelerate substring keyword matching on ticket keys, titles, and descriptions alongside indexed filters for type, status, priority, assignee, and archive state.

## Daily archive scheduler

`kinet-api` runs an internal background scheduler every **24 hours**:

1. Acquires a non-blocking PostgreSQL transaction advisory lock (`pg_try_advisory_xact_lock`) so that even when multiple `kinet-api` replicas are running, only one replica executes the archive pass per cycle.
2. Marks tickets with `closed_at < NOW() - ARCHIVE_AFTER_DAYS` (default 90 days) as `is_archived = TRUE`.
3. Marks comments, watchers, approvals, and attachments belonging to newly archived tickets as `is_archived = TRUE` (attachment files stay in object storage and remain downloadable from Archive Search).
4. Marks ticket links where **both** endpoint tickets are archived as `is_archived = TRUE` (links connecting an active ticket to an archived ticket remain visible).
5. Because `is_archived` changes are committed in PostgreSQL, logical replication notifies PowerSync to evict those rows from operator local caches automatically.
