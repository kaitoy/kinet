---
title: Quick start
description: Start the full kinet stack locally with Docker Compose, seed an administrator, and open the Operator Workbench.
---

# Quick start

You can run the complete kinet stack locally — PostgreSQL 17, PowerSync bucket storage, PowerSync Service, the API server, and the web application — in a few minutes with Docker Compose.

## Prerequisites

- **Docker** with **Docker Compose v2** (`docker compose`)
- Free local ports `3000` (web app), `8080` (API), `8081` (PowerSync), and `5432` (PostgreSQL), or custom overrides via environment variables

## 1. Start the stack

From the repository root, build and start all services in the background:

```bash
docker compose up --build -d
```

Check that every container reports healthy before continuing:

```bash
docker compose ps
```

On startup, the API server automatically runs database migrations. If `JWT_PRIVATE_KEY_PEM` is not set, it generates an ephemeral RS256 signing keypair for local development.

## 2. Seed the initial administrator

kinet does not hardcode default accounts in database migrations. Create your first administrator with the `seed-admin` command:

```bash
docker compose exec kinet-api kinet-api seed-admin \
  --email admin@kinet.local \
  --name "Kinet Admin" \
  --password "change-me-local-pw"
```

See [Initial setup & seeding](./initial-setup.md) for password requirements, seeding operators, and creating additional users.

## 3. Open kinet

| URL | Purpose |
|---|---|
| `http://localhost:3000` | Single-origin web app (redirects to `/login`, then `/ops` for admins/operators or `/portal` for requesters) |
| `http://localhost:8080/healthz` | API liveness check (`/readyz` checks PostgreSQL readiness) |
| `http://localhost:8080/.well-known/jwks.json` | Public RS256 JWKS endpoint consumed by PowerSync |

Open `http://localhost:3000/login` and sign in with the tenant name `default`, `admin@kinet.local`, and the password you chose above. You will land in the **Operator Workbench** (`/ops`).

## 4. Create additional accounts

To test both workspaces:

1. In the left sidebar under **Administration**, open **Users**.
2. Click **New User** to create an `Operator` account and a `Requester` account.
3. Open a private browser window, navigate to `http://localhost:3000/login`, and sign in as the requester to see the **Requester Portal** (`/portal`).

## 5. Run end-to-end verification (optional)

With the Compose stack running and an administrator seeded, you can run the repository's verification script (requires Node.js 26+):

```bash
KINET_ADMIN_EMAIL=admin@kinet.local \
KINET_ADMIN_PASSWORD=change-me-local-pw \
node scripts/e2e-verify.mjs
```

The script verifies health endpoints, JWKS, user management RBAC, live PowerSync streaming, concurrent edit merging and `409 Conflict` handling, shadow-requester linking, requester isolation, archive search and reopen, and zero-WASM portal isolation.

## Next steps

- Learn how the Compose services fit together in [Docker Compose](./docker-compose.md).
- Explore the [Operator Workbench](../guides/operator-workbench.md) and [Keyboard shortcuts](../guides/keyboard-shortcuts.md).
- Review [Deployment](../operations/deployment.md) before exposing kinet outside localhost.
