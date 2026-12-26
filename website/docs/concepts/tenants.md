---
title: Tenants
description: How kinet separates organizations into tenants, and how users sign in to theirs.
---

# Tenants

A **tenant** is one organization using a kinet deployment. Tickets, users, groups, queues, custom fields, notifications, and audit history belong to exactly one tenant, and nothing is visible across tenants.

- **Users belong to one tenant.** The same email address can have a separate account, with its own password, in several tenants.
- **Ticket numbers count per tenant.** Every tenant starts at `INC-1`, `REQ-1`, and so on.
- **Administration is per tenant.** Admins manage only their own tenant's users, groups, queues, and fields.
- **Email requester matching stays inside the tenant.** See [Shadow-requester linking](./roles-and-permissions.md#shadow-requester-linking).

## Signing in {#signing-in}

Enter the tenant name together with your email and password. The browser remembers the last tenant name you signed in to. The sign-in page never lists tenants, and an unknown name gives the same error as a wrong password.

## A tenant's own address {#subdomains}

If your operator has set up subdomains, each tenant also has its own address, such as `https://acme.kinet.example.com` for the tenant `acme`. The sign-in page there asks only for email and password. Sessions are separate per address, so you can be signed in to two tenants in one browser. Links in notification emails always use the main address. See [Tenant subdomains](../operations/deployment.md#tenant-subdomains).

## The default tenant {#default-tenant}

Each deployment starts with a tenant named `default`. Accounts created with `seed-admin` and `seed-operator` belong to it. When you upgrade a deployment from before tenants existed, all existing users and tickets move to `default` and keep their ticket numbers, so existing users enter `default` as the tenant name. Workbench browsers download their local copy again after the upgrade.
