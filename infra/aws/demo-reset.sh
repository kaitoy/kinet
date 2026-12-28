#!/usr/bin/env bash
# Daily public demo reset script (invoked by kinet-demo-reset.timer on EC2).
# Wipes visitor-created tickets/users via demo-reset.sql and re-seeds demo data
# through the public REST/upload APIs. A failure logs to the journal without
# stopping the running application stack.
set -euo pipefail

APP_DIR="${APP_DIR:-/opt/kinet}"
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

# 1. Wipe ticket rows and non-demo users via DELETE (PowerSync-safe).
# Retry on transient lock timeouts or deadlocks against concurrent API writes.
SQL_RESET_OK=0
for attempt in 1 2 3 4 5; do
  if docker compose exec -T \
    -e PGPASSWORD="${DB_APP_PASSWORD}" \
    postgres \
    psql -h 127.0.0.1 -p "${DB_PORT:-5432}" -U kinet_app -d kinet \
      -v ON_ERROR_STOP=1 \
      -v "admin_email=${ADMIN_EMAIL}" \
      -v "demo_operator_email=${DEMO_OPERATOR_EMAIL}" \
      -v "demo_requester_email=${DEMO_REQUESTER_EMAIL}" \
      -f - < "${APP_DIR}/demo-reset.sql"; then
    SQL_RESET_OK=1
    break
  fi
  echo "[demo-reset] WARNING: SQL reset attempt ${attempt}/5 failed; retrying in 5s..." >&2
  sleep 5
done

if [ "$SQL_RESET_OK" -ne 1 ]; then
  echo "[demo-reset] ERROR: SQL reset failed after 5 attempts" >&2
  exit 1
fi

# 2. Purge attachment objects and abort incomplete multipart uploads in S3 (when configured)
if [ -n "${STORAGE_BUCKET:-}" ]; then
  echo "[demo-reset] Purging attachment objects in bucket '${STORAGE_BUCKET}'"
  (
    aws_args=(--region "${STORAGE_REGION:-us-east-1}")
    if [ -n "${STORAGE_ENDPOINT:-}" ]; then
      aws_args+=(--endpoint-url "${STORAGE_ENDPOINT}")
    fi

    # Read optional static storage credentials literally (no shell expansion) from storage.env
    s3_access_key="${STORAGE_ACCESS_KEY_ID:-}"
    s3_secret_key="${STORAGE_SECRET_ACCESS_KEY:-}"
    if [ -f "$APP_DIR/storage.env" ]; then
      while IFS= read -r raw_line || [ -n "$raw_line" ]; do
        line="${raw_line%$'\r'}"
        case "$line" in
          STORAGE_ACCESS_KEY_ID=*) s3_access_key="${line#STORAGE_ACCESS_KEY_ID=}" ;;
          STORAGE_SECRET_ACCESS_KEY=*) s3_secret_key="${line#STORAGE_SECRET_ACCESS_KEY=}" ;;
        esac
      done < "$APP_DIR/storage.env"
    fi
    if [ -n "$s3_access_key" ]; then
      export AWS_ACCESS_KEY_ID="$s3_access_key"
      export AWS_SECRET_ACCESS_KEY="$s3_secret_key"
    fi

    MSYS_NO_PATHCONV=1 aws "${aws_args[@]}" s3 rm "s3://${STORAGE_BUCKET}" --recursive

    uploads="$(MSYS_NO_PATHCONV=1 aws "${aws_args[@]}" s3api list-multipart-uploads \
      --bucket "${STORAGE_BUCKET}" \
      --query 'Uploads[].[Key,UploadId]' \
      --output text)"
    if [ -n "$uploads" ] && [ "$uploads" != "None" ]; then
      while IFS=$'\t' read -r key upload_id; do
        upload_id="${upload_id%$'\r'}"
        [ -z "$key" ] || [ "$key" = "None" ] || [ -z "$upload_id" ] && continue
        MSYS_NO_PATHCONV=1 aws "${aws_args[@]}" s3api abort-multipart-upload \
          --bucket "${STORAGE_BUCKET}" \
          --key "$key" \
          --upload-id "$upload_id" >/dev/null
      done <<< "$uploads"
    fi
  )
fi

# 3. Re-seed demo accounts and demo tickets against the local kinet-web service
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
  node:26-alpine \
  node /seed/seed-demo.mjs

echo "[demo-reset] Daily demo reset completed successfully"
