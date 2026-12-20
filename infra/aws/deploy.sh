#!/usr/bin/env bash
# Provision or update the AWS Free Tier demo stack (CloudFormation) and roll out
# the kinet Docker Compose application on EC2 via SSM Run Command.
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

TAG="${1:-${IMAGE_TAG:-latest}}"
API_IMAGE="${DOCKERHUB_NAMESPACE}/kinet-api:${TAG}"
WEB_IMAGE="${DOCKERHUB_NAMESPACE}/kinet-web:${TAG}"

log "=== Phase 1/6: Preflight checks ==="
ACCOUNT_ID="$(aws_cli sts get-caller-identity --query 'Account' --output text)"
log "AWS Account: ${ACCOUNT_ID} | Region: ${AWS_REGION} | Stack: ${PROJECT_NAME}"

log "Verifying Docker Hub images exist: ${API_IMAGE} and ${WEB_IMAGE}"
docker manifest inspect "$API_IMAGE" >/dev/null || die "Image not found on Docker Hub: ${API_IMAGE}. Run build-push.sh first."
docker manifest inspect "$WEB_IMAGE" >/dev/null || die "Image not found on Docker Hub: ${WEB_IMAGE}. Run build-push.sh first."

log "=== Phase 2/6: Ensuring SSM Parameter Store secrets under ${SSM_PREFIX} ==="
ensure_ssm_secret "${SSM_PREFIX}/db/master-password" "$(generate_random_password)" "PostgreSQL superuser password for kinet_master"
ensure_ssm_secret "${SSM_PREFIX}/db/app-password" "$(generate_random_password)" "PostgreSQL password for kinet_app"
ensure_ssm_secret "${SSM_PREFIX}/db/replication-password" "$(generate_random_password)" "PostgreSQL password for powersync_repl"
ensure_ssm_secret "${SSM_PREFIX}/db/storage-password" "$(generate_random_password)" "PostgreSQL password for powersync_storage"
ensure_ssm_secret "${SSM_PREFIX}/admin/password" "$(generate_random_password)" "Initial kinet administrator password"
ensure_ssm_secret "${SSM_PREFIX}/demo/operator-password" "$(generate_random_password)" "Public demo operator password"
ensure_ssm_secret "${SSM_PREFIX}/demo/requester-password" "$(generate_random_password)" "Public demo requester password"

if ! aws_cli ssm get-parameter --name "${SSM_PREFIX}/jwt/private-key-pem" --query 'Parameter.Name' --output text >/dev/null 2>&1; then
  TMP_PEM="$(mktemp)"
  openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$TMP_PEM" 2>/dev/null
  PEM_CONTENT="$(cat "$TMP_PEM")"
  rm -f "$TMP_PEM"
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

log "=== Phase 3/6: Resolving regional AWS parameters ==="
RESOLVED_INSTANCE_TYPE="$(resolve_free_tier_instance_type)"
CF_PREFIX_LIST_ID="$(resolve_cf_prefix_list_id)"

log "EC2 InstanceType: ${RESOLVED_INSTANCE_TYPE}"
log "CloudFront PrefixListId: ${CF_PREFIX_LIST_ID}"

log "=== Phase 4/6: Deploying CloudFormation stack '${PROJECT_NAME}' ==="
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
    "InstanceType=${RESOLVED_INSTANCE_TYPE}" \
    "CloudFrontPrefixListId=${CF_PREFIX_LIST_ID}" \
    "SsmPrefix=${SSM_PREFIX}" \
    "BudgetEmail=${BUDGET_EMAIL}" \
    "BudgetLimitUsd=${BUDGET_LIMIT_USD}"

APP_URL="$(get_stack_output AppUrl)"
INSTANCE_ID="$(get_stack_output InstanceId)"
EFFECTIVE_STORAGE_BUCKET="${STORAGE_BUCKET:-$(get_stack_output AttachmentBucketName)}"
EFFECTIVE_STORAGE_REGION="${STORAGE_REGION:-${AWS_REGION}}"
log "Stack ready: AppUrl=${APP_URL} | InstanceId=${INSTANCE_ID} | AttachmentBucket=${EFFECTIVE_STORAGE_BUCKET}"

log "=== Phase 5/6: Rolling out application stack to EC2 via SSM Run Command ==="
wait_ssm_online "$INSTANCE_ID"

COMPOSE_B64="$(base64_single_line "${SCRIPT_DIR}/docker-compose.yml")"
POWERSYNC_B64="$(base64_single_line "${SCRIPT_DIR}/powersync.yaml")"
SYNCRULES_B64="$(base64_single_line "${REPO_ROOT}/infra/powersync/sync-rules.yaml")"
DBINIT_B64="$(base64_single_line "${SCRIPT_DIR}/db-init.sql")"
RESET_SQL_B64="$(base64_single_line "${SCRIPT_DIR}/demo-reset.sql")"
RESET_SH_B64="$(base64_single_line "${SCRIPT_DIR}/demo-reset.sh")"
SEED_MJS_B64="$(base64_single_line "${SCRIPT_DIR}/seed-demo.mjs")"

ROLLOUT_SCRIPT="$(mktemp)"
cat > "$ROLLOUT_SCRIPT" <<EOF
set -euo pipefail

# Wait for EC2 cloud-init bootstrap (swap, Docker, Compose plugin)
if command -v cloud-init >/dev/null 2>&1; then
  cloud-init status --wait || true
fi

mkdir -p /opt/kinet
chmod 700 /opt/kinet
cd /opt/kinet

printf '%s' '${COMPOSE_B64}' | base64 -d > /opt/kinet/docker-compose.yml
printf '%s' '${POWERSYNC_B64}' | base64 -d > /opt/kinet/powersync.yaml
printf '%s' '${SYNCRULES_B64}' | base64 -d > /opt/kinet/sync-rules.yaml
printf '%s' '${DBINIT_B64}' | base64 -d > /opt/kinet/db-init.sql
printf '%s' '${RESET_SQL_B64}' | base64 -d > /opt/kinet/demo-reset.sql
printf '%s' '${RESET_SH_B64}' | base64 -d > /opt/kinet/demo-reset.sh
printf '%s' '${SEED_MJS_B64}' | base64 -d > /opt/kinet/seed-demo.mjs
chmod 700 /opt/kinet/demo-reset.sh
chmod 644 /opt/kinet/docker-compose.yml /opt/kinet/powersync.yaml /opt/kinet/sync-rules.yaml /opt/kinet/db-init.sql /opt/kinet/demo-reset.sql /opt/kinet/seed-demo.mjs

# Fetch secrets directly from SSM Parameter Store on EC2 and render .env, jwt.env, decision.env, storage.env, and demo.json
export AWS_DEFAULT_REGION="${AWS_REGION}"
export SSM_PREFIX="${SSM_PREFIX}"
export DOCKERHUB_NAMESPACE="${DOCKERHUB_NAMESPACE}"
export IMAGE_TAG="${TAG}"
export POWERSYNC_TAG="${POWERSYNC_TAG}"
export DB_HOST="postgres"
export APP_URL="${APP_URL}"
export ADMIN_EMAIL="${ADMIN_EMAIL}"
export DEMO_OPERATOR_EMAIL="${DEMO_OPERATOR_EMAIL}"
export DEMO_OPERATOR_NAME="${DEMO_OPERATOR_NAME}"
export DEMO_REQUESTER_EMAIL="${DEMO_REQUESTER_EMAIL}"
export DEMO_REQUESTER_NAME="${DEMO_REQUESTER_NAME}"
export DEMO_NOTICE="${DEMO_NOTICE}"
export DECISION_API_PROVIDER="${DECISION_API_PROVIDER}"
export DECISION_API_BASE_URL="${DECISION_API_BASE_URL}"
export DECISION_API_PATH="${DECISION_API_PATH}"
export DECISION_API_MODEL="${DECISION_API_MODEL}"
export DECISION_API_TIMEOUT_MS="${DECISION_API_TIMEOUT_MS}"
export DECISION_API_AUTH_HEADER="${DECISION_API_AUTH_HEADER}"
export DECISION_API_CONTEXT_FIELD="${DECISION_API_CONTEXT_FIELD}"
export STORAGE_ENDPOINT=$(printf '%q' "${STORAGE_ENDPOINT}")
export STORAGE_BUCKET=$(printf '%q' "${EFFECTIVE_STORAGE_BUCKET}")
export STORAGE_REGION=$(printf '%q' "${EFFECTIVE_STORAGE_REGION}")
export ATTACHMENT_MAX_BYTES=$(printf '%q' "${ATTACHMENT_MAX_BYTES}")
export ATTACHMENT_UPLOAD_CONCURRENCY=$(printf '%q' "${ATTACHMENT_UPLOAD_CONCURRENCY}")

python3 - <<'PY'
import json
import os
import subprocess

region = os.environ["AWS_DEFAULT_REGION"]
prefix = os.environ["SSM_PREFIX"]

def get_param(suffix, required=True):
    name = f"{prefix}/{suffix}"
    res = subprocess.run(
        ["aws", "ssm", "get-parameter", "--region", region, "--name", name, "--with-decryption", "--query", "Parameter.Value", "--output", "text"],
        capture_output=True, text=True
    )
    if res.returncode != 0:
        if required:
            raise RuntimeError(f"Failed to read SSM parameter {name}: {res.stderr}")
        return None
    return res.stdout.strip()

master_pw = get_param("db/master-password")
app_pw = get_param("db/app-password")
repl_pw = get_param("db/replication-password")
storage_pw = get_param("db/storage-password")
jwt_pem = get_param("jwt/private-key-pem")
admin_pw = get_param("admin/password")
demo_op_pw = get_param("demo/operator-password")
demo_req_pw = get_param("demo/requester-password")
dockerhub_token = get_param("dockerhub/token", required=False)
decision_api_key = get_param("decision-api/key", required=False)
storage_access_key_id = get_param("storage/access-key-id", required=False)
storage_secret_access_key = get_param("storage/secret-access-key", required=False)

def env_escape(val):
    return val.replace("\\\\", "\\\\\\\\").replace('"', '\\"').replace("\n", "\\n")

env_lines = [
    f'DOCKERHUB_NAMESPACE="{env_escape(os.environ["DOCKERHUB_NAMESPACE"])}"',
    f'IMAGE_TAG="{env_escape(os.environ["IMAGE_TAG"])}"',
    f'POWERSYNC_TAG="{env_escape(os.environ["POWERSYNC_TAG"])}"',
    f'DB_HOST="{env_escape(os.environ["DB_HOST"])}"',
    'DB_PORT="5432"',
    f'DB_MASTER_PASSWORD="{env_escape(master_pw)}"',
    f'DB_APP_PASSWORD="{env_escape(app_pw)}"',
    f'DB_REPL_PASSWORD="{env_escape(repl_pw)}"',
    f'DB_STORAGE_PASSWORD="{env_escape(storage_pw)}"',
    f'APP_URL="{env_escape(os.environ["APP_URL"])}"',
    f'ADMIN_EMAIL="{env_escape(os.environ["ADMIN_EMAIL"])}"',
    f'ADMIN_PASSWORD="{env_escape(admin_pw)}"',
    f'DEMO_OPERATOR_EMAIL="{env_escape(os.environ["DEMO_OPERATOR_EMAIL"])}"',
    f'DEMO_OPERATOR_NAME="{env_escape(os.environ["DEMO_OPERATOR_NAME"])}"',
    f'DEMO_OPERATOR_PASSWORD="{env_escape(demo_op_pw)}"',
    f'DEMO_REQUESTER_EMAIL="{env_escape(os.environ["DEMO_REQUESTER_EMAIL"])}"',
    f'DEMO_REQUESTER_NAME="{env_escape(os.environ["DEMO_REQUESTER_NAME"])}"',
    f'DEMO_REQUESTER_PASSWORD="{env_escape(demo_req_pw)}"',
    f'DECISION_API_PROVIDER="{env_escape(os.environ["DECISION_API_PROVIDER"])}"',
    f'DECISION_API_BASE_URL="{env_escape(os.environ["DECISION_API_BASE_URL"])}"',
    f'DECISION_API_PATH="{env_escape(os.environ["DECISION_API_PATH"])}"',
    f'DECISION_API_MODEL="{env_escape(os.environ["DECISION_API_MODEL"])}"',
    f'DECISION_API_TIMEOUT_MS="{env_escape(os.environ["DECISION_API_TIMEOUT_MS"])}"',
    f'DECISION_API_AUTH_HEADER="{env_escape(os.environ["DECISION_API_AUTH_HEADER"])}"',
    f'DECISION_API_CONTEXT_FIELD="{env_escape(os.environ["DECISION_API_CONTEXT_FIELD"])}"',
    f'STORAGE_ENDPOINT="{env_escape(os.environ["STORAGE_ENDPOINT"])}"',
    f'STORAGE_BUCKET="{env_escape(os.environ["STORAGE_BUCKET"])}"',
    f'STORAGE_REGION="{env_escape(os.environ["STORAGE_REGION"])}"',
    f'ATTACHMENT_MAX_BYTES="{env_escape(os.environ["ATTACHMENT_MAX_BYTES"])}"',
    f'ATTACHMENT_UPLOAD_CONCURRENCY="{env_escape(os.environ["ATTACHMENT_UPLOAD_CONCURRENCY"])}"',
]
with open("/opt/kinet/.env", "w", encoding="utf-8") as f:
    f.write("\n".join(env_lines) + "\n")
os.chmod("/opt/kinet/.env", 0o600)

# Docker Compose v2 expands \n inside double-quoted env_file values into real newlines
with open("/opt/kinet/jwt.env", "w", encoding="utf-8") as f:
    f.write(f'JWT_PRIVATE_KEY_PEM="{env_escape(jwt_pem)}"\n')
os.chmod("/opt/kinet/jwt.env", 0o600)

with open("/opt/kinet/decision.env", "w", encoding="utf-8") as f:
    if decision_api_key:
        clean_key = decision_api_key.replace("\r", "").replace("\n", "")
        f.write(f"DECISION_API_KEY={clean_key}\n")
    else:
        f.write("DECISION_API_KEY=\n")
os.chmod("/opt/kinet/decision.env", 0o600)

with open("/opt/kinet/storage.env", "w", encoding="utf-8") as f:
    clean_ak = (storage_access_key_id or "").replace("\r", "").replace("\n", "")
    clean_sk = (storage_secret_access_key or "").replace("\r", "").replace("\n", "")
    f.write(f"STORAGE_ACCESS_KEY_ID={clean_ak}\n")
    f.write(f"STORAGE_SECRET_ACCESS_KEY={clean_sk}\n")
os.chmod("/opt/kinet/storage.env", 0o600)

demo_payload = {
    "notice": os.environ["DEMO_NOTICE"],
    "accounts": [
        {
            "label": "Operator",
            "email": os.environ["DEMO_OPERATOR_EMAIL"],
            "password": demo_op_pw,
        },
        {
            "label": "Requester",
            "email": os.environ["DEMO_REQUESTER_EMAIL"],
            "password": demo_req_pw,
        },
    ],
}
with open("/opt/kinet/demo.json", "w", encoding="utf-8") as f:
    json.dump(demo_payload, f, indent=2)
    f.write("\n")
os.chmod("/opt/kinet/demo.json", 0o644)

if dockerhub_token:
    subprocess.run(
        ["docker", "login", "-u", os.environ["DOCKERHUB_NAMESPACE"], "--password-stdin"],
        input=dockerhub_token, text=True, check=True
    )
PY

# Install and enable the daily demo reset systemd timer
cat > /etc/systemd/system/kinet-demo-reset.service <<'UNIT'
[Unit]
Description=kinet public demo daily data reset
After=docker.service
Requires=docker.service

[Service]
Type=oneshot
ExecStart=/opt/kinet/demo-reset.sh
UNIT

cat > /etc/systemd/system/kinet-demo-reset.timer <<'TIMER'
[Unit]
Description=Run kinet public demo reset daily

[Timer]
OnCalendar=${DEMO_RESET_ONCALENDAR}
Persistent=true

[Install]
WantedBy=timers.target
TIMER

systemctl daemon-reload
systemctl enable --now kinet-demo-reset.timer

# Pull prebuilt images and start the stack
docker compose pull -q
docker compose up -d --remove-orphans
docker compose ps
EOF

run_ssm_script "$INSTANCE_ID" "Deploy kinet stack (${TAG})" "$ROLLOUT_SCRIPT"
rm -f "$ROLLOUT_SCRIPT"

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
  die "Timed out waiting for ${APP_URL}/readyz to return HTTP 200 (last status: ${HTTP_CODE})"
fi

log "Deployment complete!"
log "  Public Demo URL: ${APP_URL}"
log "  Next steps:"
log "    1. Seed admin & demo data: bash infra/aws/seed.sh --demo-data"
log "    2. Run full verification:  bash infra/aws/verify.sh"
