---
title: AI agents (MCP)
description: Connect Claude Code, Claude, and other MCP clients to kinet so that they can search, create, update, link, and comment on tickets, work with their attachments, and react to your notifications as you.
---

# AI agents (MCP)

kinet has a built-in [Model Context Protocol](https://modelcontextprotocol.io/) (MCP) server. Connect an AI app such as Claude Code or Claude, and it can work with tickets **as you**: it sees what you see, can do what your role allows, and its changes appear under your name in the ticket's **History**. Changes show up in every open Operator Workbench at once, and notifications go out as usual.

The address of the MCP server is the main address of your kinet with `/mcp` at the end, for example `https://kinet.example.com/mcp`. It is the same for all tenants: the account you sign in with decides which tenant the app works in.

:::note
The MCP server is on when the server has [`APP_BASE_URL`](../operations/configuration.md) set. Enter the address exactly as configured there, not a tenant's own subdomain.
:::

## Connecting Claude Code {#claude-code}

1. Add the server:

   ```bash
   claude mcp add --transport http kinet https://kinet.example.com/mcp
   ```

2. In Claude Code, run `/mcp`, select **kinet**, and authenticate. Your browser opens kinet.
3. Sign in if asked, check the account and tenant shown, and click **Allow**.

## Connecting Claude on the web {#claude-web}

1. In Claude, open the connector settings and add a custom connector.
2. Enter `https://kinet.example.com/mcp` as the URL and connect.
3. Sign in to kinet if asked, check the account and tenant shown, and click **Allow**.

Claude on the web reaches kinet from Anthropic's servers, so your kinet must be reachable from the internet over HTTPS. Claude Code connects from your own computer and works on a private network too.

## What an agent can do {#tools}

| Tool | Operators and admins | Requesters |
|---|---|---|
| `get_current_user` | The account the app acts as | Same |
| `get_ticket_schema` | Statuses, priorities, and custom fields of your organization | Only the fields shown in the portal |
| `search_tickets` | All tickets, including archived ones | Your own tickets and those shared with you |
| `get_ticket` | A ticket with its latest 50 comments, links, and attachments and, on request, its history | A ticket with its latest 50 public comments and attachments |
| `read_attachment` | The content of any attachment | The content of public attachments |
| `find_assignees` | Users and groups a ticket can be assigned to, up to 50 of each per search | — |
| `create_ticket` | Any ticket type, for yourself or another requester | `Inquiry` and `Request` |
| `update_ticket` | Title, description, status, priority, assignment, and custom fields | — |
| `add_comment` | Public comments and internal notes | Public comments on open tickets |
| `upload_attachment` | Public and internal files, on a ticket or a comment | Public files on open tickets |
| `add_link`, `remove_link` | Links between tickets | — |
| `list_notifications`, `mark_notifications_read` | Your [notifications](./notifications.md) | Same |

The rules of the web app apply unchanged, including required fields, ticket limits, and [approvals](./approvals.md). If someone changed the same field since the agent read the ticket, the update is refused and the agent is told the current value.

### Attachments {#attachments}

The attachment tools need [attachment storage](../operations/configuration.md#attachment-storage-optional). File type, size, and storage limits are those of the web app.

- **Reading**: An agent can read UTF-8 text files up to 100 KiB and see PNG, JPEG, GIF, and WebP images up to 3 MiB. For any other file it gets a download link that works for 60 seconds.
- **Uploading**: An agent passes small text files directly. For any other file it gets an upload link and sends the file there, for example with `curl`. The agent must therefore be able to run commands and reach your kinet, as Claude Code can.

Both links work without signing in, so they should not be shared. An upload link accepts only the one file the agent announced, and the upload has to start within 10 minutes.

### When your role changes {#role-changes}

A connected app always has the permissions of your **current** role, not those of the role shown when you clicked **Allow**. If an administrator gives you a higher role, for example from requester to operator, your connected apps get its permissions immediately and you are not asked again. Disconnect any app that should not have them. If you are moved to a lower role, all your apps are disconnected.

:::caution
Tickets, comments, attachments, and notifications come from other people and may contain text meant to mislead an AI agent. Let your app ask before it changes anything, and read what it is about to do. This matters most when the agent [reacts to events](#events) while you are away.
:::

## Reacting to notifications {#events}

An agent can subscribe to your notifications and start working the moment one arrives, for example to triage a ticket that was assigned to you or to draft an answer to a new comment. kinet supports the [MCP Events](https://modelcontextprotocol.io/extensions/events/overview) extension for this, with push and poll delivery. Apps that take events only through a webhook cannot subscribe.

The agent gets exactly the [notifications you get](./notifications.md#when-you-receive-notifications), for your role and tenant. What you or your agent do yourself never comes back as an event.

### Subscribing in Claude Code {#events-claude-code}

MCP events are in beta in Claude Code; see [its requirements](https://code.claude.com/docs/en/mcp#mcp-events).

1. [Connect Claude Code](#claude-code) with `claude mcp add`. Connectors from claude.ai do not support events yet.
2. Start Claude Code with the environment variable `CLAUDE_CODE_EXPERIMENTAL_MCP_EVENTS=1`.
3. Tell Claude what to watch and what to do, and approve the subscription. For example:

   > Subscribe to kinet notifications of the types `ticket_assigned` and `public_comment_added`. For each one, read the ticket, look for similar tickets, and add your findings as an internal note. Do not change the ticket or answer the requester. Then mark the notification as read.

The subscription lasts until you stop it or exit Claude Code.

### Choosing events {#event-filters}

There is one event, `notification.created`. Without arguments, a subscription covers all your notifications.

| Argument | Effect |
|---|---|
| `notification_types` | Only these [event keys](./notifications.md#when-you-receive-notifications), such as `["ticket_assigned", "approval_requested"]` |
| `ticket` | Only one ticket, by key or UUID. You must be able to open it. |
| `unread_only` | Leaves out notifications that were already marked as read before they were delivered |

### What an event contains {#event-payload}

```json
{
  "eventId": "019b7a52-6c1e-7d30-9a51-0f4f3c2b1a10",
  "name": "notification.created",
  "timestamp": "2027-01-01T09:30:00Z",
  "cursor": "…",
  "data": {
    "notification_id": "019b7a52-6c1e-7d30-9a51-0f4f3c2b1a10",
    "notification_type": "ticket_assigned",
    "ticket_id": "019b7a52-5f00-7a11-8c22-3d4e5f607182",
    "ticket_key": "INC-42",
    "actor_id": "019b0000-1111-7222-8333-444455556666",
    "title": "INC-42 assigned to you",
    "body": "VPN is down",
    "payload": { "ticket_key": "INC-42", "ticket_type": "incident", "ticket_title": "VPN is down" },
    "read": false,
    "url": "https://kinet.example.com/ops/tickets/019b7a52-5f00-7a11-8c22-3d4e5f607182",
    "created_at": "2027-01-01T09:30:00Z"
  }
}
```

`payload` has more entries for some types: the old and new status or priority, or the assigned group. `body` holds at most the first 200 characters of a comment, so an agent should read the ticket with `get_ticket` before it acts.

An `approval_requested` event tells the agent that your approval is needed, but agents cannot approve or reject. Open the `url` and decide yourself.

### Handling each notification once {#event-acknowledgement}

- **After an interruption**, the app continues from the `cursor` of the last event it received, and kinet sends what it missed. Notifications are kept for 90 days (`NOTIFICATION_RETENTION_DAYS`). If some may be missing, the app is told with `truncated: true`; `list_notifications` then shows what is still unread.
- **The same event can arrive twice** around an interruption. `eventId` is the ID of the notification and never changes, so apps can recognize it.
- **When an agent is done with a notification**, it should call `mark_notifications_read`. Read notifications are shared with the web app: they no longer count in your notification bell, and what you read in the web app is read for your agents too.

One user can have 5 push subscriptions open at a time and one tenant 50, on each `kinet-api` instance. An app should use one subscription with several types rather than one for each type.

## Disconnecting an app {#disconnecting}

Open your **Profile** page. **Connected apps** lists every app that can act as you, and **Disconnect** ends its access immediately. The only exception is an upload link the app has already received: it still accepts its one file until it expires, at most 10 minutes after it was created. Changing your password disconnects all apps, as does an administrator who resets your password, moves you to a lower role, or deactivates your account. An app that stays unused for 30 days (`REFRESH_TTL_DAYS`) has to be connected again, and its push subscriptions end.

Platform administrators cannot connect apps, and nobody can while impersonating another user.

## Allowing other MCP clients {#other-clients}

By default only apps published by `claude.ai` (Claude and Claude Code) may connect. To allow others, a server operator adds the host of their OAuth client metadata document to [`MCP_CLIENT_HOSTS`](../operations/configuration.md). The app must identify itself with a Client ID Metadata Document; dynamic client registration is not supported.
