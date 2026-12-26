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

- **Top search bar**: Enter a global **Keyword** (matching ticket key, title, or description), toggle **Include archived** (checked by default), click **Search Archive**, or click **Reset** to restore defaults.
- **Column header menus**: Click any column header (**Key**, **Type**, **Title**, **Priority**, **Status**, **Assignee**, **Archived**, **Updated**, or enabled optional/custom columns) to sort server-side or filter by column. **Status**, **Priority**, and custom select filters include inactive historical options so archived records remain searchable.
- **Columns picker & resizing**: Click **Columns** to display **Requester**, **Created**, or any active custom detail field as a sortable/filterable column, and drag header edges to resize columns.

Results are paginated at **25 tickets per page** with **Previous** and **Next** controls. Click **Back to Active Queue** at any time to return to your synced workbench queues.

## Previewing and reopening an archived ticket

1. Click any row (or ticket key) in the full-width results table to load its read-only detail pane below the table (including description, detail fields, links, comments, downloadable attachments, and the **Audit History** tab with filtering, pagination, and resolved user/ticket references). Comments, ticket attachments, links, and watchers load 25 at a time: click **Show older comments**, **Show more attachments**, **Show more links**, or **Show more watchers** to load the rest.
2. If the ticket is closed or archived and needs further work, click **Reopen Ticket**.
3. kinet performs the following atomically on PostgreSQL:
   - Clears `is_archived` and `closed_at` on the ticket.
   - Moves the ticket to the ticket type's configured **Reopen Target** status (for example, `In Progress` for an Incident, `Investigating` for a Problem, or `Draft` for a Change Request).
   - Restores the ticket's comments, attachments, and eligible links into active sync.
   - Records a reopen entry in the ticket's audit history.
4. PowerSync streams the reopened ticket to connected operators, and the workbench opens it directly in an active **Ticket Detail** tab so you can edit it immediately.
