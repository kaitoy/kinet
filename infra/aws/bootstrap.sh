#!/usr/bin/env bash
# Self-healing EC2 bootstrap & rollout script for the kinet AWS demo stack.
# Executed both automatically from EC2 UserData (on Spot replacement / ASG scale-up)
# and remotely via SSM Run Command (from infra/aws/deploy.sh).
#
# Idempotent: safe to re-run on an already-configured instance during Day-2 deploys.
set -euo pipefail

# When invoked via SSM Run Command while first-boot cloud-init is still running,
# wait for cloud-init to finish before acquiring the lock. Never wait when invoked
# from inside cloud-init UserData itself (would deadlock).
if [ "${FROM_USERDATA:-0}" != "1" ] && command -v cloud-init >/dev/null 2>&1; then
  cloud-init status --wait || true
fi

mkdir -p /opt/kinet
chmod 700 /opt/kinet

# Serialize concurrent invocations (e.g. UserData + SSM rollout right after launch).
exec 9>/opt/kinet/.bootstrap.lock
flock 9

cd /opt/kinet

if [ ! -f /opt/kinet/stack.env ]; then
  echo "[kinet-bootstrap] ERROR: /opt/kinet/stack.env not found" >&2
  exit 1
fi

set -a
# shellcheck source=/dev/null
source /opt/kinet/stack.env
set +a

echo "[kinet-bootstrap] Downloading deployment bundle from s3://${DEPLOY_BUNDLE_BUCKET}/bundle/..."
for artifact in \
  docker-compose.yml \
  powersync.yaml \
  sync-rules.yaml \
  db-init.sql \
  demo-reset.sql \
  demo-reset.sh \
  seed-demo.mjs \
  config.env; do
  aws s3 cp --region "${AWS_DEFAULT_REGION}" --only-show-errors \
    "s3://${DEPLOY_BUNDLE_BUCKET}/bundle/${artifact}" "/opt/kinet/${artifact}"
done

chmod 700 /opt/kinet/demo-reset.sh
chmod 600 /opt/kinet/config.env
chmod 644 \
  /opt/kinet/docker-compose.yml \
  /opt/kinet/powersync.yaml \
  /opt/kinet/sync-rules.yaml \
  /opt/kinet/db-init.sql \
  /opt/kinet/demo-reset.sql \
  /opt/kinet/seed-demo.mjs

# Load config.env into shell variables only (without `set -a`) so raw values from
# config.env are never exported into `docker compose`, where shell environment variables
# take precedence over the rendered /opt/kinet/.env (for example, SMTP_RESEND_BRIDGE=true
# rewrites SMTP_HOST/PORT/SECURITY inside .env).
# shellcheck source=/dev/null
source /opt/kinet/config.env

COMPOSE_PLUGIN="/usr/local/lib/docker/cli-plugins/docker-compose"
if [ "$(docker compose version --short 2>/dev/null || true)" != "${COMPOSE_VERSION#v}" ]; then
  echo "[kinet-bootstrap] Installing Docker Compose ${COMPOSE_VERSION}..."
  mkdir -p "$(dirname "$COMPOSE_PLUGIN")"
  aws s3 cp --region "${AWS_DEFAULT_REGION}" --only-show-errors \
    "s3://${DEPLOY_BUNDLE_BUCKET}/bundle/docker-compose-${COMPOSE_VERSION}" "$COMPOSE_PLUGIN"
  chmod 755 "$COMPOSE_PLUGIN"
fi

AUTO_SEED_DEMO="${AUTO_SEED_DEMO:-true}"

echo "[kinet-bootstrap] Rendering runtime env files from SSM Parameter Store (${SSM_PREFIX})..."
(
  set -a
  # shellcheck source=/dev/null
  source /opt/kinet/config.env
  set +a
  export DB_HOST="${DB_HOST:-postgres}"
  export STORAGE_BUCKET="${STORAGE_BUCKET:-${ATTACHMENT_BUCKET}}"
  export STORAGE_REGION="${STORAGE_REGION:-${AWS_DEFAULT_REGION}}"
  python3 - <<'PY'
import os
import subprocess

region = os.environ["AWS_DEFAULT_REGION"]
prefix = os.environ["SSM_PREFIX"]

def get_param(suffix, required=True):
    name = f"{prefix}/{suffix}"
    res = subprocess.run(
        [
            "aws", "ssm", "get-parameter",
            "--region", region,
            "--name", name,
            "--with-decryption",
            "--query", "Parameter.Value",
            "--output", "text",
        ],
        capture_output=True,
        text=True,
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
demo_op_pw = get_param("demo/operator-password-v2")
demo_req_pw = get_param("demo/requester-password-v2")
dockerhub_token = get_param("dockerhub/token", required=False)
decision_api_key = get_param("decision-api/key", required=False)
storage_access_key_id = get_param("storage/access-key-id", required=False)
storage_secret_access_key = get_param("storage/secret-access-key", required=False)
smtp_password = get_param("smtp/password", required=False)
captcha_secret_key = get_param("captcha/secret-key", required=False)

def env_escape(val):
    return val.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n")

smtp_resend_bridge = os.environ.get("SMTP_RESEND_BRIDGE", "false").strip().lower() == "true"
smtp_enabled = os.environ.get("SMTP_ENABLED", "")
smtp_host = os.environ.get("SMTP_HOST", "")
smtp_port = os.environ.get("SMTP_PORT", "")
smtp_security = os.environ.get("SMTP_SECURITY", "")
smtp_username = os.environ.get("SMTP_USERNAME", "")
compose_profiles = ""

if smtp_resend_bridge:
    compose_profiles = "resend-bridge"
    if not smtp_enabled.strip():
        smtp_enabled = "true"
    smtp_host = "smtp-bridge"
    smtp_port = "2525"
    smtp_security = "none"
    if not smtp_username.strip():
        smtp_username = "resend"

env_lines = [
    f'COMPOSE_PROFILES="{env_escape(compose_profiles)}"',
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
    f'ADMIN_NAME="{env_escape(os.environ["ADMIN_NAME"])}"',
    f'ADMIN_PASSWORD="{env_escape(admin_pw)}"',
    f'DEMO_OPERATOR_EMAIL="{env_escape(os.environ["DEMO_OPERATOR_EMAIL"])}"',
    f'DEMO_OPERATOR_NAME="{env_escape(os.environ["DEMO_OPERATOR_NAME"])}"',
    f'DEMO_OPERATOR_PASSWORD="{env_escape(demo_op_pw)}"',
    f'DEMO_REQUESTER_EMAIL="{env_escape(os.environ["DEMO_REQUESTER_EMAIL"])}"',
    f'DEMO_REQUESTER_NAME="{env_escape(os.environ["DEMO_REQUESTER_NAME"])}"',
    f'DEMO_REQUESTER_PASSWORD="{env_escape(demo_req_pw)}"',
    f'DECISION_API_PROVIDER="{env_escape(os.environ.get("DECISION_API_PROVIDER", ""))}"',
    f'DECISION_API_BASE_URL="{env_escape(os.environ.get("DECISION_API_BASE_URL", ""))}"',
    f'DECISION_API_PATH="{env_escape(os.environ.get("DECISION_API_PATH", ""))}"',
    f'DECISION_API_MODEL="{env_escape(os.environ.get("DECISION_API_MODEL", ""))}"',
    f'DECISION_API_TIMEOUT_MS="{env_escape(os.environ.get("DECISION_API_TIMEOUT_MS", ""))}"',
    f'DECISION_API_AUTH_HEADER="{env_escape(os.environ.get("DECISION_API_AUTH_HEADER", ""))}"',
    f'DECISION_API_CONTEXT_FIELD="{env_escape(os.environ.get("DECISION_API_CONTEXT_FIELD", ""))}"',
    f'STORAGE_ENDPOINT="{env_escape(os.environ.get("STORAGE_ENDPOINT", ""))}"',
    f'STORAGE_BUCKET="{env_escape(os.environ.get("STORAGE_BUCKET", ""))}"',
    f'STORAGE_REGION="{env_escape(os.environ.get("STORAGE_REGION", ""))}"',
    f'ATTACHMENT_MAX_BYTES="{env_escape(os.environ.get("ATTACHMENT_MAX_BYTES", "1073741824"))}"',
    f'ATTACHMENT_UPLOAD_CONCURRENCY="{env_escape(os.environ.get("ATTACHMENT_UPLOAD_CONCURRENCY", "2"))}"',
    f'MCP_CLIENT_HOSTS="{env_escape(os.environ.get("MCP_CLIENT_HOSTS", ""))}"',
    f'SIGNUP_ENABLED="{env_escape(os.environ.get("SIGNUP_ENABLED", ""))}"',
    f'MAX_TENANTS="{env_escape(os.environ.get("MAX_TENANTS", ""))}"',
    f'SMTP_ENABLED="{env_escape(smtp_enabled)}"',
    f'SMTP_HOST="{env_escape(smtp_host)}"',
    f'SMTP_PORT="{env_escape(smtp_port)}"',
    f'SMTP_SECURITY="{env_escape(smtp_security)}"',
    f'SMTP_USERNAME="{env_escape(smtp_username)}"',
    f'SMTP_FROM_EMAIL="{env_escape(os.environ.get("SMTP_FROM_EMAIL", ""))}"',
    f'SMTP_FROM_NAME="{env_escape(os.environ.get("SMTP_FROM_NAME", ""))}"',
    f'CAPTCHA_PROVIDER="{env_escape(os.environ.get("CAPTCHA_PROVIDER", ""))}"',
    f'CAPTCHA_SITE_KEY="{env_escape(os.environ.get("CAPTCHA_SITE_KEY", ""))}"',
    f'CAPTCHA_PROJECT_ID="{env_escape(os.environ.get("CAPTCHA_PROJECT_ID", ""))}"',
    f'CAPTCHA_RECAPTCHA_MODE="{env_escape(os.environ.get("CAPTCHA_RECAPTCHA_MODE", ""))}"',
    f'CAPTCHA_MIN_SCORE="{env_escape(os.environ.get("CAPTCHA_MIN_SCORE", ""))}"',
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

# Read by Compose with `format: raw`, so the password needs no escaping
with open("/opt/kinet/smtp.env", "w", encoding="utf-8") as f:
    clean_smtp_password = (smtp_password or "").replace("\r", "").replace("\n", "")
    f.write(f"SMTP_PASSWORD={clean_smtp_password}\n")
os.chmod("/opt/kinet/smtp.env", 0o600)

# Read by Compose with `format: raw`, so the secret key needs no escaping
with open("/opt/kinet/captcha.env", "w", encoding="utf-8") as f:
    clean_captcha_secret_key = (captcha_secret_key or "").replace("\r", "").replace("\n", "")
    f.write(f"CAPTCHA_SECRET_KEY={clean_captcha_secret_key}\n")
os.chmod("/opt/kinet/captcha.env", 0o600)

if dockerhub_token:
    subprocess.run(
        ["docker", "login", "-u", os.environ["DOCKERHUB_NAMESPACE"], "--password-stdin"],
        input=dockerhub_token,
        text=True,
        check=True,
    )
PY
)

# Install and enable the daily demo reset systemd timer
cat > /etc/systemd/system/kinet-demo-reset.service <<'UNIT'
[Unit]
Description=kinet public demo daily data reset
After=docker.service
Requires=docker.service
StartLimitIntervalSec=300
StartLimitBurst=3

[Service]
Type=oneshot
ExecStart=/opt/kinet/demo-reset.sh
Restart=on-failure
RestartSec=10
UNIT

cat > /etc/systemd/system/kinet-demo-reset.timer <<TIMER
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

echo "[kinet-bootstrap] Pulling images and starting Docker Compose stack..."
docker compose pull -q
docker compose up -d --remove-orphans
rm -f /opt/kinet/demo.json

echo "[kinet-bootstrap] Waiting for local http://127.0.0.1/readyz..."
READY=0
for _ in $(seq 1 36); do
  HTTP_CODE="$(curl -sS -o /dev/null -w '%{http_code}' --max-time 5 http://127.0.0.1/readyz || echo "000")"
  if [ "$HTTP_CODE" = "200" ]; then
    READY=1
    break
  fi
  sleep 5
done

if [ "$READY" -ne 1 ]; then
  docker compose ps || true
  echo "[kinet-bootstrap] ERROR: local /readyz did not return HTTP 200 (last status: ${HTTP_CODE})" >&2
  exit 1
fi

set -a
# shellcheck source=/dev/null
source /opt/kinet/.env
set +a

echo "[kinet-bootstrap] Ensuring administrator account (${ADMIN_EMAIL})..."
docker compose exec -T kinet-api kinet-api seed-admin \
  --email "${ADMIN_EMAIL}" \
  --name "${ADMIN_NAME}" \
  --password "${ADMIN_PASSWORD}"

if [ "${AUTO_SEED_DEMO}" = "true" ]; then
  echo "[kinet-bootstrap] Ensuring public demo accounts and sample tickets (idempotent)..."
  COMPOSE_NETWORK="$(docker inspect --format '{{range $k, $v := .NetworkSettings.Networks}}{{$k}}{{end}}' "$(docker compose ps -q kinet-web)")"
  if [ -z "$COMPOSE_NETWORK" ]; then
    echo "[kinet-bootstrap] ERROR: could not determine compose network for kinet-web" >&2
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
    -v /opt/kinet/seed-demo.mjs:/seed/seed-demo.mjs:ro \
    node:26-alpine \
    node /seed/seed-demo.mjs
fi

docker compose ps
echo "[kinet-bootstrap] Bootstrap complete."
