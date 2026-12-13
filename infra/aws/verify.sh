#!/usr/bin/env bash
# Verify the live AWS deployment end-to-end through CloudFront:
#   1. /healthz, /readyz, /.well-known/jwks.json, and /demo.json HTTP checks
#   2. Full scripts/e2e-verify.mjs suite (auth, RBAC, PowerSync streaming,
#      conflict merge, portal isolation, archive search/reopen, bundle isolation)
#
# Usage: bash infra/aws/verify.sh
set -euo pipefail

# shellcheck source=lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

load_demo_env
require_cmd aws
require_cmd curl
require_cmd node

APP_URL="$(get_stack_output AppUrl)"
log "Verifying live deployment at ${APP_URL}"

log "1. Checking /healthz, /readyz, /.well-known/jwks.json, and /demo.json..."
curl -fsS "${APP_URL}/healthz" | grep -q '"ok"' || die "/healthz check failed"
curl -fsS "${APP_URL}/readyz" | grep -q '"ready"' || die "/readyz check failed"
curl -fsS "${APP_URL}/.well-known/jwks.json" | grep -q '"RS256"' || die "JWKS check failed"
curl -fsS "${APP_URL}/demo.json" | grep -q '"accounts"' || die "/demo.json check failed"
log "HTTP probe checks passed."

log "2. Running full-stack E2E suite (scripts/e2e-verify.mjs) through CloudFront..."
ADMIN_PASSWORD="$(get_ssm_param "${SSM_PREFIX}/admin/password")"
DEMO_OPERATOR_PASSWORD="$(get_ssm_param "${SSM_PREFIX}/demo/operator-password")"

KINET_WEB_URL="$APP_URL" \
KINET_API_URL="$APP_URL" \
KINET_ADMIN_EMAIL="$ADMIN_EMAIL" \
KINET_ADMIN_PASSWORD="$ADMIN_PASSWORD" \
KINET_OPERATOR_EMAIL="$DEMO_OPERATOR_EMAIL" \
KINET_OPERATOR_PASSWORD="$DEMO_OPERATOR_PASSWORD" \
  node "${REPO_ROOT}/scripts/e2e-verify.mjs"

log "Verification passed!"
log ""
log "Manual browser checklist:"
log "  - Open ${APP_URL}/login and confirm the Demo Accounts panel appears."
log "  - Click 'Use' on Operator, sign in, and confirm /ops loads and syncs tickets via OPFS + PowerSync."
log "  - Sign out, click 'Use' on Requester, sign in, and confirm /portal shows the seeded requests/inquiries."
log "  - Note: e2e-verify.mjs creates test users/tickets; run a demo reset to restore a clean public demo."
