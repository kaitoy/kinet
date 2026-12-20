---
title: Requester Portal
description: Submit Inquiries and Requests, track progress, reply with public comments, and cancel open tickets in the Requester Portal.
---

# Requester Portal

The **Requester Portal** (`/portal`) gives employees and end users a calm, fast self-service experience for submitting and tracking their own IT tickets. It is strictly isolated from the Operator Workbench—downloading zero WebAssembly and zero PowerSync code.

## Signing in

Navigate to `/login` and sign in with a `Requester` account. kinet automatically redirects you to **My Tickets** (`/portal`).

## Viewing your tickets

The **My Tickets** screen lists all **Inquiry** (`INQ-`) and **Request** (`REQ-`) tickets that belong to your account, ordered newest-first. Each card displays:

- Ticket key (for example, `REQ-000042`)
- Ticket type badge (`Inquiry` or `Request`)
- Current status and priority badges
- Ticket title and last updated date

If you previously contacted IT before your account existed and an operator logged a ticket with your email address, those Inquiries and Requests appear here automatically as soon as your account is created or signed in (see [Shadow-requester linking](../concepts/roles-and-permissions.md#shadow-requester-linking)).

## Submitting a new Request or Inquiry

1. Click **New Request / Inquiry** (or **Submit Your First Request / Inquiry** on an empty list) to open `/portal/new`.
2. Choose **Ticket Type**: **Inquiry** (questions, guidance) or **Request** (access, hardware, standard service fulfillment).
3. Choose **Priority**, then enter **Title** and **Description**.
4. Complete any requester-visible detail fields shown for that ticket type (for example, **Category** on an Inquiry, or **Request Category**, **Target System**, and **Requested Due At** on a Request).
5. Click **Submit Ticket**.

## Reading updates and replying

Click any ticket card to open its detail view (`/portal/tickets/<id>`):

- You see the ticket's badges, description, timestamps, requester-visible detail values, and **Public Comments** only. Internal operator notes are never visible in the portal.
- On any open ticket, write a message in the reply box and click **Send Reply** to post a public comment.
- **Automatic status resume**: When a ticket is in `Waiting on Requester` status, the reply section notes that your reply will resume work—posting a reply automatically transitions the ticket back to `In Progress` for the IT team.
- Closed tickets display a read-only notice and cannot receive new replies.

## Attaching files

When your organization has enabled attachments, the ticket detail page shows an **Attachments** section:

- Click **Attach files**, drop files onto the dashed area, or paste a screenshot (`Ctrl+V` / `Cmd+V`) into the reply box to upload files to an open ticket. Your files are shared with the support team.
- Attachments the support team shares with you are listed alongside your own. Click an image thumbnail to preview it, or the download icon to save a file.
- Large files show a live progress bar with transferred size and percentage and automatically retry temporary network errors. If an upload is interrupted while the page stays open, click **Resume** to continue or **Cancel** to discard it.
- Files larger than the size limit (1 GB by default) and active content such as HTML, SVG, JavaScript, or executables are rejected.
- Closed tickets keep their attachments available for download but no longer accept new files.

## Cancelling a ticket

While a ticket is still in its initial status (`New` by default), a **Cancel Ticket** button is available on the ticket detail page. Clicking **Cancel Ticket** moves the ticket to `Cancelled` and closes it. Once an operator has moved the ticket into active triage or work, cancellation is handled by contacting the operator via a reply.
