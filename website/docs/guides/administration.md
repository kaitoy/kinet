---
title: Administration
description: Manage users, roles, password resets, user groups, ticket queues, custom ticket fields, and outbound email notification settings and delivery queues.
---

# Administration

Administrators (`admin` role) have access to five management views under **Administration** in the Operator Workbench sidebar: **Users**, **User Groups**, **Queues**, **Ticket Fields**, and **Notifications & Integrations**.

## User management

Open **Administration → Users** (`USR`) to provision and maintain accounts across all three roles.

### Filtering, sorting, and browsing

- Use the top search bar to search across display names and email addresses, **Reset filters** to clear all search/filter/sort criteria, and **Columns** to toggle visible columns.
- Click column headers to sort (**Display Name**, **Email**, **Role**, **Status**, **Created**, **Updated**) or filter per column (**Display Name** and **Email** text filters; **Role** and **Status** dropdowns). Each row displays the user's current avatar beside their display name.
- Drag column header edges to resize columns; truncated cells reveal their full text in a tooltip on hover or focus.
- Results are paginated at 25 users per page.

### Creating, editing, and deactivating users

- **New User**: Enter **Display Name** (1–200 characters), **Email** (unique, normalized to lowercase), **Role**, **Avatar Style** (**Kinet Emblem** or **Kinetic Critter**, with a live preview), and an **Initial Password** (at least 8 characters, 8–1024 UTF-8 bytes). Any existing shadow-requester tickets matching the email address are linked automatically.
- **Edit**: Update a user's display name, email address (automatically links matching shadow tickets), role, or **Avatar Style** (with a live preview; updating only the avatar style does not sign the user out).
- **Deactivate / Activate**: Disables or re-enables sign-in for an account without deleting historical ticket references.
- **Reset Password**: Sets a new Argon2id-hashed password for the user.

### Built-in safety controls

- **Last-admin lockout guard**: kinet rejects deactivating or demoting the last active `admin` user so the system cannot be left without an administrator.
- **Immediate session revocation**: Deactivating a user, downgrading a user's role, or resetting a user's password immediately revokes all active refresh tokens for that user. If you trigger a self-revoking change on your own account, the workbench signs you out immediately.
- **Group membership cleanup**: Changing a user's role to `requester` removes them from every user group.

## User groups

Open **Administration → User Groups** (`GRP`) to organize operators into groups such as "Infrastructure" or "Service Desk". Operators can then assign tickets to a group as well as, or instead of, an individual assignee.

- **New Group**: Enter a **Name** (1–200 characters), a unique **Slug** (lowercase letters, digits, and single hyphens, up to 64 characters), and an optional **Description**.
- **Edit**: Change a group's name, slug, or description.
- **Add member / Remove**: Only `operator` and `admin` users can be members. Use **Add member** to pick an active operator or admin, and the `×` on a member to remove them.
- **Deactivate / Activate**: Deactivated groups keep the tickets already assigned to them but no longer appear as a choice for new assignments.

Changes appear in every connected workbench as soon as they sync.

## Queues

Open **Administration → Queues** (`QUE`) to save ticket list filters as named queues. Active queues appear under **Views** in every operator's sidebar, after the built-in **Assigned to Me**, **My Groups**, and **Unassigned** views, each with a live ticket count.

- **New Queue**: Enter a **Name** (1–200 characters) and an optional **Description**, then choose:
  - **Visible to**: **Everyone**, or one user group. A group queue appears only in the sidebar of that group's members.
  - **Order**: Queues are listed by this number, lowest first, then by name.
  - **Type**, **Status**, **Priority**, **Assignee**, **Group**: The filters the queue applies. **Any** leaves a filter out; **Unassigned** and **No group** match tickets without an assignee or group.
- **Edit**: Change any of the settings above.
- **Deactivate / Activate**: Deactivated queues disappear from the sidebar but keep their settings.
- **Delete**: Removes the queue. Tickets are not affected.

Changes appear in every connected workbench as soon as they sync.

## Ticket fields customization

Open **Administration → Ticket Fields** (`FLD`) to customize statuses, priorities, and custom detail fields at runtime without restarting or redeploying kinet.

The view has two tabs: **Fields & Options** and **Audit Log** (paginated at 50 entries per page, recording every schema change, with sortable/filterable column headers for **Action**, **Entity Type**, **Actor**, and **Timestamp**, drag-resizable columns, and a **Columns** picker including optional **Entity ID**).

### Scopes and field kinds

Select a scope at the top: **Global** (shared across all ticket types, including **Priority**) or any of the six ticket types (**Incident**, **Change Request**, **Inquiry**, **Problem**, **Release**, **Request**).

Click **Add Custom Field** to add a new field with one of seven kinds:

| Field Kind | Input Control |
|---|---|
| **Text** | Single-line text input |
| **Long Text** | Multi-line resizable text area |
| **Single Select** | Dropdown list with customizable options |
| **Multi Select** | Checkbox group for selecting multiple options |
| **Number** | Numeric input |
| **Date / Time** | ISO-8601 timestamp input |
| **Boolean (Yes / No)** | Tri-state selector (`Not set`, `Yes`, `No`) |

Each custom field requires a `field_key` in `snake_case` (matching `^[a-z][a-z0-9_]{0,63}$`) that does not collide with built-in ticket columns (`id`, `ticket_key`, `status`, `priority`, and so on). You can configure the field's label, whether it is **Required**, its default value, placeholder text, display order, and whether it is **Requester-visible** (exposed in the Requester Portal for Inquiry and Request tickets).

### Customizing statuses, priorities, and select options

For any `Single Select` or `Multi Select` field—including the system **Priority** field and each ticket type's system **Status** field—you can:

- Add new options, rename labels, reorder options, or deactivate/delete unused options.
- System fields (**Priority** and per-type **Status**) cannot be deleted or deactivated, but their options can be tailored to match your organization's workflow.
- On **Status** options, three lifecycle flags control behavior:
  - **Closed** (`is_closed`): Marks the status as a closed state (sets `closed_at` and qualifies the ticket for future archiving).
  - **Initial** (`is_initial`): Exactly one active, non-closed status per ticket type is the default initial status for new tickets.
  - **Reopen Target** (`is_reopen_target`): Exactly one active, non-closed status per ticket type is the destination when clicking **Reopen Ticket**.

### Non-destructive deactivation

Deactivating a field or option hides it from new ticket forms while preserving any existing ticket values (shown with an `(Inactive)` indicator) so historical tickets remain readable and editable. Unused custom fields and options can be deleted permanently.

All schema changes replicate automatically to connected Operator Workbench browsers via PowerSync and are picked up by the Requester Portal on its next schema fetch.

## Notifications & Integrations {#notifications-and-integrations}

Open **Administration → Notifications & Integrations** (`INT`) to configure outbound SMTP email notifications, send test messages, and manage the outbound delivery queue. This view is available only to `admin` accounts and has two tabs: **SMTP Settings** and **Delivery Queue**.

### SMTP Settings

Use the **SMTP Settings** tab (**Outbound SMTP Relay**) to connect kinet to an SMTP server:

- **Enable email notifications**: Master switch controlling whether new outbound email deliveries are queued and sent. Disabling it keeps in-app notifications active while pausing email queuing and delivery.
- **SMTP Host** and **SMTP Port**: Relay hostname or IP address and TCP port (`1`–`65535`, default `587`).
- **Security**: Choose `STARTTLS` (default), `SSL/TLS`, or `None`.
- **SMTP Username** and **SMTP Password**: Optional relay authentication credentials. Saved passwords are encrypted at rest and never sent back to the browser; when a password is stored, the input shows a `Saved` placeholder. Leaving it blank preserves the existing password. Check **Clear saved password** to remove the saved password (for example, when switching to an unauthenticated relay).
- **From Address** and **From Name**: Sender email address (required when enabled) and optional display name.
- **`APP_BASE_URL` notice**: If the server does not have `APP_BASE_URL` configured, an informational alert notes that notification emails will omit direct ticket deep links until it is set.
- **Save Settings**: Validates and saves your changes immediately. When enabled, **SMTP Host**, **From Address**, and a password (if **SMTP Username** is set) are required.
- **Send Test Email**: Sends a fixed test email using the **saved** SMTP settings (unsaved form edits are ignored) exclusively to your own signed-in administrator email address.

If environment variables (`SMTP_*`) are also configured on the server, they are re-applied on every server startup; see [Configuration reference](../operations/configuration.md#notification-email-smtp) for precedence details.

### Delivery Queue

Use the **Delivery Queue** tab to monitor outbound email delivery and resolve dead letters. The queue shows only the emails of your own tenant:

- **Status summary filters**: Click **All**, **Failed**, **Pending**, **Sending**, or **Sent** filter buttons (each showing its live count) to focus the table.
- **Columns and filtering**: View **Status**, **Event Type**, **Recipient**, **Subject**, **Attempts** (`attempts / max_attempts`), **Created / Sent**, and **Actions**. Sort column headers or filter by **Event Type** and **Recipient**.
- **Inspect**: Opens a **Delivery Record Details** dialog showing metadata, delivery error details (if any), **Headers & Links** (`Message-ID`, `In-Reply-To`, `References`, and **Deep Link**), and the rendered plain-text **Message Body**.
- **Retry**: Shown on **Failed** records (dead letters). Resets the delivery back to **Pending** with a fresh retry budget. If the recipient account has been deleted, deactivated, or is no longer eligible for that event or ticket, the retry is rejected so internal data can never be leaked.
- **Delete**: Shown on **Sent** and **Failed** records. Opens a confirmation dialog before permanently deleting the delivery record. Active **Pending** and **Sending** records cannot be deleted.

For details on event types, threading, retries, and user preferences, see [Notifications](./notifications.md#outbound-email-notifications).
