---
title: Archive search & reopen
description: Search across 100,000+ historical tickets in PostgreSQL and reopen archived tickets back into active sync.
---

# Archive search & reopen

Active operator queues hold open tickets and recently closed tickets (within `ARCHIVE_AFTER_DAYS`, default 90 days) so local SQLite stays fast. When you need to investigate older incidents, audits, or recurring problems, use **Archive Search**.

## Opening Archive Search

- Click `ARC` **Archive Search** under **History** in the left sidebar, or
- Open the Command Palette (`Ctrl+K` / `Cmd+K`) and select **Search Archive (all historical tickets)**.

## Searching historical tickets

Unlike the active Ticket List, **Archive Search** queries PostgreSQL directly using trigram (`pg_trgm`) text indexing across all active and archived tickets.

| Filter | Behavior |
|---|---|
| **Keyword** | Matches ticket key, title, or description across full history. |
| **Type** | Filter by any of the six ITSM ticket types. |
| **Status** | Filter by any status, including inactive historical statuses. |
| **Priority** | Filter by any priority, including inactive historical priorities. |
| **Assignee** | Filter by assigned operator. |
| **Include archived** | Checked by default; uncheck to restrict results to non-archived tickets. |

Click **Search Archive** to execute the query. Results are paginated at **25 tickets per page** with **Previous** and **Next** controls. Click **Back to Active Queue** at any time to return to your synced workbench queues.

## Previewing and reopening an archived ticket

1. Click any row in the search results to load its read-only detail pane on the right (including description, detail fields, links, and comments).
2. If the ticket is closed or archived and needs further work, click **Reopen Ticket**.
3. kinet performs the following atomically on PostgreSQL:
   - Clears `is_archived` and `closed_at` on the ticket.
   - Moves the ticket to the ticket type's configured **Reopen Target** status (for example, `In Progress` for an Incident, `Investigating` for a Problem, or `Draft` for a Change Request).
   - Restores the ticket's comments and eligible links into active sync.
   - Records a reopen entry in the ticket's audit history.
4. PowerSync streams the reopened ticket to connected operators, and the workbench opens it directly in an active **Ticket Detail** tab so you can edit it immediately.
