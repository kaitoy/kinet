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

## Creating a tenant by signing up {#sign-up}

If your operator has turned on sign-up, the sign-in page at the main address shows **Create an account**:

1. Enter your organization name, your name, and your email address.
2. Open the link in the confirmation email within 24 hours, choose a password, and select **Complete sign-up**. Nothing is created before that.
3. kinet creates the tenant with you as its admin and shows the **Tenant name** and, when tenants have their own addresses, the **Tenant address**.
4. Select **Sign in** to open your tenant's address and sign in with your email and password (the tenant is already selected by the address). When no **Tenant address** is shown, select **Open workspace** to enter directly while already signed in.

The tenant name is made from the organization name and a random ending, such as `acme-3fa9c1`. A name without Latin letters or digits gives `tenant-3fa9c1`. Save the tenant name and address when kinet displays them after you complete sign-up — you need them when signing in again (the confirmation email omits them so unverified requests cannot send user-chosen text).

If no email arrives, check the address and your spam folder, then try again after a minute. An address can have at most 10 active unused links at a time (each expires after 24 hours, and a newer request replaces the oldest unused link) and can complete a limited number of sign-ups per 24 hours (ignoring `+tag` aliases).

If you are already signed in when you complete a sign-up, that browser is signed out of the earlier account.

## A tenant's own address {#subdomains}

If your operator has set up subdomains, each tenant also has its own address, such as `https://acme.kinet.example.com` for the tenant `acme`. The sign-in page there asks only for email and password. Sessions are separate per address, so you can be signed in to two tenants in one browser. Links in notification emails always use the main address. See [Tenant subdomains](../operations/deployment.md#tenant-subdomains).

## The default tenant {#default-tenant}

Each deployment starts with a tenant named `default`. Accounts created with `seed-admin` and `seed-operator` belong to it. When you upgrade a deployment from before tenants existed, all existing users and tickets move to `default` and keep their ticket numbers, so existing users enter `default` as the tenant name. Workbench browsers download their local copy again after the upgrade.
