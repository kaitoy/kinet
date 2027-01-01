---
title: API keys and integrations
description: Let scripts and monitoring tools read, create, and update kinet tickets with scoped API keys.
---

# API keys and integrations

Scripts and monitoring tools call the kinet REST API with an **API key** instead of signing in. Administrators manage keys under **Administration → API Keys & Alerts** (`API`).

## Managing API keys {#api-keys}

- **Create Key**: Enter a **Name**, choose at least one **scope**, and optionally a date after which the key stops working. kinet shows the key **once**. Copy it right away, because only a hash of it is stored.
- **Rotate**: Replaces the key with a new one, for example before it expires. The old key stops working at once. You can change the expiry at the same time.
- **Revoke**: Ends a key for good.
- **History** lists who created, rotated, and revoked keys.

Each key shows its first characters, its expiry, and when it was last used (to the minute). You cannot create or rotate keys while a super admin impersonates your account.

Every key acts as its own **service account** with the key's name. Tickets, comments, and the ticket **History** show that name. Nobody can sign in as a service account or assign tickets to one, it gets no notifications, and it does not count toward the user limit.

### Scopes {#scopes}

| Scope | Allows |
|---|---|
| `tickets:read` | Read the ticket schema; search and read tickets with their comments, links, watchers, and history |
| `tickets:write` | Create, update, reopen, and comment on tickets |

A key sees all tickets of its [tenant](../concepts/tenants.md), internal notes included, so give `tickets:read` only to tools that may see them. Everything outside its scopes answers `403`. An unknown, expired, or revoked key answers `401`. Keys cannot open the real-time sync that the Operator Workbench uses.

## Calling the API {#rest-api}

Send the key as a Bearer token. Create a ticket:

```bash
curl https://kinet.example.com/api/v1/tickets \
  -H "Authorization: Bearer $KINET_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{ "ticket_type": "incident", "title": "Nightly backup failed", "priority": "high" }'
```

The response contains the ticket in `data`, with its `id`, `ticket_key`, and `version`. Without `requester_id` or `requester_email`, the service account is the requester.

Change it, and add a comment:

```bash
curl -X PATCH https://kinet.example.com/api/v1/tickets/$TICKET_ID \
  -H "Authorization: Bearer $KINET_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{ "status": "in_progress", "expected_version": 1 }'

curl https://kinet.example.com/api/v1/tickets/$TICKET_ID/comments \
  -H "Authorization: Bearer $KINET_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{ "body": "Retrying the backup.", "visibility": "internal" }'
```

With `expected_version`, the update is refused with `409` if someone changed the ticket since you read it. Without it, the update overwrites the current values. Required fields, ticket limits, [approvals](./approvals.md), and notifications work as in the Operator Workbench, and changes appear there at once.

Operators and administrators find every endpoint in the interactive API reference at `/api-doc`.
