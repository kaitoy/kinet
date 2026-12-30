---
title: Initial setup & seeding
description: Seed administrator, operator, and super admin accounts with the CLI, sign in, and enable self-service sign-up.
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
| `--password` | Minimum 12 characters, between 12 and 1024 UTF-8 bytes. |

## Provisioning additional users

Once your first administrator is signed in:

- Open **Administration → Users** in the Operator Workbench sidebar to create `Admin`, `Operator`, and `Requester` accounts, edit roles, deactivate users, or reset passwords. See [Administration](../guides/administration.md#user-management) for full details.
- For automated provisioning scripts, administrators can also call the `/api/v1/users` REST endpoints (`GET`, `POST`, `PATCH /api/v1/users/{id}`, and `POST /api/v1/users/{id}/reset-password`).

## Letting organizations sign up {#sign-up}

To let visitors create their own tenant instead of adding each one yourself:

1. Set `APP_BASE_URL` to the main public address, `SIGNUP_ENABLED=true`, and, on a public deployment, a limit in `MAX_TENANTS`. Then restart `kinet-api`.
2. [Configure outbound email](../guides/platform-administration.md#email-delivery), which delivers the confirmation links.
3. *(Recommended on public deployments)* Enable [Sign-up CAPTCHA](../guides/platform-administration.md#sign-up-captcha) (Cloudflare Turnstile, hCaptcha, or Google Cloud reCAPTCHA Enterprise) to block automated bot submissions before confirmation emails are sent.

kinet applies built-in sign-up rate limits: confirmation emails are limited to one per canonical email address per minute (stripping `+tag` plus-aliases), completed sign-ups are capped per canonical email address per 24 hours (`SIGNUP_MAX_COMPLETED_PER_EMAIL_PER_DAY`, default `3`), and requests are capped per client IP per hour (`SIGNUP_MAX_PER_IP_PER_HOUR`, default `10`) and globally per hour (`SIGNUP_MAX_EMAILS_PER_HOUR`, default `60`). When an address already has 10 active unused links, a newer request replaces the oldest unused link so third parties cannot lock an address out. In addition, the bundled `kinet-web` Nginx proxy applies per-client-IP rate and connection limits on `/api/v1/auth/` (including `/api/v1/auth/signup`). On a public deployment behind a CDN or external load balancer, review [Reverse proxy rate, connection, and body size limits](../operations/deployment.md#proxy-limits) so client IPs are forwarded accurately and add an outer WAF or proxy limit as defense in depth. See [Creating a tenant by signing up](../concepts/tenants.md#sign-up) for what visitors see.
