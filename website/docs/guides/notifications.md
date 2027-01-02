---
title: Notifications
description: Stay informed about ticket activity with in-app notifications, outbound emails, email threading, and per-user email notification preferences.
---

# Notifications

Notifications alert you in both the [Operator Workbench](./operator-workbench.md) (`/ops`) and the [Requester Portal](./requester-portal.md) (`/portal`)—via the in-app notification bell and, when enabled by an administrator, outbound email—when tickets relevant to you are created, assigned, commented on, escalated, or change status.

## When you receive notifications

Both in-app notifications and outbound emails use the same ten event types, filtered strictly by your role and ticket visibility.

### Operator Workbench

`Admin` and `Operator` accounts can receive all ten event types:

| Event | Event Key | When it triggers |
|---|---|---|
| **Ticket created** | `ticket_created` | A new unassigned ticket (no assignee and no assignment group) is created. If an assignee or group is set at creation, those recipients receive **Assigned to you** or **Group assigned** instead. |
| **Assigned to you** | `ticket_assigned` | A ticket is created or updated with you as the assignee. |
| **Group assigned** | `ticket_group_assigned` | A ticket is created or updated with a user group you belong to as the assignment group. |
| **Status changed** | `ticket_status_changed` | A ticket you are assigned to, assigned through your group, or watching changes status—including operator updates, reopening closed or archived tickets, requester replies that resume work from `Waiting on Requester`, and requester cancellations. |
| **Public comment** | `public_comment_added` | A public reply is posted on a ticket you are assigned to, assigned through your group, or watching. |
| **Internal note** | `internal_comment_added` | An internal operator note is posted on a ticket you are assigned to, assigned through your group, or watching. |
| **Priority escalated** | `priority_escalated` | A ticket you are assigned to, assigned through your group, or watching has its priority raised to a higher urgency level (for example, `Medium` to `High`, or `High` to `Urgent`). |
| **Approval requested** | `approval_requested` | A ticket is waiting for your [approval](./approvals.md). |
| **Approval decided** | `approval_decided` | An approval step is approved or rejected on a ticket you are assigned to, or that you requested approval for. |
| **Automation alert** | `automation_alert` | An [automation rule](./automation.md) sends a message to you or one of your user groups. |

### Requester Portal

`Requester` accounts receive only four event types and, except for **Approval requested**, **only** on `Inquiry` and `Request` tickets where they are the requester or a registered participant:

| Event | Event Key | When it triggers |
|---|---|---|
| **Ticket created** | `ticket_created` | An Inquiry or Request is created on your behalf (for example, by an operator). |
| **Status changed** | `ticket_status_changed` | An Inquiry or Request you submitted, or one shared with you as a participant, changes status. |
| **Public comment** | `public_comment_added` | A new public reply is posted on an Inquiry or Request you submitted or are participating in. |
| **Approval requested** | `approval_requested` | A ticket is waiting for your [approval](./requester-portal.md#my-approvals). This includes Change Requests and Requests you cannot open yourself. |

:::note Strict Requester Portal isolation
Requester notifications and emails never include internal notes (`internal_comment_added`), assignments (`ticket_assigned`, `ticket_group_assigned`), priority escalations (`priority_escalated`), operator-only ticket types (`Incident`, `Problem`, `Change Request`, or `Release`, apart from requests to approve a Change Request), operator group names, or non-requester-visible custom fields.
:::

### Deduplication and privacy

- **No self-notifications**: Your own actions never notify or email you.
- **One notification per update**: If a single update matches multiple rules (for example, assigning a ticket to you and your group while also changing its status), you receive one notification and at most one email. Precedence order is:
  1. **Assigned to you** (`ticket_assigned`)
  2. **Group assigned** (`ticket_group_assigned`)
  3. **Ticket created** (`ticket_created`)
  4. **Public comment** / **Internal note** (`public_comment_added` / `internal_comment_added`)
  5. **Priority escalated** (`priority_escalated`)
  6. **Status changed** (`ticket_status_changed`)
- **Personal visibility**: Notifications are strictly per-user; you only see your own.
- **Verified accounts only**: Outbound notification emails are sent only to active registered kinet accounts whose email address has been verified, never to unverified or arbitrary email addresses. Accounts seeded from the command line or created through self-service sign-up are verified automatically. When an administrator creates a user account or changes a user's email address, kinet sends a verification link (valid for 24 hours, when SMTP and `APP_BASE_URL` are configured) and suppresses outbound notification emails until the mailbox owner confirms the address at `/verify-email`. In-app notifications continue uninterrupted while an address is unverified. On the **Profile** page (`/ops/profile` or `/portal/profile`), your email address displays a **Verified** or **Unverified** badge; if verification is still pending (for example, if email delivery was enabled after your account was created or the initial 24-hour link expired), click **Resend verification email** to request a new confirmation link (up to once per minute).
- **Role changes, deactivation, and email changes**: If an administrator changes an `Admin` or `Operator` account's role to `Requester`, workbench-only notifications and notifications for tickets outside the Requester Portal are removed automatically, and pending outbound emails for those events are cancelled. Deactivating an account or replacing its email address also cancels pending outbound emails so messages are never delivered to deactivated users or replaced mailboxes.

## Outbound email notifications

When a super admin enables SMTP delivery under [Platform administration → Email Delivery](./platform-administration.md#email-delivery), matching events also queue a plain-text email notification (unless you opt out in [Email notification preferences](#email-notification-preferences)).

- **Ticket key subjects**: Every email subject starts with `[KEY]` (for example, `[INQ-12] New comment: Password reset`), making notifications easy to filter and group in mail clients.
- **Conversation threading**: Follow-up emails for the same ticket carry standard threading headers (`Message-ID`, `In-Reply-To`, and `References`) tied to the ticket so mail clients group updates into a single thread.
- **Role-appropriate deep links**: When the server configures `APP_BASE_URL`, emails include a direct link to `/ops/tickets/{id}` for `Admin` and `Operator` recipients or `/portal/tickets/{id}` for `Requester` recipients (`/portal/approvals` for approval requests). Signing in from a deep link returns you straight to that ticket within your workspace. If `APP_BASE_URL` is unset, emails are sent without a clickable link.
- **Rate-paced fair delivery, quotas, and retries**: Emails are delivered through a persistent outbound queue at a configurable send rate (default 5 messages per second) and drained fairly round-robin across tenants so heavy activity in one tenant cannot delay another tenant's mail. Configurable daily quotas per tenant and per recipient, along with a per-tenant pending queue cap, prevent runaway email floods—when a quota is reached, excess emails are skipped while in-app notifications continue normally. Temporary relay errors, timeouts, and authentication failures retry automatically with exponential backoff and jitter (15 seconds up to 1 hour) for up to 9 attempts by default. Permanent errors (such as invalid addresses or rejected recipients) or messages that exhaust all attempts stay in the **Delivery Queue** as **Failed** dead letters until an administrator inspects, retries, or deletes them. Delivered (`Sent`) records are retained for 30 days by default.
- **No backlog flood when enabling SMTP**: Emails are queued only while SMTP delivery is enabled, so turning email notifications on later will not send a burst of emails for past ticket activity.

See [Configuration reference](../operations/configuration.md#notification-email-smtp) for server-side SMTP and queue tuning options.

## Email notification preferences

Every user controls which role-eligible event types send email notifications:

1. Open **Profile** (`/ops/profile` in the Operator Workbench or `/portal/profile` in the Requester Portal), or click **Email Preferences** in the [Notification history](#notification-history) toolbar.
2. Under the **Email Notifications** card, toggle individual event switches on or off:
   - `Admin` and `Operator` accounts see all 10 event types.
   - `Requester` accounts see the 4 portal event types (`Ticket created`, `Status changed`, `Public comment`, and `Approval requested`).
3. Changes save immediately. All role-eligible event types default to **enabled**.

If an administrator has disabled outbound email delivery globally, the card displays an informational notice—your choices are still saved and take effect as soon as email delivery is enabled. If your own email address is marked **Unverified** at the top of **Profile**, outbound notification emails remain paused until you verify it using the link sent via **Resend verification email**.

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

- **Columns**: **Title**, **Type**, **Read** (`Yes`/`No`), **Created**, and **Actions**. Click column headers to sort or filter the list across your role's allowed event types.
- **Columns picker**: Click **Columns** to show or hide optional columns; your preferences are remembered per workspace.
- **Toolbar controls**: Click **Refresh** to reload notifications, **Mark all read** to mark every unread notification as read, **Email Preferences** to jump straight to your [Email notification preferences](#email-notification-preferences) in Profile, or **Previous** / **Next** to move between pages.
- **Row actions**:
  - Click a notification's **Title** to open the ticket (marking it as read if it is still unread).
  - Click **Mark as read** on an unread row to mark it read without leaving the history view.
  - Click **Delete notification** and confirm in the dialog to permanently remove a notification.
