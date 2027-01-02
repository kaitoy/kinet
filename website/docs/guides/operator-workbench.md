---
title: Operator Workbench
description: Navigate queues, tabs, local filters, sync status indicators, and AI triage suggestions in the Operator Workbench.
---

# Operator Workbench

The **Operator Workbench** (`/ops`) is the primary workspace for `Admin` and `Operator` accounts. Every routine read—switching queues, searching active tickets, filtering, and opening ticket details—runs locally against your browser's OPFS SQLite database.

## Layout overview

### Top header

- **Workspace brand**: Displays `Operator Workbench`.
- **Sync status badge**: Shows live replication status between your browser and PowerSync.
- **Commands (Ctrl+K)** and **New Ticket** *(centered)*: Primary workspace actions anchored in the center of the top header — open the Command Palette (`Ctrl+K` / `Cmd+K`) or the ticket creation modal (`c`).
- **Notifications bell**: Displays your unread notification count, opens the unread notifications dropdown, and links to full notification history (see [Notifications](./notifications.md)).
- **Account menu (avatar button)**: Click your circular avatar button at the top right to open the account menu:
  - **Your name, email & role badge**: Displays your role (`Admin` or `Operator`) and opens the **Profile** page, where you can view your account details and email verification status (**Verified** or **Unverified**, with a **Resend verification email** button whenever verification is pending so you can enable outbound notification emails), upload or remove a custom avatar image (`PNG`, `JPEG`, `WebP`, or `GIF` up to 2 MiB; automatically resized to fit within 256×256 pixels and stripped of EXIF and other embedded metadata), choose the generated fallback **Avatar style** (**Kinet Emblem** or **Kinetic Critter**), change your password, and manage [two-factor authentication](#two-factor-authentication). Under **Password**, enter your current password and the new one twice, then click **Change password**. You stay signed in in this browser and are signed out everywhere else. If you have forgotten your current password, ask an administrator to reset it. **Connected apps** lists the [AI agents](./ai-agents.md) that can act as you.
  - **Display mode toggle (`LIGHT` / `DARK`)**: Click the centered sun/moon pill toggle to switch between light and dark appearance directly inside the menu.
  - **Sign Out**: Clears local sync state and signs you out. If some of your changes have not reached the server yet, a warning appears first, because signing out discards them.

### Two-factor authentication {#two-factor-authentication}

On your **Profile** page, the **Two-factor authentication** card shows your current status (**Disabled**, **Pending setup**, or **Enabled**) and lets you protect your account with a 6-digit code from a standard authenticator app:

- **Enable**: Enter your **Current password** and click **Enable two-factor authentication**. Your current session stays signed in, and you will scan a QR code or enter a manual setup key at your next password sign-in.
- **Disable**: Enter your **Current password** and click **Disable two-factor authentication**. Disabling clears your registered authenticator app and invalidates any remembered devices.
- **Organization enforcement**: When your organization enforces MFA, the card displays **Enforced by organization** (along with **Pending setup** or **Enrolled**) and disables self-removal.
- **Lost device recovery**: If you lose access to your authenticator app, contact a tenant administrator to use **Reset 2FA** from **Administration → Users**.

For details on the two-step sign-in flow, replay protection, and **Remember this device for 30 days**, see [Two-factor authentication (TOTP MFA)](../architecture/authentication.md#two-factor-authentication).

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
- **Views** — Each with a live count; selecting a view replaces the list filters with its own. Sorting and searching keep the view selected; changing any other filter, or **Clear**, turns it into an ordinary filtered list:
  - `ME` **Assigned to Me** — Tickets assigned to you.
  - `MYG` **My Groups** — Tickets assigned to any user group you belong to.
  - `UNA` **Unassigned** — Tickets with neither an assignee nor a group.
  - `WAT` **Watching** — Tickets you watch (see [Watchers and participants](#watchers-and-participants)).
  - `APR` **Pending My Approval** — Tickets waiting for your [approval](./approvals.md#approving-or-rejecting) now.
  - `Q` custom queues — Saved filters that an administrator created under **Queues**, shown to everyone or only to members of one group.
- **History**:
  - `ARC` **Archive Search** — Full-history PostgreSQL search across active and archived tickets.
  - `NTF` **Notifications** — Full history of your read and unread notifications (see [Notification history](./notifications.md#notification-history)).
- **Administration** *(visible to Admins only)*:
  - `USR` **Users** — User provisioning, roles, 2FA management, deactivation, and password resets.
  - `SEC` **Security** — Tenant-wide security policy, including requiring multi-factor authentication.
  - `GRP` **User Groups** — Operator groups used for ticket assignment.
  - `QUE` **Queues** — Custom queues shown under **Views**.
  - `POL` **Approval Policies** — Which Change Requests and Requests need approval, and by whom.
  - `AUT` **Automation Rules** — Rules that change tickets automatically, and what they did.
  - `FLD` **Ticket Fields** — Custom fields, status workflows, and priority options.

## Workspace tabs

The main canvas uses a multi-tab layout so you can triage several tickets side by side without losing your place in the queue:

- **Ticket List** is always pinned as the first tab.
- Clicking a ticket (or pressing `Enter` on a highlighted row) opens it in a **Ticket Detail** tab titled `<ticket_key> · <title>`.
- Close a detail tab by clicking `×`, middle-clicking the tab, or pressing `Alt+W` while the tab is active.
- When focus is on the tab bar, use `ArrowLeft`, `ArrowRight`, `Home`, and `End` to move between tabs, and `Delete` or `Backspace` to close a focused detail tab.

## Searching, filtering, sorting, and customizing columns

At the top of the **Ticket List** tab:

- **Search bar** (shortcut: `/`): Instantly matches ticket keys, titles, descriptions, and requester names or emails in local SQLite.
- **Clear**: Appears whenever a search term, column filter, or custom sort is active and resets all criteria in one click (preserving the active sidebar queue).
- **Columns**: Opens the column visibility picker to toggle optional built-in columns (**Requester**, **Created**) and any active custom detail fields configured in **Administration → Ticket Fields**. Column preferences are remembered per queue in your browser, and hiding a column automatically clears any active sort or filter tied to it.

The **Group** column appears once an administrator has created at least one user group. Filter it by a group or by **No group** to see tickets waiting for group assignment.

Each table column header provides interactive controls:

- **Sort & column filter menu**: Click any column header (**Key**, **Type**, **Title**, **Priority**, **Status**, **Assignee**, **Group**, **Updated**, or enabled optional/custom columns) to sort ascending or descending (click the active direction again to return to default `Updated` descending order) or filter that column directly using text search, option dropdowns, `Yes`/`No` toggles, or multi-select checkboxes.
- **Status indicator**: The right edge of each column header displays an arrow when sorted, a funnel when filtered, or an arrow with a dot when both sorted and filtered.
- **Resizable columns & overflow tooltips**: Drag the divider on the right edge of any column header to resize it. Single-line cells clipped with an ellipsis reveal their full text in a tooltip on hover or focus.

The table body is virtualized so scrolling through thousands of active tickets stays smooth at `0ms` local SQLite latency. The count above the table covers every matching ticket. The list starts with the first 1,000 and loads the rest automatically as you scroll or press `j` toward the end. If loading fails, **Could not load tickets.** appears below the table; select **Retry** to try again. Each user's avatar appears next to their name in the **Assignee** and **Requester** columns, in ticket comments, and in **Audit History** so you can recognize owners and contributors at a glance (unassigned tickets show no avatar).

## Editing cells inline {#editing-cells-inline}

You can change common fields straight from the **Ticket List** without opening the ticket. Changes appear immediately and sync in the background.

- **Priority**, **Status**, **Assignee**, **Group**, and select or `Yes`/`No` custom columns: click the value to open a dropdown and pick a new one. **Status** lists only the statuses of that ticket's type. Choosing a closed status closes the ticket.
- **Title** and text, number, or date custom columns: hover the cell (or `Tab` to it) and click the pencil button. Press `Enter` to save or `Escape` to cancel. Moving focus away also saves.
- Press `F2` on a focused cell to start editing without the mouse. See [Keyboard shortcuts](keyboard-shortcuts.md#inline-cell-editing-shortcuts).
- If a value is not allowed (for example, an empty title or a required field cleared), the cell keeps the editor open and shows a red marker with the reason.
- A status that still needs [approval](./approvals.md) is refused the same way, and so are changes to the title and details of an approved ticket. Edit those in **Ticket Detail**.
- If someone else changed the same field first, the change is undone and the conflict appears in the sync notification tray, as with edits in **Ticket Detail**.
- Multi-select and multi-line custom fields stay read-only in the list. Edit them in **Ticket Detail**.

Clicking the ticket key, the title text, or any cell that is not editable still opens the ticket in a **Ticket Detail** tab.

## Watchers and participants

The **Watchers & Participants** card on the ticket detail **Overview** lists who follows the ticket:

- **Watchers** are admins and operators. Click **Watch** to follow a ticket and **Unwatch** to stop; watched tickets appear under **Watching** in the sidebar. You can only add or remove your own watch.
- **Participants** are the email addresses a ticket's requester shared the ticket with from the Requester Portal (see [Sharing a ticket](./requester-portal.md#sharing-a-ticket)). Participants can see public comments and attachments and reply, but never internal comments.

Adding and removing watchers and participants is recorded in **Audit History** as **Watcher Added**, **Watcher Removed**, **Participant Added**, and **Participant Removed**.

## AI triage suggestions (optional)

When an administrator configures a Decision API provider (see [Configuration reference](../operations/configuration.md#decision-api-optional)), opening an editable ticket automatically evaluates suggestions in the background:

- **Priority & select detail fields**: Inline **Suggested: `<value>` `<confidence>%`** chips appear next to **Priority** and single-select detail fields (such as Incident Severity, Change Type, Risk Level, or custom select fields) when confidence is at least 50% and differs from the current value. Click **Accept** to apply the suggestion optimistically, or **Dismiss** to hide it.
- **Suggested Links**: Up to five related active tickets (with at least 55% confidence) appear in a **Suggested Links** list above **Linked Tickets**, letting you link related incidents, problems, or changes in one click.

If no Decision API provider is configured, suggestions stay silently off with no UI clutter.
