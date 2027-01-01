---
title: AI agents (MCP)
description: Connect Claude Code, Claude, and other MCP clients to kinet so that they can search, create, update, link, and comment on tickets and work with their attachments as you.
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

The rules of the web app apply unchanged, including required fields, ticket limits, and [approvals](./approvals.md). If someone changed the same field since the agent read the ticket, the update is refused and the agent is told the current value.

### Attachments {#attachments}

The attachment tools need [attachment storage](../operations/configuration.md#attachment-storage-optional). File type, size, and storage limits are those of the web app.

- **Reading**: An agent can read UTF-8 text files up to 100 KiB and see PNG, JPEG, GIF, and WebP images up to 3 MiB. For any other file it gets a download link that works for 60 seconds.
- **Uploading**: An agent passes small text files directly. For any other file it gets an upload link and sends the file there, for example with `curl`. The agent must therefore be able to run commands and reach your kinet, as Claude Code can.

Both links work without signing in, so they should not be shared. An upload link accepts only the one file the agent announced, and the upload has to start within 10 minutes.

### When your role changes {#role-changes}

A connected app always has the permissions of your **current** role, not those of the role shown when you clicked **Allow**. If an administrator gives you a higher role, for example from requester to operator, your connected apps get its permissions immediately and you are not asked again. Disconnect any app that should not have them. If you are moved to a lower role, all your apps are disconnected.

:::caution
Tickets, comments, and attachments come from other people and may contain text meant to mislead an AI agent. Let your app ask before it changes anything, and read what it is about to do.
:::

## Disconnecting an app {#disconnecting}

Open your **Profile** page. **Connected apps** lists every app that can act as you, and **Disconnect** ends its access immediately. The only exception is an upload link the app has already received: it still accepts its one file until it expires, at most 10 minutes after it was created. Changing your password disconnects all apps, as does an administrator who resets your password, moves you to a lower role, or deactivates your account. An app that stays unused for 30 days (`REFRESH_TTL_DAYS`) has to be connected again.

Platform administrators cannot connect apps, and nobody can while impersonating another user.

## Allowing other MCP clients {#other-clients}

By default only apps published by `claude.ai` (Claude and Claude Code) may connect. To allow others, a server operator adds the host of their OAuth client metadata document to [`MCP_CLIENT_HOSTS`](../operations/configuration.md). The app must identify itself with a Client ID Metadata Document; dynamic client registration is not supported.
