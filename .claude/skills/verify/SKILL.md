---
name: verify
description: Use when a change to kinet (kinet-api, web, infra, sync rules, nginx, PowerSync) must be confirmed in the running app rather than only by unit tests — starting the full stack from a fresh clone, seeding test data, probing the changed behavior headlessly, and showing HTTP results or screenshots.
---

# Verify kinet changes in the running stack

Run the real Docker Compose stack, load the demo dataset, then exercise **the part you changed** — the happy path *and* the inputs that must be rejected — and show the evidence (HTTP status + body, or a screenshot you have looked at). Everything below is headless and uses only seeded test data.

Requirements: `docker` (with compose v2), `node` 26+, `curl`, `git`. All commands run from the repo root.

## 1. Start the stack (fresh clone)

A separate compose project and ports keep this from colliding with a stack someone already runs on 3000/8080.

```bash
export COMPOSE_PROJECT_NAME=kinetverify KINET_WEB_PORT=13000 KINET_API_PORT=18080 \
       POWERSYNC_PORT=18081 POSTGRES_PORT=15432 CORS_ALLOWED_ORIGINS=http://localhost:13000
B=http://localhost:13000
docker compose up -d --build --wait      # also the "rebuild after a change" command
```

`--wait` returns only when all six services are healthy. If it fails: `docker compose ps` and `docker compose logs --tail=80 kinet-api powersync`.

## 2. Seed test data

```bash
docker compose exec -T kinet-api kinet-api seed-admin \
  --email admin@kinet.local --name "Kinet Admin" --password kinet-e2e-admin-pw
KINET_WEB_URL=$B KINET_ADMIN_EMAIL=admin@kinet.local KINET_ADMIN_PASSWORD=kinet-e2e-admin-pw \
DEMO_OPERATOR_EMAIL=operator@kinet.local DEMO_OPERATOR_PASSWORD=kinet-operator-pw \
DEMO_REQUESTER_EMAIL=requester@kinet.local DEMO_REQUESTER_PASSWORD=kinet-requester-pw \
  node infra/aws/seed-demo.mjs
```

Result: 12 tickets (`INC-1..3`, `CHG-1..2`, `INQ-1`, `PRB-1..2`, `REL-1..2`, `REQ-1..2`) with comments and links. The requester owns `INQ-1`, `REQ-1`, `REQ-2`. Both commands are idempotent, so re-running them on an existing volume is safe.

| Account | Password | Lands on |
|---|---|---|
| `admin@kinet.local` | `kinet-e2e-admin-pw` | `/ops` (admin) |
| `operator@kinet.local` | `kinet-operator-pw` | `/ops` |
| `requester@kinet.local` | `kinet-requester-pw` | `/portal` |

## 3. Baseline regression check

```bash
KINET_WEB_URL=$B KINET_API_URL=http://localhost:18080 KINET_ADMIN_PASSWORD=kinet-e2e-admin-pw \
  node scripts/e2e-verify.mjs        # expect "ALL 10 E2E CHECKS PASSED" (~3 s)
```

It adds `E2E …` tickets (e.g. `INC-4`, `INQ-2`) to the dataset; that is normal. Its source is the reference for request shapes (sync upload ops, attachments, PowerSync stream reads).

## 4. Probe the change — API

All responses use the `{ meta, data, error }` envelope.

```bash
tok() { curl -s -X POST $B/api/v1/auth/login -H 'content-type: application/json' \
  -d "{\"tenant\":\"default\",\"email\":\"${1}\",\"password\":\"${2}\"}" | node -pe 'JSON.parse(require("fs").readFileSync(0)).data.access_token'; }
OT=$(tok operator@kinet.local kinet-operator-pw); RT=$(tok requester@kinet.local kinet-requester-pw)
call() { curl -s -w ' HTTP %{http_code}\n' "$@"; }

call "$B/api/v1/tickets/search?q=ticket_key:like:INC-1" -H "authorization: Bearer $OT"      # 200, gives id/version/status
call "$B/api/v1/tickets/search?q=ticket_key:like:INC-1" -H "authorization: Bearer $RT"      # 403 forbidden (role boundary)
call "$B/api/v1/portal/tickets"                                             # 401 (no token)
```

Writes from the Workbench go through `POST /api/v1/sync/upload`. Example that **must fail** — an Incident cannot take a Release status:

```bash
call -X POST $B/api/v1/sync/upload -H "authorization: Bearer $OT" -H 'content-type: application/json' -d '{
  "request_id":"'$(node -pe 'crypto.randomUUID()')'",
  "ops":[{"op":"PATCH","table":"tickets","id":"<id>","expected_version":<version>,
          "previous":{"version":<version>,"status":"<status>"},"data":{"status":"deployed"}}]}'
# -> 400 {"error":{"code":"validation_error","message":"invalid status 'deployed' for ticket type 'incident'"}}
```

Pick the failing inputs from what the change touches:

| Changed area | Must-fail probes |
|---|---|
| Auth / JWT | wrong password → 401; no/garbage bearer → 401; revoked session after password reset (e2e step 3) |
| RBAC / users | requester or operator on `/api/v1/users` → 403 |
| Workflow / ticket fields | invalid status for the type, missing required field → 400 `validation_error` |
| Sync upload versions | stale `expected_version` on the same field → 409 (see e2e step 4) |
| Portal | requester reads another user's ticket or an operator-only ticket → 403/404; `internal` comments never appear |
| Schema / attachments | non-admin `POST /api/v1/schema/fields` → 403; oversize/unknown attachment → 4xx |

Also check `docker compose logs --since=2m kinet-api` for panics or unexpected errors.

## 5. Probe the change — UI (headless screenshot)

One-time install, outside the repo (~40 s, ~140 MB Chromium):

```bash
PW=/tmp/kinet-pw; mkdir -p $PW && (cd $PW && pnpm init && pnpm add playwright@1 \
  && pnpm exec playwright install --with-deps chromium)    # drop --with-deps if not root / libs present
cp .claude/skills/verify/shot.mjs $PW/
```

```bash
node $PW/shot.mjs operator@kinet.local kinet-operator-pw /ops /tmp/ops.png $B        # ~10 s
node $PW/shot.mjs requester@kinet.local kinet-requester-pw /portal /tmp/portal.png $B  # ~5 s
```

Then **open the PNG with the Read tool and describe what it shows** — a script exit code is not evidence. The script prints console errors and every `>=400` response. On the login page `401 POST /api/v1/auth/refresh` and `404 /demo.json` are expected noise; anything else is a finding. For a deeper flow (click a ticket, open a dialog), copy `shot.mjs` and add steps before `page.screenshot`; `/ops` lists 14+ rows once the first PowerSync checkpoint lands.

## 6. Report

For each probe: command, HTTP status / key body field (or the screenshot and what is visible), expected vs. actual. Say explicitly which must-fail probes were rejected and which were not.

## Rebuild / teardown

- After editing code: `docker compose up -d --build --wait` (same env exports). Data survives.
- Frontend-only or API-only: `docker compose up -d --build --wait kinet-web` / `kinet-api`.
- Clean slate: `docker compose down -v`.

## Gotchas

- **Windows Git Bash** rewrites `/ops` into `C:/Program Files/Git/ops`; prefix with `MSYS_NO_PATHCONV=1`.
- Forgetting `CORS_ALLOWED_ORIGINS` with the non-default port makes browser calls fail with CORS errors.
- Cold build (no layer cache): `kinet-api` ~3.5 min, `kinet-web` ~1 min on an 8+ core machine, plus base-image pulls on a new host. Budget 5–10 min for the first `up`; later rebuilds reuse layers (~2 min total). Use a 600 s command timeout.
- Unit tests are separate: `cd crates/kinet-api && cargo test --lib` and `cd web && pnpm install --frozen-lockfile && pnpm run build && pnpm test --run`.
