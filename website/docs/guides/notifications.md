---
title: Notifications
description: Stay informed about ticket assignments and status changes with the in-app notification bell and notification history view.
---

# Notifications

In-app notifications alert you in both the [Operator Workbench](./operator-workbench.md) (`/ops`) and the [Requester Portal](./requester-portal.md) (`/portal`) when tickets relevant to you are assigned or change status.

## When you receive notifications

### Operator Workbench

`Admin` and `Operator` accounts receive the following notifications:

| Type | When it triggers |
|---|---|
| **Assigned to you** | A ticket is created or updated with you as the assignee. |
| **Group assigned** | A ticket is created or updated with a user group you belong to as the assignment group. |
| **Status changed** | A ticket you are assigned to, assigned through your group, or watching changes status—including operator updates, reopening closed or archived tickets, requester replies that resume work from `Waiting on Requester`, and requester cancellations. |

### Requester Portal

`Requester` accounts receive the following notifications:

| Type | When it triggers |
|---|---|
| **Status changed** | An Inquiry or Request you submitted, or one shared with you as a participant, changes status. |

### Deduplication and privacy

- **No self-notifications**: Your own actions never notify you.
- **One notification per update**: If a single update matches multiple rules (for example, assigning a ticket to you and your group while also changing its status), you receive one notification. **Assigned to you** takes priority over **Group assigned**, which takes priority over **Status changed**.
- **Personal visibility**: Notifications are strictly per-user; you only see your own.
- **Role changes to Requester**: If an administrator changes an `Admin` or `Operator` account's role to `Requester`, workbench assignment notifications and notifications for tickets outside the Requester Portal are removed automatically.

## Notification bell and unread dropdown

The notification bell sits in the top header bar of both the Operator Workbench and the Requester Portal:

- **Unread badge**: Displays your current unread count (`99+` when more than 99 notifications are unread).
- **Automatic refresh**: Refreshes automatically about every 10 seconds while the browser tab is active. Checking pauses in background tabs and refreshes immediately when you return to the tab.

Click the bell to open the dropdown, which lists **unread** notifications only, newest first:

- **Open a ticket**: Click a notification row to mark it as read and open its ticket. In the Operator Workbench, active tickets open in a **Ticket Detail** tab and archived tickets open in [Archive Search](./archive-search.md). In the Requester Portal, the ticket detail page opens.
- **Mark as read**: Click the checkmark button (**Mark as read**) on a row to mark it read without navigating away.
- **Mark all read**: Click **Mark all read** in the dropdown header to clear all unread items at once.
- **View all notifications**: Click **View all notifications** at the bottom of the dropdown to open the full [Notification history](#notification-history) view.

Notifications are never deleted from the dropdown. Marking a notification as read removes it from the unread list while keeping it in your notification history.

## Notification history

Open the full history view by clicking **View all notifications** in the bell dropdown, by selecting **History → `NTF` Notifications** in the Operator Workbench sidebar, or by visiting `/portal/notifications` in the Requester Portal.

The history view lists both read and unread notifications in a sortable, filterable table:

- **Columns**: **Title**, **Type**, **Read** (`Yes`/`No`), **Created**, and **Actions**. Click column headers to sort or filter the list.
- **Columns picker**: Click **Columns** to show or hide optional columns; your preferences are remembered per workspace.
- **Toolbar controls**: Click **Refresh** to reload notifications, **Mark all read** to mark every unread notification as read, or **Previous** / **Next** to move between pages.
- **Row actions**:
  - Click a notification's **Title** to open the ticket (marking it as read if it is still unread).
  - Click **Mark as read** on an unread row to mark it read without leaving the history view.
  - Click **Delete notification** and confirm in the dialog to permanently remove a notification.
