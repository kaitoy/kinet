---
title: Administration
description: Manage users, roles, password resets, user groups, ticket queues, approval policies, automation rules, custom ticket fields, and the outbound email delivery queue.
---

# Administration

Administrators (`admin` role) have access to nine management views under **Administration** in the Operator Workbench sidebar: **Users**, **Security**, **User Groups**, **Queues**, **Approval Policies**, **Automation Rules**, **Ticket Fields**, **API Keys & Alerts**, and **Delivery Queue**. They manage their own [tenant](../concepts/tenants.md) only. Tenants themselves and the mail server belong to [Platform administration](./platform-administration.md).

## User management

Open **Administration → Users** (`USR`) to provision and maintain accounts across all three roles.

### Filtering, sorting, and browsing

- Use the top search bar to search across display names and email addresses, **Reset filters** to clear all search/filter/sort criteria, and **Columns** to toggle visible columns.
- Click column headers to sort (**Display Name**, **Email**, **Role**, **Status**, **2FA**, **Created**, **Updated**) or filter per column (**Display Name** and **Email** text filters; **Role**, **Status**, and **2FA** dropdowns). Each row displays the user's current avatar beside their display name.
- The **2FA** column shows a **2FA** badge when the user has registered an authenticator app, **Pending** when two-factor authentication is enabled for the user or required by the tenant but not yet registered, and **Off** otherwise. Filter the column by **Enrolled** or **Not enrolled**.
- Drag column header edges to resize columns; truncated cells reveal their full text in a tooltip on hover or focus.
- Results are paginated at 25 users per page.

### Creating, editing, and deactivating users

- **New User**: Enter **Display Name** (1–200 characters), **Email** (unique, normalized to lowercase), **Role**, **Avatar Style** (**Kinet Emblem** or **Kinetic Critter**, with a live preview), and an **Initial Password** (at least 12 characters, 12–1024 UTF-8 bytes). Any existing shadow-requester tickets matching the email address are linked automatically. Newly created accounts start with an unverified email address for outbound notifications; when SMTP and `APP_BASE_URL` are configured, kinet emails a confirmation link (valid for 24 hours) so the owner can verify their address before receiving notification emails. If email delivery is enabled later or the link expires, the user can click **Resend verification email** on their **Profile** page to request a fresh link.
- **Edit**: Update a user's display name, email address (automatically links matching shadow tickets, resets email verification until confirmed again, cancels any pending outbound emails addressed to the previous mailbox, and sends a fresh verification link when configured), role, **Avatar Style** (with a live preview; updating only the avatar style does not sign the user out), or **Two-factor authentication**. Turning **Two-factor authentication** on prompts the user to register an authenticator app at their next sign-in; turning it off clears their registered authenticator app and invalidates remembered devices without signing out active sessions. While tenant-wide MFA enforcement is active, the toggle is locked on—use **Reset 2FA** to recover a lost authenticator app.
- **Reset 2FA**: Shown for users who have an authenticator app enrolled. Use this when a user loses or replaces their authenticator device. Confirming clears the registered authenticator app and remembered devices, immediately signs out all active sessions for that user (including your own if you reset your own account), and prompts them to scan a new QR code at their next sign-in.
- **Deactivate / Activate**: Disables or re-enables sign-in for an account without deleting historical ticket references.
- **Reset Password**: Sets a new Argon2id-hashed password for the user.

### Built-in safety controls

- **Last-admin lockout guard**: kinet rejects deactivating or demoting the last active `admin` user so the system cannot be left without an administrator.
- **Immediate session revocation**: Deactivating a user, downgrading a user's role, resetting a user's password, or resetting a user's 2FA immediately revokes all active refresh tokens and sessions for that user. If you trigger a self-revoking change on your own account, the workbench signs you out immediately.
- **Group membership cleanup**: Changing a user's role to `requester` removes them from every user group.

## Security {#security}

Open **Administration → Security** (`SEC`) to configure tenant-wide sign-in security policies.

- **Require multi-factor authentication**: Turn this switch on and click **Save** to require TOTP two-factor authentication for every member of your tenant. Existing active sessions remain signed in. Members who do not yet have an authenticator app registered are prompted to enroll at their next password sign-in, and members cannot disable two-factor authentication on their own **Profile** page while enforcement is active.
- **Read-only browsing**: When a super administrator browses your tenant read-only from Platform administration, this setting is displayed without edit controls and cannot be changed there.

See [Two-factor authentication (TOTP MFA)](../architecture/authentication.md#two-factor-authentication) for details on the sign-in flow, replay protection, and remembered devices.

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

## Approval policies

Open **Administration → Approval Policies** (`POL`) to require approval of Change Requests and Requests before they reach certain statuses. See [Approvals](./approvals.md#policies) for every setting.

## Automation rules

Open **Administration → Automation Rules** (`AUT`) to assign, update, and comment on tickets automatically. See [Automation rules](./automation.md) for triggers, conditions, actions, and examples.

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

Each custom field requires a `field_key` in `snake_case` (matching `^[a-z][a-z0-9_]{0,63}$`) that does not collide with built-in ticket columns (`id`, `ticket_key`, `status`, `priority`, and so on). You can configure the field's label, whether it is **Required**, its default value, placeholder text, display order, and whether it is **Requester-visible** (exposed in the Requester Portal for Inquiry and Request tickets, and to [portal approvers](./approvals.md#policies) of Change Requests).

Each tenant can define up to **100** ticket fields in total (including built-in fields), and each select or multi-select field can define up to **200** options. Default values are bounded to 500 characters for **Text**, 4,000 characters for **Long Text**, and 4 KiB of serialized JSON overall.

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

## API Keys & Alerts {#api-keys}

Open **Administration → API Keys & Alerts** (`API`) to manage the keys with which scripts call kinet and the integrations through which monitoring tools open Incidents. See [API keys and integrations](./integrations.md).

## Delivery Queue {#delivery-queue}

Open **Administration → Delivery Queue** (`EML`) to monitor your own tenant's outbound emails and resolve dead letters. The mail server itself is configured in [Platform administration](./platform-administration.md#email-delivery).

- **Status summary filters**: Click **All**, **Failed**, **Pending**, **Sending**, or **Sent** filter buttons (each showing its live count) to focus the table.
- **Columns and filtering**: View **Status**, **Event Type**, **Recipient**, **Subject**, **Attempts** (`attempts / max_attempts`), **Created / Sent**, and **Actions**. Sort column headers or filter by **Event Type** and **Recipient**.
- **Inspect**: Opens a **Delivery Record Details** dialog showing metadata, delivery error details (if any), **Headers & Links** (`Message-ID`, `In-Reply-To`, `References`, and **Deep Link**), and the rendered plain-text **Message Body**.
- **Retry**: Shown on **Failed** records (dead letters). Resets the delivery back to **Pending** with a fresh retry budget. If the recipient account has been deleted, deactivated, has an unverified or replaced email address, or is no longer eligible for that event or ticket, the retry is rejected so internal data can never be leaked.
- **Delete**: Shown on **Sent** and **Failed** records. Opens a confirmation dialog before permanently deleting the delivery record. Active **Pending** and **Sending** records cannot be deleted.

For details on event types, threading, retries, and user preferences, see [Notifications](./notifications.md#outbound-email-notifications).
