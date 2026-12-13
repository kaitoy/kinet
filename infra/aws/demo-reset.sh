#!/usr/bin/env bash
# Daily public demo reset script (invoked by kinet-demo-reset.timer on EC2).
# Wipes visitor-created tickets/users via demo-reset.sql and re-seeds demo data
# through the public REST/upload APIs. A failure logs to the journal without
# stopping the running application stack.
set -euo pipefail

APP_DIR="/opt/kinet"
cd "$APP_DIR"

if [ ! -f "$APP_DIR/.env" ]; then
  echo "[demo-reset] ERROR: $APP_DIR/.env not found" >&2
  exit 1
fi

set -a
# shellcheck source=/dev/null
source "$APP_DIR/.env"
set +a

echo "[demo-reset] Starting daily demo reset ($(date -u '+%Y-%m-%dT%H:%M:%SZ'))"

# 1. Wipe ticket rows and non-demo users via DELETE (PowerSync-safe)
docker run --rm \
  --memory=64m \
  -e PGHOST="${DB_HOST}" \
  -e PGPORT="${DB_PORT:-5432}" \
  -e PGDATABASE="kinet" \
  -e PGUSER="kinet_app" \
  -e PGPASSWORD="${DB_APP_PASSWORD}" \
  -e PGSSLMODE="verify-full" \
  -e PGSSLROOTCERT="/certs/global-bundle.pem" \
  -v "${APP_DIR}/demo-reset.sql:/reset/demo-reset.sql:ro" \
  -v "${APP_DIR}/certs/global-bundle.pem:/certs/global-bundle.pem:ro" \
  postgres:17 \
  psql -v ON_ERROR_STOP=1 \
    -v "admin_email=${ADMIN_EMAIL}" \
    -v "demo_operator_email=${DEMO_OPERATOR_EMAIL}" \
    -v "demo_requester_email=${DEMO_REQUESTER_EMAIL}" \
    -f /reset/demo-reset.sql

# 2. Re-seed demo accounts and demo tickets against the local kinet-web service
COMPOSE_NETWORK="$(docker inspect --format '{{range $k, $v := .NetworkSettings.Networks}}{{$k}}{{end}}' "$(docker compose ps -q kinet-web)")"
if [ -z "$COMPOSE_NETWORK" ]; then
  echo "[demo-reset] ERROR: could not determine compose network for kinet-web" >&2
  exit 1
fi

docker run --rm \
  --memory=128m \
  --network "${COMPOSE_NETWORK}" \
  -e KINET_WEB_URL="http://kinet-web" \
  -e KINET_ADMIN_EMAIL="${ADMIN_EMAIL}" \
  -e KINET_ADMIN_PASSWORD="${ADMIN_PASSWORD}" \
  -e DEMO_OPERATOR_EMAIL="${DEMO_OPERATOR_EMAIL}" \
  -e DEMO_OPERATOR_NAME="${DEMO_OPERATOR_NAME}" \
  -e DEMO_OPERATOR_PASSWORD="${DEMO_OPERATOR_PASSWORD}" \
  -e DEMO_REQUESTER_EMAIL="${DEMO_REQUESTER_EMAIL}" \
  -e DEMO_REQUESTER_NAME="${DEMO_REQUESTER_NAME}" \
  -e DEMO_REQUESTER_PASSWORD="${DEMO_REQUESTER_PASSWORD}" \
  -v "${APP_DIR}/seed-demo.mjs:/seed/seed-demo.mjs:ro" \
  node:22-alpine \
  node /seed/seed-demo.mjs

echo "[demo-reset] Daily demo reset completed successfully"
