---
title: Requester Portal
description: Submit Inquiries and Requests, track progress, reply with public comments, and cancel open tickets in the Requester Portal.
---

# Requester Portal

The **Requester Portal** (`/portal`) gives employees and end users a calm, fast self-service experience for submitting and tracking their own IT tickets. It is strictly isolated from the Operator Workbench—downloading zero WebAssembly and zero PowerSync code.

## Signing in

Navigate to `/login` and sign in with a `Requester` account. kinet automatically redirects you to **My Tickets** (`/portal`).

## Viewing your tickets

The **My Tickets** screen lists all **Inquiry** (`INQ-`) and **Request** (`REQ-`) tickets that belong to your account or that another requester shared with you, ordered newest-first. Each card displays:

- Ticket key (for example, `REQ-000042`)
- Ticket type badge (`Inquiry` or `Request`)
- Current status and priority badges
- Ticket title and last updated date
- A **Shared with me** badge on tickets another requester shared with you

The list shows 25 tickets per page. Use **Previous** and **Next** below it to move between pages. The number beside the heading counts all of your tickets.

If you previously contacted IT before your account existed and an operator logged a ticket with your email address, those Inquiries and Requests appear here automatically as soon as your account is created or signed in (see [Shadow-requester linking](../concepts/roles-and-permissions.md#shadow-requester-linking)).

## Submitting a new Request or Inquiry

1. Click **New Request / Inquiry** (or **Submit Your First Request / Inquiry** on an empty list) to open `/portal/new`.
2. Choose **Ticket Type**: **Inquiry** (questions, guidance) or **Request** (access, hardware, standard service fulfillment).
3. Choose **Priority**, then enter **Title** and **Description**.
4. Complete any requester-visible detail fields shown for that ticket type (for example, **Category** on an Inquiry, or **Request Category**, **Target System**, and **Requested Due At** on a Request).
5. Click **Submit Ticket**.

## Reading updates and replying

Click any ticket card to open its detail view (`/portal/tickets/<id>`):

- You see the ticket's badges, description, timestamps, requester-visible detail values, and **Public Comments** only. Each public comment displays the author's avatar beside their name so you can follow support replies at a glance. Internal operator notes and internal assignment details (assignee and assignment group) are never visible in the portal.
- The 25 newest comments are shown first. Click **Show older comments** above them to load earlier ones.
- On any open ticket, write a message in the reply box and click **Send Reply** to post a public comment.
- **Automatic status resume**: When a ticket is in `Waiting on Requester` status, the reply section notes that your reply will resume work—posting a reply automatically transitions the ticket back to `In Progress` for the IT team.
- Closed tickets display a read-only notice and cannot receive new replies.

## Attaching files

When your organization has enabled attachments, the ticket detail page shows an **Attachments** section:

- Click **Attach files**, drop files onto the dashed area, or paste a screenshot (`Ctrl+V` / `Cmd+V`) into the reply box to upload files to an open ticket. Your files are shared with the support team.
- Attachments the support team shares with you are listed alongside your own. Click an image thumbnail to preview it, or the download icon to save a file. If there are more than 25 files, click **Show more attachments** to load the rest.
- Large files show a live progress bar with transferred size and percentage and automatically retry temporary network errors. If an upload is interrupted while the page stays open, click **Resume** to continue or **Cancel** to discard it.
- Files larger than the size limit (1 GB by default), uploads that would exceed your organization's attachment storage quota (5 GiB by default), and active content such as HTML, SVG, JavaScript, scripts, shortcuts, disk images, or executables are rejected.
- Closed tickets keep their attachments available for download but no longer accept new files.

## Sharing a ticket

On your own tickets, the **Shared With** card lets you share the ticket with colleagues by email address:

1. Enter the colleague's email address under **Email address** and click **Add Participant**. The address is added to the list whether or not it already belongs to an account. The colleague can open the ticket whenever they sign in to the portal with a requester account that uses this address, including an account created later.
2. To stop sharing, click the **×** next to the address.

Participants see the ticket in **My Tickets** with a **Shared with me** badge. They can read public comments, download attachments, reply, and attach files, just like you. Only you can cancel the ticket or change who it is shared with; participants see **Shared with you by** followed by your name instead.

## Cancelling a ticket

While one of your own tickets is still in its initial status (`New` by default), a **Cancel Ticket** button is available on the ticket detail page. Clicking **Cancel Ticket** moves the ticket to `Cancelled` and closes it. Once an operator has moved the ticket into active triage or work, cancellation is handled by contacting the operator via a reply.

## Approving requests and changes {#my-approvals}

When you are named as an approver, for example as a manager or service owner, click **My Approvals** in the header (or visit `/portal/approvals`). Each card shows the ticket's title, description, requester, status, and the details your organization shares with approvers.

- Click **Approve**, or enter a comment and click **Reject**. A decision is final.
- The list shows what is waiting for you now. Click **Show all** to include past approvals and those waiting for an earlier step.

You can approve a ticket without being able to open it. Internal notes are never shown. See [Approvals](./approvals.md) for how approvals work.

## Customizing your avatar and display mode {#customizing-your-avatar}

Click your avatar button in the top header bar to open the account menu:

- Click **your name** to open the **Profile** page (`/portal/profile`), where you can check whether your email address is **Verified** or **Unverified** (and click **Resend verification email** if verification is pending so you can receive notification emails), upload a custom avatar image (`PNG`, `JPEG`, `WebP`, or `GIF` up to 2 MiB; automatically resized to fit within 256×256 pixels and stripped of EXIF and other embedded metadata), remove a custom image to return to the generated avatar, or switch your generated **Avatar style** between **Kinet Emblem** (the default geometric crest) and **Kinetic Critter** (a blocky geometric creature). Changes update immediately across the portal and your comments.
- To change your password, open the **Profile** page, enter your current password and the new one twice under **Password**, and click **Change password**. You stay signed in in this browser and are signed out everywhere else. If you have forgotten your current password, ask an administrator to reset it. **Connected apps** lists the [AI agents](./ai-agents.md) that can act as you.
- Click the centered **LIGHT / DARK** pill toggle to switch between light and dark appearance.
- Click **Sign Out** to end your session.

### Two-factor authentication {#two-factor-authentication}

On your **Profile** page (`/portal/profile`), the **Two-factor authentication** card shows your current status (**Disabled**, **Pending setup**, or **Enabled**) and lets you protect your account with a 6-digit code from a standard authenticator app:

- **Enable**: Enter your **Current password** and click **Enable two-factor authentication**. Your current session stays signed in, and you will scan a QR code or enter a manual setup key at your next password sign-in.
- **Disable**: Enter your **Current password** and click **Disable two-factor authentication**. Disabling clears your registered authenticator app and invalidates any remembered devices.
- **Organization enforcement**: When your organization enforces MFA, the card displays **Enforced by organization** (along with **Pending setup** or **Enrolled**) and disables self-removal.
- **Lost device recovery**: If you lose access to your authenticator app, contact a tenant administrator to reset 2FA on your account.

For details on the two-step sign-in flow, replay protection, and **Remember this device for 30 days**, see [Two-factor authentication (TOTP MFA)](../architecture/authentication.md#two-factor-authentication).

## Notifications

The bell button in the top header bar alerts you when an Inquiry or Request you submitted—or one shared with you as a participant—changes status, or when your approval is requested. Click the bell to view unread notifications, open a ticket, or mark items as read, and click **View all notifications** (or visit `/portal/notifications`) for your full [Notification history](./notifications.md#notification-history). See [Notifications](./notifications.md) for details.
