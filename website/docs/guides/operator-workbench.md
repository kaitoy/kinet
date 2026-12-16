---
title: Operator Workbench
description: Navigate queues, tabs, local filters, sync status indicators, and AI triage suggestions in the Operator Workbench.
---

# Operator Workbench

The **Operator Workbench** (`/ops`) is the primary workspace for `Admin` and `Operator` accounts. Every routine read—switching queues, searching active tickets, filtering, and opening ticket details—runs locally against your browser's OPFS SQLite database.

## Layout overview

### Top header

- **Workspace brand & role badge**: Displays `Operator Workbench` and your role badge (`Admin` or `Operator`).
- **Sync status badge**: Shows live replication status between your browser and PowerSync.
- **New Ticket**: Opens the ticket creation modal (shortcut: `c`).
- **Commands (Ctrl+K)**: Opens the Command Palette (shortcut: `Ctrl+K` / `Cmd+K`).
- **Account & theme controls**: Shows your name and email, switches color theme (`Light`, `Dark`, `System`), and signs out.

### Sync status badge

Each badge pairs a monochrome status icon with an explicit text label so connection state never relies on color alone:

| Badge | Icon | State | What it means |
|---|---|---|---|
| **Connected** | Check-circle icon | Connected | Synced with PowerSync and idle. |
| **Syncing** | Animated sync-arrows icon | Syncing | Actively uploading local changes or downloading updates (appears when a sync takes more than 200ms). |
| **Connecting** | Animated spinner icon | Connecting | Establishing the PowerSync stream after sign-in or reconnect. |
| **Offline Ready** | Cloud-off icon | Offline | Network unavailable; local reads and queued writes continue working seamlessly. |

### Left sidebar

- **Queues**:
  - `ALL` **All Tickets** — Every active (non-archived) ticket across all types, with a live count.
  - `INC-` **Incident**, `CHG-` **Change Request**, `INQ-` **Inquiry**, `PRB-` **Problem**, `REL-` **Release**, `REQ-` **Request** — Type-filtered queues with live counts.
- **History**:
  - `ARC` **Archive Search** — Full-history PostgreSQL search across active and archived tickets.
- **Administration** *(visible to Admins only)*:
  - `USR` **Users** — User provisioning, roles, deactivation, and password resets.
  - `FLD` **Ticket Fields** — Custom fields, status workflows, and priority options.

## Workspace tabs

The main canvas uses a multi-tab layout so you can triage several tickets side by side without losing your place in the queue:

- **Ticket List** is always pinned as the first tab.
- Clicking a ticket (or pressing `Enter` on a highlighted row) opens it in a **Ticket Detail** tab titled `<ticket_key> · <title>`.
- Close a detail tab by clicking `×`, middle-clicking the tab, or pressing `Alt+W` while the tab is active.
- When focus is on the tab bar, use `ArrowLeft`, `ArrowRight`, `Home`, and `End` to move between tabs, and `Delete` or `Backspace` to close a focused detail tab.

## Searching and filtering active queues

At the top of the **Ticket List** tab:

- **Search bar** (shortcut: `/`): Instantly matches ticket keys, titles, and requester names or emails in local SQLite.
- **Dropdown filters**: Narrow the virtualized list by **Status**, **Priority**, and **Assignee**.
- **Clear**: Resets all active search and filter criteria in one click.

The list is virtualized so scrolling through thousands of active tickets stays smooth.

## AI triage suggestions (optional)

When an administrator configures a Decision API provider (see [Configuration reference](../operations/configuration.md#decision-api-optional)), opening an editable ticket automatically evaluates suggestions in the background:

- **Priority & select detail fields**: Inline **Suggested: `<value>` `<confidence>%`** chips appear next to **Priority** and single-select detail fields (such as Incident Severity, Change Type, Risk Level, or custom select fields) when confidence is at least 50% and differs from the current value. Click **Accept** to apply the suggestion optimistically, or **Dismiss** to hide it.
- **Suggested Links**: Up to five related active tickets (with at least 55% confidence) appear in a **Suggested Links** list above **Linked Tickets**, letting you link related incidents, problems, or changes in one click.

If no Decision API provider is configured, suggestions stay silently off with no UI clutter.
