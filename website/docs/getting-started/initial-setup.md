---
title: Initial setup & seeding
description: Seed administrator and operator accounts with the CLI, sign in, and configure demo logins.
---

# Initial setup & seeding

kinet ships with zero hardcoded user credentials. After starting the database and API server, seed at least one administrator account from the command line, then manage remaining accounts from the Operator Workbench.

## Seeding an administrator

Run the `seed-admin` subcommand against the `kinet-api` container:

```bash
docker compose exec kinet-api kinet-api seed-admin \
  --email admin@kinet.local \
  --name "Kinet Admin" \
  --password "change-me-local-pw"
```

### What `seed-admin` does

1. Runs any pending database migrations automatically before modifying user records.
2. Creates an active `admin` account in the [`default` tenant](../concepts/tenants.md#default-tenant) with the normalized (lowercased, trimmed) email and an Argon2id-hashed password.
3. If an account with that email already exists, updates its display name, role, active status, and password idempotently.
4. Automatically links any existing shadow-requester tickets created with that email address (see [Roles & permissions](../concepts/roles-and-permissions.md#shadow-requester-linking)).

## Seeding a non-admin operator

To bootstrap a non-admin operator account directly from the CLI, use `seed-operator`:

```bash
docker compose exec kinet-api kinet-api seed-operator \
  --email operator@kinet.local \
  --name "On-Call Operator" \
  --password "change-me-operator-pw"
```

## Seeding a super admin {#seeding-a-super-admin}

To add tenants or configure outbound email in the UI, create a platform-level account:

```bash
docker compose exec kinet-api kinet-api seed-super-admin \
  --email root@kinet.local \
  --name "Platform Admin" \
  --password "change-me-root-pw"
```

It belongs to no tenant: sign in with the **Tenant** field left empty. See [Platform administration](../guides/platform-administration.md).

To reset its password, run the command again with the same email and a new password. This also ends the account's existing sessions.

All three commands accept `--flag value` or `--flag=value` syntax.

## Account validation rules

| Field | Requirement |
|---|---|
| `--email` | Must be a valid email address (normalized to lowercase). |
| `--name` | Non-empty display name (1–200 characters). |
| `--password` | Minimum 8 characters, between 8 and 1024 UTF-8 bytes. |

## Provisioning additional users

Once your first administrator is signed in:

- Open **Administration → Users** in the Operator Workbench sidebar to create `Admin`, `Operator`, and `Requester` accounts, edit roles, deactivate users, or reset passwords. See [Administration](../guides/administration.md#user-management) for full details.
- For automated provisioning scripts, administrators can also call the `/api/v1/users` REST endpoints (`GET`, `POST`, `PATCH /api/v1/users/{id}`, and `POST /api/v1/users/{id}/reset-password`).

## Letting organizations sign up {#sign-up}

To let visitors create their own tenant instead of adding each one yourself:

1. Set `APP_BASE_URL` to the main public address, `SIGNUP_ENABLED=true`, and, on a public deployment, a limit in `MAX_TENANTS`. Then restart `kinet-api`.
2. [Configure outbound email](../guides/platform-administration.md), which delivers the confirmation links.

kinet limits confirmation emails to one per address per minute, and to 10 unused links per address in 24 hours, but not requests per client. On a public deployment, add a rate limit for `/api/v1/auth/` at your reverse proxy. See [Creating a tenant by signing up](../concepts/tenants.md#sign-up) for what visitors see.

## Optional demo login hints

If you deploy a public sandbox or evaluation instance, you can serve a static `/demo.json` file from `kinet-web`. When `/demo.json` is present, the `/login` screen displays quick-fill **Use** buttons for each listed demo account. When absent (the default), `/demo.json` returns `404` and the login page shows a standard sign-in form.
