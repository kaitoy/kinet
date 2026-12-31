#!/usr/bin/env bash
# Provision or update the AWS demo stack (CloudFormation ASG + MixedInstancesPolicy)
# and roll out the kinet Docker Compose application via S3 bundle + SSM Run Command.
#
# Usage: bash infra/aws/deploy.sh [TAG]
set -euo pipefail

# shellcheck source=lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

load_demo_env
require_cmd aws
require_cmd docker
require_cmd openssl
require_cmd node
require_cmd curl
require_cmd sha256sum

# Docker Compose CLI plugin release installed on EC2. Mirrored through the deploy
# bucket because GitHub is unreachable from the IPv6-only instance.
COMPOSE_VERSION="v2.32.4"

TAG="${1:-${IMAGE_TAG:-latest}}"
API_IMAGE="${DOCKERHUB_NAMESPACE}/kinet-api:${TAG}"
WEB_IMAGE="${DOCKERHUB_NAMESPACE}/kinet-web:${TAG}"
BRIDGE_IMAGE="${DOCKERHUB_NAMESPACE}/kinet-resend-smtp-bridge:${TAG}"

case "$SMTP_RESEND_BRIDGE" in
  true|false) ;;
  *) die "SMTP_RESEND_BRIDGE must be 'true' or 'false' (got: '${SMTP_RESEND_BRIDGE}')" ;;
esac

# Validate local domain/certificate configuration before making any AWS or Docker calls.
if [ -n "${CUSTOM_DOMAIN:-}" ]; then
  validate_custom_domain "$CUSTOM_DOMAIN"
  if [ -n "${ACM_CERTIFICATE_ARN:-}" ]; then
    validate_acm_certificate_arn "$ACM_CERTIFICATE_ARN"
  fi
fi

log "=== Phase 1/6: Preflight checks ==="
ACCOUNT_ID="$(aws_cli sts get-caller-identity --query 'Account' --output text)"
ACCOUNT_ID="${ACCOUNT_ID%$'\r'}"
log "AWS Account: ${ACCOUNT_ID} | Region: ${AWS_REGION} | Stack: ${PROJECT_NAME}"

log "Verifying Docker Hub images exist: ${API_IMAGE} and ${WEB_IMAGE}"
docker manifest inspect "$API_IMAGE" >/dev/null || die "Image not found on Docker Hub: ${API_IMAGE}. Run build-push.sh first."
docker manifest inspect "$WEB_IMAGE" >/dev/null || die "Image not found on Docker Hub: ${WEB_IMAGE}. Run build-push.sh first."
if [ "$SMTP_RESEND_BRIDGE" = "true" ]; then
  log "Verifying Docker Hub image exists: ${BRIDGE_IMAGE}"
  docker manifest inspect "$BRIDGE_IMAGE" >/dev/null || die "Image not found on Docker Hub: ${BRIDGE_IMAGE}. Run build-push.sh first."
fi

log "=== Phase 2/6: Ensuring SSM Parameter Store secrets under ${SSM_PREFIX} ==="
ensure_ssm_secret "${SSM_PREFIX}/db/master-password" "$(generate_random_password)" "PostgreSQL superuser password for kinet_master"
ensure_ssm_secret "${SSM_PREFIX}/db/app-password" "$(generate_random_password)" "PostgreSQL password for kinet_app"
ensure_ssm_secret "${SSM_PREFIX}/db/replication-password" "$(generate_random_password)" "PostgreSQL password for powersync_repl"
ensure_ssm_secret "${SSM_PREFIX}/db/storage-password" "$(generate_random_password)" "PostgreSQL password for powersync_storage"
ensure_ssm_secret "${SSM_PREFIX}/admin/password" "$(generate_random_password)" "Initial kinet administrator password"
ensure_ssm_secret "${SSM_PREFIX}/demo/operator-password-v2" "$(generate_random_password)" "Public demo operator password (rotated)"
ensure_ssm_secret "${SSM_PREFIX}/demo/requester-password-v2" "$(generate_random_password)" "Public demo requester password (rotated)"

if ! aws_cli ssm get-parameter --name "${SSM_PREFIX}/jwt/private-key-pem" --query 'Parameter.Name' --output text >/dev/null 2>&1; then
  PEM_CONTENT="$(openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 2>/dev/null)"
  ensure_ssm_secret "${SSM_PREFIX}/jwt/private-key-pem" "$PEM_CONTENT" "Persistent RS256 private key PEM for kinet-api"
else
  log "SSM parameter already exists (keeping current value): ${SSM_PREFIX}/jwt/private-key-pem"
fi

if [ -n "${DECISION_API_KEY:-}" ]; then
  upsert_ssm_secret "${SSM_PREFIX}/decision-api/key" "$DECISION_API_KEY" "Decision API key for kinet-api ticket suggestions"
fi

if [ -n "${STORAGE_ACCESS_KEY_ID:-}" ]; then
  upsert_ssm_secret "${SSM_PREFIX}/storage/access-key-id" "$STORAGE_ACCESS_KEY_ID" "Optional S3 access key ID for kinet-api attachment storage"
fi

if [ -n "${STORAGE_SECRET_ACCESS_KEY:-}" ]; then
  upsert_ssm_secret "${SSM_PREFIX}/storage/secret-access-key" "$STORAGE_SECRET_ACCESS_KEY" "Optional S3 secret access key for kinet-api attachment storage"
fi

if [ -n "${SMTP_PASSWORD:-}" ]; then
  upsert_ssm_secret "${SSM_PREFIX}/smtp/password" "$SMTP_PASSWORD" "Optional SMTP relay password for kinet-api outbound email"
fi

if [ -n "${CAPTCHA_SECRET_KEY:-}" ]; then
  upsert_ssm_secret "${SSM_PREFIX}/captcha/secret-key" "$CAPTCHA_SECRET_KEY" "Optional sign-up CAPTCHA secret or API key for kinet-api"
fi

log "=== Phase 3/6: Resolving regional AWS parameters ==="
case "$USE_SPOT" in
  true|false) ;;
  *) die "USE_SPOT must be 'true' or 'false' (got: '${USE_SPOT}')" ;;
esac

case "$AUTO_SEED_DEMO" in
  true|false) ;;
  *) die "AUTO_SEED_DEMO must be 'true' or 'false' (got: '${AUTO_SEED_DEMO}')" ;;
esac

RESOLVED_CANDIDATES_CSV="$(resolve_instance_type_candidates)"
IFS=',' read -r -a CANDIDATE_TYPES <<< "$RESOLVED_CANDIDATES_CSV"
PRIMARY_TYPE="${CANDIDATE_TYPES[0]}"
FALLBACK_TYPE_1="${CANDIDATE_TYPES[1]:-}"
FALLBACK_TYPE_2="${CANDIDATE_TYPES[2]:-}"
FALLBACK_TYPE_3="${CANDIDATE_TYPES[3]:-}"
CF_PREFIX_LIST_ID="$(resolve_cf_prefix_list_id)"

ACM_CERT_ARN=""
if [ -n "${CUSTOM_DOMAIN:-}" ]; then
  ACM_CERT_ARN="$(ensure_us_east_1_acm_cert "$CUSTOM_DOMAIN" "${ACM_CERTIFICATE_ARN:-}")"
  log "Custom Domain: ${CUSTOM_DOMAIN} (+ *.${CUSTOM_DOMAIN}) | ACM Cert (us-east-1): ${ACM_CERT_ARN}"
elif [ -n "${ACM_CERTIFICATE_ARN:-}" ]; then
  log "Note: ACM_CERTIFICATE_ARN is set without CUSTOM_DOMAIN and will be ignored."
fi

log "EC2 Candidate Types: ${RESOLVED_CANDIDATES_CSV} | UseSpot: ${USE_SPOT}${SPOT_MAX_PRICE:+ (MaxPrice=${SPOT_MAX_PRICE})}"
log "CloudFront PrefixListId: ${CF_PREFIX_LIST_ID}"

log "=== Phase 4/6: Deploying CloudFormation stack '${PROJECT_NAME}' ==="
PREV_LEGACY_INSTANCE_ID="$(get_stack_output_optional InstanceId)"
TEMPLATE_FILE="${SCRIPT_DIR}/template.yaml"
if command -v cygpath >/dev/null 2>&1; then
  TEMPLATE_ARG="$(cygpath -w "$TEMPLATE_FILE")"
else
  TEMPLATE_ARG="$TEMPLATE_FILE"
fi

aws_cli cloudformation deploy \
  --stack-name "$PROJECT_NAME" \
  --template-file "$TEMPLATE_ARG" \
  --capabilities CAPABILITY_IAM \
  --no-fail-on-empty-changeset \
  --tags "Project=${PROJECT_NAME}" \
  --parameter-overrides \
    "ProjectName=${PROJECT_NAME}" \
    "PrimaryInstanceType=${PRIMARY_TYPE}" \
    "FallbackInstanceType1=${FALLBACK_TYPE_1}" \
    "FallbackInstanceType2=${FALLBACK_TYPE_2}" \
    "FallbackInstanceType3=${FALLBACK_TYPE_3}" \
    "UseSpot=${USE_SPOT}" \
    "SpotMaxPrice=${SPOT_MAX_PRICE}" \
    "CloudFrontPrefixListId=${CF_PREFIX_LIST_ID}" \
    "SsmPrefix=${SSM_PREFIX}" \
    "BudgetEmail=${BUDGET_EMAIL}" \
    "BudgetLimitUsd=${BUDGET_LIMIT_USD}" \
    "CustomDomain=${CUSTOM_DOMAIN}" \
    "AcmCertificateArn=${ACM_CERT_ARN}"

APP_URL="$(get_stack_output AppUrl)"
CF_DOMAIN="$(get_stack_output CloudFrontDomainName)"
ASG_NAME="$(get_stack_output AutoScalingGroupName)"
ORIGIN_DOMAIN="$(get_stack_output OriginDomainName)"
DEPLOY_BUNDLE_BUCKET="$(get_stack_output DeployBundleBucketName)"
EFFECTIVE_STORAGE_BUCKET="${STORAGE_BUCKET:-$(get_stack_output AttachmentBucketName)}"
EFFECTIVE_STORAGE_REGION="${STORAGE_REGION:-${AWS_REGION}}"
log "Stack ready: AppUrl=${APP_URL} | CloudFront=${CF_DOMAIN} | ASG=${ASG_NAME} | Origin=${ORIGIN_DOMAIN} | DeployBucket=${DEPLOY_BUNDLE_BUCKET} | AttachmentBucket=${EFFECTIVE_STORAGE_BUCKET}"

if [ -n "${CUSTOM_DOMAIN:-}" ]; then
  log ""
  log "Ensure these two DNS CNAME records point to CloudFront (on Cloudflare: Proxy status = DNS only / gray cloud):"
  log "  Type: CNAME | Name: ${CUSTOM_DOMAIN} | Target: ${CF_DOMAIN}"
  log "  Type: CNAME | Name: *.${CUSTOM_DOMAIN} | Target: ${CF_DOMAIN}"
  log ""
fi

# If migrating from an older non-ASG persistent Spot stack, cancel any leftover persistent Spot request.
if [ -n "$PREV_LEGACY_INSTANCE_ID" ]; then
  cancel_spot_requests_for_project \
    --extra-instance-id "$PREV_LEGACY_INSTANCE_ID" \
    --terminate-orphans
fi

log "=== Phase 5/6: Publishing deployment bundle to S3 and rolling out to EC2 ==="
CONFIG_ENV_TMP="$(mktemp)"
AWS_REGION="$AWS_REGION" \
DOCKERHUB_NAMESPACE="$DOCKERHUB_NAMESPACE" \
IMAGE_TAG="$TAG" \
POWERSYNC_TAG="$POWERSYNC_TAG" \
COMPOSE_VERSION="$COMPOSE_VERSION" \
APP_URL="$APP_URL" \
ADMIN_EMAIL="$ADMIN_EMAIL" \
ADMIN_NAME="$ADMIN_NAME" \
DEMO_OPERATOR_EMAIL="$DEMO_OPERATOR_EMAIL" \
DEMO_OPERATOR_NAME="$DEMO_OPERATOR_NAME" \
DEMO_REQUESTER_EMAIL="$DEMO_REQUESTER_EMAIL" \
DEMO_REQUESTER_NAME="$DEMO_REQUESTER_NAME" \
DEMO_RESET_ONCALENDAR="$DEMO_RESET_ONCALENDAR" \
DECISION_API_PROVIDER="$DECISION_API_PROVIDER" \
DECISION_API_BASE_URL="$DECISION_API_BASE_URL" \
DECISION_API_PATH="$DECISION_API_PATH" \
DECISION_API_MODEL="$DECISION_API_MODEL" \
DECISION_API_TIMEOUT_MS="$DECISION_API_TIMEOUT_MS" \
DECISION_API_AUTH_HEADER="$DECISION_API_AUTH_HEADER" \
DECISION_API_CONTEXT_FIELD="$DECISION_API_CONTEXT_FIELD" \
STORAGE_ENDPOINT="$STORAGE_ENDPOINT" \
STORAGE_BUCKET="$EFFECTIVE_STORAGE_BUCKET" \
STORAGE_REGION="$EFFECTIVE_STORAGE_REGION" \
ATTACHMENT_MAX_BYTES="$ATTACHMENT_MAX_BYTES" \
ATTACHMENT_UPLOAD_CONCURRENCY="$ATTACHMENT_UPLOAD_CONCURRENCY" \
MCP_CLIENT_HOSTS="$MCP_CLIENT_HOSTS" \
SIGNUP_ENABLED="$SIGNUP_ENABLED" \
MAX_TENANTS="$MAX_TENANTS" \
SMTP_RESEND_BRIDGE="$SMTP_RESEND_BRIDGE" \
SMTP_ENABLED="$SMTP_ENABLED" \
SMTP_HOST="$SMTP_HOST" \
SMTP_PORT="$SMTP_PORT" \
SMTP_SECURITY="$SMTP_SECURITY" \
SMTP_USERNAME="$SMTP_USERNAME" \
SMTP_FROM_EMAIL="$SMTP_FROM_EMAIL" \
SMTP_FROM_NAME="$SMTP_FROM_NAME" \
CAPTCHA_PROVIDER="$CAPTCHA_PROVIDER" \
CAPTCHA_SITE_KEY="$CAPTCHA_SITE_KEY" \
CAPTCHA_PROJECT_ID="$CAPTCHA_PROJECT_ID" \
CAPTCHA_RECAPTCHA_MODE="$CAPTCHA_RECAPTCHA_MODE" \
CAPTCHA_MIN_SCORE="$CAPTCHA_MIN_SCORE" \
AUTO_SEED_DEMO="$AUTO_SEED_DEMO" \
  node -e '
    const fs = require("node:fs");
    const keys = [
      "DOCKERHUB_NAMESPACE",
      "IMAGE_TAG",
      "POWERSYNC_TAG",
      "COMPOSE_VERSION",
      "APP_URL",
      "ADMIN_EMAIL",
      "ADMIN_NAME",
      "DEMO_OPERATOR_EMAIL",
      "DEMO_OPERATOR_NAME",
      "DEMO_REQUESTER_EMAIL",
      "DEMO_REQUESTER_NAME",
      "DEMO_RESET_ONCALENDAR",
      "DECISION_API_PROVIDER",
      "DECISION_API_BASE_URL",
      "DECISION_API_PATH",
      "DECISION_API_MODEL",
      "DECISION_API_TIMEOUT_MS",
      "DECISION_API_AUTH_HEADER",
      "DECISION_API_CONTEXT_FIELD",
      "STORAGE_ENDPOINT",
      "STORAGE_BUCKET",
      "STORAGE_REGION",
      "ATTACHMENT_MAX_BYTES",
      "ATTACHMENT_UPLOAD_CONCURRENCY",
      "MCP_CLIENT_HOSTS",
      "SIGNUP_ENABLED",
      "MAX_TENANTS",
      "SMTP_RESEND_BRIDGE",
      "SMTP_ENABLED",
      "SMTP_HOST",
      "SMTP_PORT",
      "SMTP_SECURITY",
      "SMTP_USERNAME",
      "SMTP_FROM_EMAIL",
      "SMTP_FROM_NAME",
      "CAPTCHA_PROVIDER",
      "CAPTCHA_SITE_KEY",
      "CAPTCHA_PROJECT_ID",
      "CAPTCHA_RECAPTCHA_MODE",
      "CAPTCHA_MIN_SCORE",
      "AUTO_SEED_DEMO",
    ];
    const shellQuote = (v) => "\x27" + String(v ?? "").replace(/\x27/g, "\x27\"\x27\"\x27") + "\x27";
    const lines = keys.map((k) => `${k}=${shellQuote(process.env[k] ?? "")}`);
    fs.writeFileSync(process.argv[1], lines.join("\n") + "\n", "utf8");
  ' "$CONFIG_ENV_TMP"

upload_bundle_file() {
  local local_path="$1"
  local remote_name="$2"
  local path_arg="$local_path"
  if command -v cygpath >/dev/null 2>&1; then
    path_arg="$(cygpath -w "$local_path")"
  fi
  aws_cli s3 cp --only-show-errors "$path_arg" "s3://${DEPLOY_BUNDLE_BUCKET}/bundle/${remote_name}"
}

COMPOSE_KEY="docker-compose-${COMPOSE_VERSION}"
if ! aws_cli s3api head-object --bucket "$DEPLOY_BUNDLE_BUCKET" --key "bundle/${COMPOSE_KEY}" >/dev/null 2>&1; then
  log "Mirroring Docker Compose ${COMPOSE_VERSION} to the deployment bundle..."
  COMPOSE_TMP="$(mktemp -d)"
  COMPOSE_ASSET="docker-compose-linux-x86_64"
  COMPOSE_URL="https://github.com/docker/compose/releases/download/${COMPOSE_VERSION}/${COMPOSE_ASSET}"
  curl -fsSL --retry 5 --retry-delay 3 "$COMPOSE_URL" -o "${COMPOSE_TMP}/${COMPOSE_ASSET}"
  curl -fsSL --retry 5 --retry-delay 3 "${COMPOSE_URL}.sha256" -o "${COMPOSE_TMP}/${COMPOSE_ASSET}.sha256"
  (cd "$COMPOSE_TMP" && sha256sum -c "${COMPOSE_ASSET}.sha256") || die "Docker Compose checksum mismatch"
  upload_bundle_file "${COMPOSE_TMP}/${COMPOSE_ASSET}" "$COMPOSE_KEY"
  rm -rf "$COMPOSE_TMP"
fi

upload_bundle_file "${SCRIPT_DIR}/docker-compose.yml" "docker-compose.yml"
upload_bundle_file "${SCRIPT_DIR}/powersync.yaml" "powersync.yaml"
upload_bundle_file "${REPO_ROOT}/infra/powersync/sync-rules.yaml" "sync-rules.yaml"
upload_bundle_file "${SCRIPT_DIR}/db-init.sql" "db-init.sql"
upload_bundle_file "${SCRIPT_DIR}/demo-reset.sql" "demo-reset.sql"
upload_bundle_file "${SCRIPT_DIR}/demo-reset.sh" "demo-reset.sh"
upload_bundle_file "${SCRIPT_DIR}/seed-demo.mjs" "seed-demo.mjs"
upload_bundle_file "${SCRIPT_DIR}/bootstrap.sh" "bootstrap.sh"
upload_bundle_file "$CONFIG_ENV_TMP" "config.env"
rm -f "$CONFIG_ENV_TMP"
log "Uploaded deployment bundle to s3://${DEPLOY_BUNDLE_BUCKET}/bundle/"

INSTANCE_ID="$(wait_asg_instance_id "$ASG_NAME")"

# Check whether the currently running ASG instance matches the requested purchase mode
# (Spot vs On-Demand) and candidate instance types. If not (e.g. user toggled USE_SPOT
# or switched instance tiers), or if it predates the IPv6-only network, trigger an ASG Instance Refresh to replace it cleanly.
INST_META="$(aws_cli ec2 describe-instances \
  --instance-ids "$INSTANCE_ID" \
  --query 'Reservations[0].Instances[0].[InstanceType,InstanceLifecycle,Ipv6Address]' \
  --output text 2>/dev/null || true)"
IFS=$'\t' read -r CURRENT_TYPE CURRENT_LIFECYCLE CURRENT_IPV6 <<< "$INST_META"
CURRENT_TYPE="${CURRENT_TYPE%$'\r'}"
CURRENT_LIFECYCLE="${CURRENT_LIFECYCLE%$'\r'}"
CURRENT_IPV6="${CURRENT_IPV6%$'\r'}"
[ "$CURRENT_LIFECYCLE" = "None" ] && CURRENT_LIFECYCLE="on-demand"

NEEDS_REFRESH=0
if [ -z "$CURRENT_IPV6" ] || [ "$CURRENT_IPV6" = "None" ]; then
  log "Running instance ${INSTANCE_ID} has no IPv6 address; refreshing ASG instance..."
  NEEDS_REFRESH=1
elif [ "$USE_SPOT" = "true" ] && [ "$CURRENT_LIFECYCLE" != "spot" ]; then
  log "Running instance ${INSTANCE_ID} is '${CURRENT_LIFECYCLE}', but USE_SPOT=true; refreshing ASG instance..."
  NEEDS_REFRESH=1
elif [ "$USE_SPOT" = "false" ] && [ "$CURRENT_LIFECYCLE" = "spot" ]; then
  log "Running instance ${INSTANCE_ID} is Spot, but USE_SPOT=false; refreshing ASG instance..."
  NEEDS_REFRESH=1
else
  TYPE_MATCH=0
  for candidate in "${CANDIDATE_TYPES[@]}"; do
    if [ "$CURRENT_TYPE" = "$candidate" ]; then
      TYPE_MATCH=1
      break
    fi
  done
  if [ "$TYPE_MATCH" -eq 0 ]; then
    log "Running instance ${INSTANCE_ID} type '${CURRENT_TYPE}' is not in [${RESOLVED_CANDIDATES_CSV}]; refreshing ASG instance..."
    NEEDS_REFRESH=1
  fi
fi

if [ "$NEEDS_REFRESH" -eq 1 ]; then
  aws_cli autoscaling start-instance-refresh \
    --auto-scaling-group-name "$ASG_NAME" \
    --preferences '{"MinHealthyPercentage":0}' >/dev/null
  INSTANCE_ID="$(wait_asg_instance_id "$ASG_NAME" "$INSTANCE_ID" 60)"
fi

wait_ssm_online "$INSTANCE_ID"

ROLLOUT_SCRIPT="$(mktemp)"
cat > "$ROLLOUT_SCRIPT" <<EOF
set -euo pipefail
mkdir -p /opt/kinet
chmod 700 /opt/kinet
aws s3 cp --region "${AWS_REGION}" --only-show-errors \
  "s3://${DEPLOY_BUNDLE_BUCKET}/bundle/bootstrap.sh" /opt/kinet/bootstrap.sh
chmod 700 /opt/kinet/bootstrap.sh
/opt/kinet/bootstrap.sh
EOF

run_ssm_script "$INSTANCE_ID" "Deploy kinet stack (${TAG})" "$ROLLOUT_SCRIPT"
rm -f "$ROLLOUT_SCRIPT"

# Remove legacy pre-rotation demo password parameters (previously exposed via /demo.json)
# once the host has rolled over to the v2 parameters and re-seeded the demo accounts.
for legacy_param in \
  "${SSM_PREFIX}/demo/operator-password" \
  "${SSM_PREFIX}/demo/requester-password"; do
  if aws_cli ssm get-parameter --name "$legacy_param" --query 'Parameter.Name' --output text >/dev/null 2>&1; then
    aws_cli ssm delete-parameter --name "$legacy_param" >/dev/null
    log "Deleted legacy SSM parameter: ${legacy_param}"
  fi
done

log "=== Phase 6/6: Waiting for ${APP_URL}/readyz via CloudFront ==="
READY=0
for _ in $(seq 1 40); do
  HTTP_CODE="$(curl -sS -o /dev/null -w '%{http_code}' --max-time 10 "${APP_URL}/readyz" || echo "000")"
  if [ "$HTTP_CODE" = "200" ]; then
    READY=1
    break
  fi
  sleep 5
done

if [ "$READY" -ne 1 ]; then
  if [ -n "${CUSTOM_DOMAIN:-}" ]; then
    log "If DNS is not yet configured, add both DNS-only CNAME records pointing to ${CF_DOMAIN}:"
    log "  CNAME ${CUSTOM_DOMAIN} -> ${CF_DOMAIN}"
    log "  CNAME *.${CUSTOM_DOMAIN} -> ${CF_DOMAIN}"
  fi
  die "Timed out waiting for ${APP_URL}/readyz to return HTTP 200 (last status: ${HTTP_CODE})"
fi

log "Deployment complete!"
log "  Public Demo URL: ${APP_URL}"
if [ -n "${CUSTOM_DOMAIN:-}" ]; then
  log "  Tenant Subdomain Example: https://default.${CUSTOM_DOMAIN}/login"
fi
log "  Active Instance: ${INSTANCE_ID} (origin: ${ORIGIN_DOMAIN})"
log "  Next steps:"
log "    1. (Optional) Re-seed manually: bash infra/aws/seed.sh --demo-data"
log "    2. Run full verification:       bash infra/aws/verify.sh"
