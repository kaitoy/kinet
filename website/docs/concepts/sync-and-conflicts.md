---
title: Sync, conflicts & archiving
description: How local-first sync, optimistic writes, 3-way field-level merging, 409 conflict notifications, and the 90-day archive lifecycle work.
---

# Sync, conflicts & archiving

The Operator Workbench delivers 0ms perceived latency by keeping active tickets in an in-browser SQLite database backed by the Origin Private File System (OPFS). Understanding how writes sync, how concurrent edits merge, and how closed tickets archive helps operators work confidently even on flaky networks.

## Local-first reads and optimistic writes

1. **Reads stay local**: Queue counts, ticket lists, search, filters, and ticket details query your local OPFS SQLite database directly—zero network round-trips.
2. **Writes apply optimistically**: When you change a ticket's status, priority, assignee, title, description, or detail fields, the change commits to local SQLite immediately and queues in PowerSync's upload queue.
3. **Authoritative validation**: The queued mutation uploads to `POST /api/v1/sync/upload`. The API validates your permissions, ticket-type schema, and version inside a PostgreSQL transaction and writes an entry to the append-only audit log.
4. **Live fan-out**: PostgreSQL logical replication streams the committed transaction to PowerSync Service, which pushes the update to every connected operator's local SQLite cache in real time.

```mermaid
sequenceDiagram
  participant OpA as Operator A (Browser OPFS)
  participant API as kinet-api
  participant PG as PostgreSQL 17
  participant PS as PowerSync Service
  participant OpB as Operator B (Browser OPFS)

  OpA->>OpA: Optimistic local write (0ms)
  OpA->>API: POST /api/v1/sync/upload (expected_version)
  API->>PG: Validate, 3-way merge, commit + audit log
  API-->>OpA: 200 OK
  PG-->>PS: Logical replication (WAL)
  PS-->>OpA: Reconcile synced row
  PS-->>OpB: Stream update to local SQLite
```

## Working offline

If your network drops, the header sync indicator transitions to **Offline Ready** (cloud-off icon). You can continue reading active tickets, switching tabs, filtering queues, and making edits. Local mutations remain queued in OPFS and upload automatically once connectivity returns.

Each signed-in account and tenant uses its own isolated OPFS database in the browser. Signing out (from any workspace), having your session expire or be revoked, or signing in to a different account or tenant automatically clears previous local data and invalidates stale open tabs so cached tickets and internal comments are never carried across sessions.

:::note
Actions that require live server queries—such as **Archive Search**, **Audit History**, **User Management**, **Ticket Fields**, and **AI triage suggestions**—require an active connection to the API server.
:::

## Concurrent edits: 3-way merge & 409 conflicts

Every ticket carries a monotonic version number (`v1`, `v2`, …). When an upload arrives with an older `expected_version` than the server's current row, kinet compares the changes field by field—including individual keys inside type-specific detail fields:

- **Disjoint edits auto-merge**: If Operator A updates **Priority** while Operator B updates **Assignee** (or two different custom detail fields), kinet merges both changes cleanly and increments the ticket version. Neither operator loses work.
- **Same-field collision returns `409 Conflict`**: If two operators edit the **exact same field** concurrently (for example, both change **Status** to different values), the server rejects the later write with `409 Conflict`.

When a `409 Conflict` occurs:

1. Your local SQLite row reconciles back to the authoritative server value so your screen stays truthful.
2. A **Sync Conflict (409)** toast appears in the corner listing each conflicting field alongside both the **Server value** and **Your edit**.
3. Review the server value, dismiss the toast, and reapply your edit if still needed.

## 90-day archive lifecycle

To keep operator browsers fast as ticket volume grows past 100,000+ records, kinet bounds the active sync window:

- A background archive job runs every **24 hours** (coordinated across API replicas with a PostgreSQL advisory lock).
- Any ticket whose `closed_at` timestamp is older than `ARCHIVE_AFTER_DAYS` (default **90 days**) is marked archived, along with its comments and any ticket links where **both** connected tickets are archived.
- PowerSync immediately evicts archived rows from operator local SQLite caches, keeping the active workbench lean.
- Archived tickets are **never deleted**—they remain fully searchable in PostgreSQL through [Archive Search](../guides/archive-search.md).
- Clicking **Reopen Ticket** on an archived ticket clears its archived and closed flags, moves it to the type's **Reopen Target** status, restores its comments and eligible links, and streams it straight back into active sync.
