#!/usr/bin/env bash
# Verify the live AWS deployment end-to-end through CloudFront:
#   1. /healthz, /readyz, and /.well-known/jwks.json HTTP checks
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
APP_HOST="$(node -e 'console.log(new URL(process.argv[1]).hostname)' "$APP_URL")"
APP_HOST="${APP_HOST%$'\r'}"
log "Verifying live deployment at ${APP_URL}"

log "1. Checking /healthz, /readyz, and /.well-known/jwks.json..."
curl -fsS "${APP_URL}/healthz" | grep -q '"ok"' || die "/healthz check failed"
curl -fsS "${APP_URL}/readyz" | grep -q '"ready"' || die "/readyz check failed"
curl -fsS "${APP_URL}/.well-known/jwks.json" | grep -q '"RS256"' || die "JWKS check failed"
log "HTTP probe checks passed."

ADMIN_PASSWORD="$(get_ssm_param "${SSM_PREFIX}/admin/password")"
DEMO_OPERATOR_PASSWORD="$(get_ssm_param "${SSM_PREFIX}/demo/operator-password-v2")"

if [[ "$APP_HOST" != *.cloudfront.net ]]; then
  SUBDOMAIN_URL="https://default.${APP_HOST}"
  log "2. Checking wildcard DNS, TLS, and tenant subdomain sign-in at ${SUBDOMAIN_URL}..."

  APEX_OPTIONS="$(curl -fsS "${APP_URL}/api/v1/auth/login-options")"
  node -e '
    const body = JSON.parse(process.argv[1]);
    if (body?.data?.tenant !== null) {
      console.error("Expected apex login-options tenant to be null, got:", process.argv[1]);
      process.exit(1);
    }
  ' "$APEX_OPTIONS" || die "Apex /api/v1/auth/login-options check failed"

  SUB_OPTIONS="$(curl -fsS "${SUBDOMAIN_URL}/api/v1/auth/login-options")"
  node -e '
    const body = JSON.parse(process.argv[1]);
    if (body?.data?.tenant !== "default") {
      console.error("Expected default subdomain login-options tenant to be \"default\", got:", process.argv[1]);
      process.exit(1);
    }
  ' "$SUB_OPTIONS" || die "Subdomain /api/v1/auth/login-options check failed"

  DEMO_OPERATOR_EMAIL="$DEMO_OPERATOR_EMAIL" \
  DEMO_OPERATOR_PASSWORD="$DEMO_OPERATOR_PASSWORD" \
    node -e 'process.stdout.write(JSON.stringify({ email: process.env.DEMO_OPERATOR_EMAIL, password: process.env.DEMO_OPERATOR_PASSWORD }))' \
    | curl -fsS -X POST -H 'Content-Type: application/json' --data-binary @- "${SUBDOMAIN_URL}/api/v1/auth/login" \
    | node -e '
        const fs = require("node:fs");
        const body = JSON.parse(fs.readFileSync(0, "utf8"));
        if (!body?.data?.access_token) {
          console.error("Expected access_token from subdomain login without tenant field (error:", body?.error?.code ?? "unknown", ")");
          process.exit(1);
        }
      ' || die "Subdomain login without tenant field failed at ${SUBDOMAIN_URL}"
  log "Wildcard tenant subdomain checks passed."
fi

log "3. Running full-stack E2E suite (scripts/e2e-verify.mjs) through CloudFront..."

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
log "  - Open ${APP_URL}/login and confirm the sign-in form loads without any Demo Accounts panel."
if [[ "$APP_HOST" != *.cloudfront.net ]]; then
  log "  - Open https://default.${APP_HOST}/login and confirm the Tenant input is hidden and sign-in targets 'default'."
fi
log "  - Sign in as ${DEMO_OPERATOR_EMAIL} (password from SSM ${SSM_PREFIX}/demo/operator-password-v2) and confirm /ops loads and syncs tickets via OPFS + PowerSync."
log "  - Sign out, sign in as ${DEMO_REQUESTER_EMAIL} (password from SSM ${SSM_PREFIX}/demo/requester-password-v2), and confirm /portal shows the seeded requests/inquiries."
log "  - Note: e2e-verify.mjs creates test users/tickets; run a demo reset to restore a clean public demo."
