---
title: Managing tickets
description: Create, edit, link, comment on, and audit tickets in the Operator Workbench.
---

# Managing tickets

This guide covers day-to-day ticket operations in the Operator Workbench: creating tickets, updating metadata and detail fields, linking related tickets, posting public or internal comments, and inspecting audit history.

## Creating a ticket

Click **New Ticket** in the header (or press `c`). The modal pre-selects the ticket type of the queue you are currently viewing (or **Incident** when viewing **All Tickets**).

1. Choose **Ticket Type**, **Status**, **Priority**, and optionally an **Assignee**.
2. Enter **Title** and **Description**.
3. Choose the **Requester**:
   - Select an existing account from **Registered User**, or
   - Check **Unregistered / External Requester** and provide **Requester Email** (and optional **Requester Name**) to create a shadow-requester ticket that links automatically if that person receives an account later.
4. Fill in any type-specific fields under **`<Type> Details`** (required fields are marked with `*`).
5. Submit to create the ticket optimistically. It receives its ticket key and syncs immediately to PostgreSQL and connected operators.

## Editing a ticket

Open any ticket in a **Ticket Detail** tab:

- **Status, Priority, Assignee, and Group**: Changing any of these dropdowns applies optimistically right away—no Save button needed. **Group** is shown once an administrator has created a user group; a ticket can have a group, an individual assignee, or both.
- **Title**: Edit inline and click **Save Title** (or **Reset** to discard changes).
- **Description**: Edit in the **Overview** tab and click **Save Description**.
- **`<Type> Details`**: Update type-specific or custom fields and click **Save Details**.
- **Reopening a closed ticket**: When a ticket is in a closed status, click **Reopen Ticket** in the header to move it back to its type's configured **Reopen Target** status.
- **Approvals**: On Change Requests and Requests, statuses that still need approval cannot be selected, and editing an approved ticket voids the approval. See [Approvals](./approvals.md).

The metadata bar beneath the controls shows the **Requester**, **Created**, **Updated**, **Closed** (when closed), and current optimistic-lock **Version** (`v1`, `v2`, …).

:::tip
If another operator edits a different field on the same ticket at the same time, kinet merges both edits automatically. If you both edit the same field concurrently, a **Sync Conflict (409)** toast explains the server value and your edit. See [Sync, conflicts & archiving](../concepts/sync-and-conflicts.md#concurrent-edits-3-way-merge--409-conflicts).
:::

## Linking tickets

Under **Linked Tickets** in the **Overview** tab:

1. Select a **Link Type** (`Caused By`, `Resolved By`, `Included In`, `Duplicates`, or `Related To`).
2. Use **Filter Target** to narrow active tickets by key or title, then pick the **Target Ticket**.
3. Click **Add Link**.

Existing links show their direction badge, relationship type, clickable peer ticket key, and live status pill. Click **Remove** to delete a link.

## Posting and editing comments

Under **Comments** in the **Overview** tab:

1. Select **Visibility**:
   - **Public** — Visible to operators and to the requester in the Requester Portal.
   - **Internal** — Visible to operators only; never returned to the Requester Portal.
2. Write your message and click **Post Comment**.

You can click **Edit** on your own comments to update the text (edited comments display an `(edited)` indicator). Comment visibility (`Public` vs. `Internal`) cannot be changed after posting.

## Attaching files

Screenshots, error logs, runbooks, and other evidence can be attached to a ticket or to a comment when your administrator has configured attachment storage. Without it, the attachment controls are hidden.

- **Ticket attachments**: Under **Description**, choose the attachment visibility (**Internal** by default, or **Public**), then click **Attach files**, drop files onto the dashed area, or paste a screenshot (`Ctrl+V` / `Cmd+V`) into the description box. Files upload right away.
- **Comment attachments**: In the new comment form, click **Attach files**, drop files, or paste a screenshot into the comment box. The files are listed under **Files to attach** (click **×** to drop one) and are uploaded with the comment's visibility when you click **Post Comment**.
- Every attachment shows its file name, size, and a **Public** or **Internal** badge. Image files (PNG, JPEG, GIF, WebP) show a thumbnail; click it to open a larger preview. Click the download icon to save any file.
- **Public** attachments are visible to the requester in the Requester Portal; **Internal** attachments never are. Visibility cannot be changed after upload.
- Click the trash icon and confirm to remove an attachment permanently.
- Uploads and removals are recorded in the ticket's audit history as **Attachment Added** and **Attachment Removed**.
- Large files show a live progress bar with transferred size and percentage and automatically retry temporary network errors. If an upload is interrupted while the page stays open, click **Resume** to continue from the last confirmed chunk or **Cancel** to discard it.
- Files larger than the configured limit (1 GB by default), uploads that would exceed the tenant attachment storage quota (5 GiB by default), and active content such as HTML, SVG, JavaScript, scripts, shortcuts, disk images, or executables are rejected.

## Inspecting audit history

Switch to the **Audit History** tab inside any Ticket Detail view (including read-only previews in [Archive Search](archive-search.md)) to inspect every recorded change fetched on demand from PostgreSQL:

- **Readable diffs**: Each entry displays a formatted action badge, actor name, timestamp, and field-level `before → after` diffs. Field labels follow your configured ticket schema, status and priority values show display labels, and referenced users (including deactivated accounts) and linked tickets (including archived tickets) resolve automatically to display names and ticket keys.
- **Filtering & ordering**: Narrow long histories using the **Action** dropdown, filter by changed **Field** (such as `status`, `assignee_id`, or `details.severity`), switch **Order** between **Newest first** and **Oldest first**, click **Refresh** to reload the latest entries, or click **Reset** to clear active filters.
- **Incremental loading**: Entries load 20 at a time—click **Load more** at the bottom of the timeline to append older entries without blocking ticket opening.
- **Automation**: Changes by an [automation rule](./automation.md) carry an **Automation** badge and the name of the rule.
- Audit entries are append-only and never modified or deleted.
