#!/usr/bin/env bash
# Seed the initial administrator account via kinet-api CLI on EC2, and
# optionally seed public demo accounts + realistic demo tickets (--demo-data).
#
# Usage: bash infra/aws/seed.sh [--demo-data]
set -euo pipefail

# shellcheck source=lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

load_demo_env
require_cmd aws
require_cmd node

SEED_DEMO=0
for arg in "$@"; do
  case "$arg" in
    --demo-data) SEED_DEMO=1 ;;
    -h|--help)
      echo "Usage: bash infra/aws/seed.sh [--demo-data]"
      exit 0
      ;;
    *) die "Unknown argument: ${arg}" ;;
  esac
done

APP_URL="$(get_stack_output AppUrl)"
ASG_NAME="$(get_stack_output AutoScalingGroupName)"
INSTANCE_ID="$(get_asg_running_instance_id "$ASG_NAME")"
if [ -z "$INSTANCE_ID" ]; then
  die "No running EC2 instance found in Auto Scaling Group '${ASG_NAME}'"
fi

log "Seeding administrator account (${ADMIN_EMAIL}) on ${INSTANCE_ID}..."
SEED_SCRIPT="$(mktemp)"
cat > "$SEED_SCRIPT" <<EOF
set -euo pipefail
cd /opt/kinet
set -a
source /opt/kinet/.env
set +a
docker compose exec -T kinet-api kinet-api seed-admin \
  --email "\${ADMIN_EMAIL}" \
  --name "${ADMIN_NAME}" \
  --password "\${ADMIN_PASSWORD}"
EOF

run_ssm_script "$INSTANCE_ID" "Seed kinet administrator account" "$SEED_SCRIPT"
rm -f "$SEED_SCRIPT"

if [ "$SEED_DEMO" -eq 1 ]; then
  log "Seeding public demo accounts and demo tickets against ${APP_URL}..."
  ADMIN_PASSWORD="$(get_ssm_param "${SSM_PREFIX}/admin/password")"
  DEMO_OPERATOR_PASSWORD="$(get_ssm_param "${SSM_PREFIX}/demo/operator-password-v2")"
  DEMO_REQUESTER_PASSWORD="$(get_ssm_param "${SSM_PREFIX}/demo/requester-password-v2")"

  KINET_WEB_URL="$APP_URL" \
  KINET_ADMIN_EMAIL="$ADMIN_EMAIL" \
  KINET_ADMIN_PASSWORD="$ADMIN_PASSWORD" \
  DEMO_OPERATOR_EMAIL="$DEMO_OPERATOR_EMAIL" \
  DEMO_OPERATOR_NAME="$DEMO_OPERATOR_NAME" \
  DEMO_OPERATOR_PASSWORD="$DEMO_OPERATOR_PASSWORD" \
  DEMO_REQUESTER_EMAIL="$DEMO_REQUESTER_EMAIL" \
  DEMO_REQUESTER_NAME="$DEMO_REQUESTER_NAME" \
  DEMO_REQUESTER_PASSWORD="$DEMO_REQUESTER_PASSWORD" \
    node "${SCRIPT_DIR}/seed-demo.mjs"
fi

log "Seeding complete. Open ${APP_URL}/login to sign in."
