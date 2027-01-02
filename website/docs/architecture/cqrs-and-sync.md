---
title: CQRS & PowerSync sync flow
description: How read and write paths split in the Operator Workbench, how PowerSync sync rules gate active data, and how offline mutations reconcile.
---

# CQRS & PowerSync sync flow

In the Operator Workbench, reads and writes follow two separate paths (CQRS) so routine triage never blocks on network latency while PostgreSQL remains the authoritative source of truth.

## Read path (0ms local SQLite)

1. PostgreSQL 17 publishes committed row changes from active tables through its `powersync` logical replication publication.
2. PowerSync Service reads the WAL stream, evaluates its sync rules, and updates bucket snapshots in `postgres-powersync-storage`.
3. When an administrator or operator signs in to `/ops`, the browser opens a `/powersync/` stream presenting their short-lived RS256 access token.
4. PowerSync validates the token via `kinet-api`'s JWKS endpoint and streams incremental deltas into the browser's OPFS-backed SQLite database.
5. Every queue count, ticket list query, local search, filter, and detail view reads directly from local SQLite.

## Write path (optimistic upload & validation)

1. An operator edits a ticket, adds a link, watches a ticket, or posts a comment. The change writes optimistically to local SQLite and enters PowerSync's client upload queue.
2. The workbench connector sends queued operations to `POST /api/v1/sync/upload`.
3. `kinet-api` authenticates the JWT, verifies role permissions and dynamic field schemas, checks optimistic-lock versions, performs 3-way field-level merging if another operator edited disjoint fields, writes the change to PostgreSQL, and appends an immutable entry to `ticket_audit_logs`.
4. The committed PostgreSQL transaction flows back through logical replication and PowerSync to reconcile the authoring client and update all other connected operators.
5. If a same-field collision occurs, `kinet-api` returns `409 Conflict` with per-field details; the client rolls back to the server value and displays a **Sync Conflict (409)** toast.

```mermaid
flowchart LR
  UI["Operator Workbench\n(Browser OPFS SQLite)"] -->|"1. Optimistic write\nPOST /api/v1/sync/upload"| API["kinet-api"]
  API -->|"2. Validate + 3-way merge\n+ audit log"| PG["PostgreSQL 17\n(Primary)"]
  PG -->|"3. Logical replication\n(publication: powersync)"| PS["PowerSync Service"]
  PS <-->|"Bucket state"| Storage["PostgreSQL 17\n(powersync_storage)"]
  PS -->|"4. Live delta stream\n(/powersync/)"| UI
```

## Sync rules and active bucket scope

PowerSync enforces an operator bucket (`operator_active`) gated by the JWT `kinet_role` claim (`operator` or `admin`). Requesters are rejected at the sync boundary even if they attempt to connect directly. Two more buckets carry custom queues that are not for everyone: `operator_group_queues` holds the queues of each group the user belongs to, and `admin_queues` gives admins every queue. Every bucket is also limited to the tenant in the JWT `kinet_tenant` claim, so a browser only ever receives rows of its own tenant.

| Table | Replicated to Operator OPFS | Filter / Notes |
|---|---|---|
| `tickets` | Active rows only | `is_archived = false` |
| `ticket_comments` | Active rows only | `is_archived = false` |
| `ticket_links` | Active rows only | `is_archived = false` |
| `ticket_watchers` | Active rows only | `is_archived = false`; watchers (operators and admins) and participants (email addresses a ticket is shared with). Removing a watcher deletes the row; archiving a ticket archives its rows. |
| `ticket_approvals`, `ticket_approval_decisions` | Active rows only | `is_archived = false`; read-only in the workbench. Votes and other changes go through REST, so an approval is shown only after the server accepted it. |
| `ticket_external_refs` | Active rows only | `is_archived = false`; the monitoring alert that opened an Incident, read-only in the workbench. |
| `automation_rules`, `automation_executions` | Never synced | Managed through REST by admins. `kinet-api` applies the rules, and their changes to tickets sync like any other. |
| `approval_policies` | Never synced | Managed through REST by admins and enforced by `kinet-api`. |
| `ticket_attachments` | Active rows only, metadata only | `is_archived = false`; file contents stay in object storage and are downloaded on demand through `kinet-api`. |
| `users` | Directory subset | Non-sensitive columns only (`id`, `display_name`, `email`, `role`, `is_active`, `updated_at`); password hashes are never replicated. |
| `ticket_field_definitions` | All rows | Keeps runtime custom field schemas available offline. |
| `ticket_field_options` | All rows | Keeps statuses, priorities, and select options available offline. |
| `user_groups` | All rows | Includes inactive groups so existing assignments keep their names. |
| `user_group_members` | All rows | Group membership for operators and admins. |
| `ticket_queues` | Queues without a group | Group queues sync only to that group's members (`operator_group_queues`) and to admins (`admin_queues`). The workbench hides inactive queues. |
| `ticket_audit_logs` | Never synced | Queried on demand via REST in the **Audit History** tab. |

## On-demand REST paths

Operations that span historical data or administrative state bypass local SQLite and call `kinet-api` directly:

- **Archive Search** (`GET /api/v1/tickets/search`) and **Reopen** (`POST /api/v1/tickets/{id}/reopen`)
- **Audit History** (`GET /api/v1/tickets/{id}/audit-logs`)
- **AI Triage Suggestions** (`POST /api/v1/tickets/{id}/suggestions`)
- **User Management** (`/api/v1/users/*`) and **Ticket Fields Administration** (`/api/v1/admin/ticket-fields/*`)
- **Requester Portal** (`/api/v1/portal/*`)
