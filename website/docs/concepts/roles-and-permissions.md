---
title: Roles & permissions
description: Role-based access control across Admin, Operator, and Requester roles, plus shadow-requester email linking.
---

# Roles & permissions

kinet enforces role-based access control at three layers: the web router, the API server, and the PowerSync sync rules. Roles apply inside the user's own [tenant](./tenants.md).

## Role matrix

| Capability | Admin (`admin`) | Operator (`operator`) | Requester (`requester`) |
|---|---|---|---|
| **Operator Workbench (`/ops`)** | Yes | Yes | No |
| **PowerSync real-time sync** | Yes | Yes | No |
| **All 6 ITSM ticket types** | Yes | Yes | Inquiry & Request only |
| **Internal comments** | Yes | Yes | No (filtered out in SQL) |
| **Archive search & reopen** | Yes | Yes | No |
| **Requester Portal (`/portal`)** | No (uses `/ops`) | No (uses `/ops`) | Yes (own and shared tickets only) |
| **Watch tickets** | Yes | Yes | No |
| **Share tickets by email address (participants)** | No | No | Yes (own tickets only) |
| **Approve tickets when designated** | Yes | Yes | Yes (in the portal) |
| **Add approval steps by hand** | Yes | Yes | No |
| **Interactive API Docs (`/api-doc`)** | Yes | Yes | No |
| **User Management (`Users`)** | Yes | No | No |
| **Ticket Fields customization (`Ticket Fields`)** | Yes | No | No |
| **Approval policies and emergency override** | Yes | No | No |
| **Automation rules (`Automation Rules`)** | Yes | No | No |
| **API keys (`API Keys & Alerts`)** | Yes | No | No |

A fourth role, **Super Admin** (`super_admin`), sits above the tenants: it manages them in its own workspace, browses any one of them read-only, and impersonates their users. See [Platform administration](../guides/platform-administration.md).

Scripts and monitoring tools have no role. They use [API keys](../guides/integrations.md), each limited to the scopes an administrator chose.

## Workspace isolation

- **Administrators and Operators** sign in and are routed to `/ops`. Their browser downloads the Operator Workbench bundle, connects to PowerSync, and maintains a local OPFS SQLite copy of active tickets.
- **Requesters** sign in and are routed to `/portal`. Their browser never downloads the Operator Workbench code, PowerSync SDK, or SQLite WebAssembly. Every request goes through dedicated `/api/v1/portal/*` REST endpoints scoped strictly to `Inquiry` and `Request` tickets that the requester owns or participates in. Cancelling a ticket and managing its participants stay limited to the owner. Requesters named as approvers also see a summary of the tickets they approve, Change Requests included, but cannot open them.
- Non-requester-visible custom fields, internal operator and group assignments, and all `Internal` comments are excluded on the server before any response leaves the API.

## Shadow-requester linking

Operators frequently log tickets on behalf of colleagues or external contacts who do not yet have a kinet account (for example, from a phone call or email).

1. In the **New Ticket** modal, check **Unregistered / External Requester** and enter the person's **Requester Email** (and optional **Requester Name**).
2. kinet stores the ticket with their email address without requiring a user account first.
3. Later, when an administrator creates an account with that email address in the same tenant (or seeds one via the CLI, updates an existing user's email to match, or the user signs in), kinet **atomically links** all matching shadow tickets to the new user account (case-insensitive, trimmed email match).
4. From that moment onward, any linked **Inquiry** and **Request** tickets appear automatically in the requester's **My Tickets** list in the Requester Portal.

## Session and privilege safeguards

- **Last-admin protection**: kinet blocks deactivating or demoting the last active `admin` user of a tenant so it cannot lock itself out of administration.
- **Immediate session revocation**: Deactivating a user, downgrading a user's role, or resetting their password immediately revokes all active refresh tokens for that account. If an administrator triggers a self-revoking change, the workbench signs them out right away. Users who change their own password on the **Profile** page stay signed in in that browser and are signed out everywhere else.
