#!/usr/bin/env bash
# Shared helper functions for infra/aws/*.sh scripts.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

log() {
  printf '[kinet-aws] %s\n' "$*"
}

die() {
  printf '[kinet-aws] ERROR: %s\n' "$*" >&2
  exit 1
}

require_cmd() {
  local cmd="$1"
  command -v "$cmd" >/dev/null 2>&1 || die "Required command not found in PATH: ${cmd}"
}

# Load infra/aws/demo.env if present while preserving any already-exported overrides.
load_demo_env() {
  local env_file="${DEMO_ENV_FILE:-${SCRIPT_DIR}/demo.env}"
  if [ -f "$env_file" ]; then
    while IFS= read -r raw_line || [ -n "$raw_line" ]; do
      local line="${raw_line%$'\r'}"
      [[ -z "$line" || "$line" =~ ^[[:space:]]*# ]] && continue
      if [[ "$line" =~ ^([A-Za-z_][A-Za-z0-9_]*)=(.*)$ ]]; then
        local key="${BASH_REMATCH[1]}"
        local val="${BASH_REMATCH[2]}"
        # Strip matching surrounding double or single quotes
        if [[ "$val" =~ ^\"(.*)\"$ ]]; then
          val="${BASH_REMATCH[1]}"
        elif [[ "$val" =~ ^\'(.*)\'$ ]]; then
          val="${BASH_REMATCH[1]}"
        fi
        # Only set if not already set in the caller's environment
        if [ -z "${!key+x}" ]; then
          export "${key}=${val}"
        fi
      fi
    done < "$env_file"
  fi

  export PROJECT_NAME="${PROJECT_NAME:-kinet-demo}"
  export AWS_REGION="${AWS_REGION:-us-east-1}"
  export AWS_PROFILE="${AWS_PROFILE:-}"
  export DOCKERHUB_NAMESPACE="${DOCKERHUB_NAMESPACE:-kaitoy}"
  export POWERSYNC_TAG="${POWERSYNC_TAG:-latest}"
  export DB_INSTANCE_CLASS="${DB_INSTANCE_CLASS:-db.t4g.micro}"
  export DB_ENGINE_VERSION="${DB_ENGINE_VERSION:-}"
  export INSTANCE_TYPE="${INSTANCE_TYPE:-}"
  export ADMIN_EMAIL="${ADMIN_EMAIL:-admin@kinet.local}"
  export ADMIN_NAME="${ADMIN_NAME:-kinet Demo Admin}"
  export DEMO_OPERATOR_EMAIL="${DEMO_OPERATOR_EMAIL:-operator@demo.kinet.invalid}"
  export DEMO_OPERATOR_NAME="${DEMO_OPERATOR_NAME:-Demo Operator}"
  export DEMO_REQUESTER_EMAIL="${DEMO_REQUESTER_EMAIL:-requester@demo.kinet.invalid}"
  export DEMO_REQUESTER_NAME="${DEMO_REQUESTER_NAME:-Demo Requester}"
  export DEMO_RESET_ONCALENDAR="${DEMO_RESET_ONCALENDAR:-*-*-* 03:00:00 Asia/Tokyo}"
  export DEMO_NOTICE="${DEMO_NOTICE:-Public demo — data resets daily at 03:00 JST.}"
  export BUDGET_EMAIL="${BUDGET_EMAIL:-}"
  export BUDGET_LIMIT_USD="${BUDGET_LIMIT_USD:-3}"
  export DECISION_API_PROVIDER="${DECISION_API_PROVIDER:-}"
  export DECISION_API_BASE_URL="${DECISION_API_BASE_URL:-}"
  export DECISION_API_PATH="${DECISION_API_PATH:-}"
  export DECISION_API_MODEL="${DECISION_API_MODEL:-}"
  export DECISION_API_TIMEOUT_MS="${DECISION_API_TIMEOUT_MS:-}"
  export DECISION_API_AUTH_HEADER="${DECISION_API_AUTH_HEADER:-}"
  export DECISION_API_CONTEXT_FIELD="${DECISION_API_CONTEXT_FIELD:-}"
  export SSM_PREFIX="/${PROJECT_NAME}"
}

aws_cli() {
  local args=(--region "$AWS_REGION")
  if [ -n "${AWS_PROFILE:-}" ]; then
    args=(--profile "$AWS_PROFILE" "${args[@]}")
  fi
  MSYS_NO_PATHCONV=1 aws "${args[@]}" "$@"
}

# Create an SSM SecureString parameter only if it does not already exist.
ensure_ssm_secret() {
  local name="$1"
  local value="$2"
  local description="$3"

  if aws_cli ssm get-parameter --name "$name" --query 'Parameter.Name' --output text >/dev/null 2>&1; then
    log "SSM parameter already exists (keeping current value): ${name}"
    return 0
  fi

  aws_cli ssm put-parameter \
    --name "$name" \
    --description "$description" \
    --type SecureString \
    --value "$value" \
    --tags "Key=Project,Value=${PROJECT_NAME}" >/dev/null
  log "Created SSM SecureString: ${name}"
}

# Create or update an SSM SecureString parameter (preserving Project tag on creation).
upsert_ssm_secret() {
  local name="$1"
  local value="$2"
  local description="$3"

  if aws_cli ssm get-parameter --name "$name" --query 'Parameter.Name' --output text >/dev/null 2>&1; then
    aws_cli ssm put-parameter \
      --name "$name" \
      --description "$description" \
      --type SecureString \
      --value "$value" \
      --overwrite >/dev/null
    log "Updated SSM SecureString: ${name}"
    return 0
  fi

  aws_cli ssm put-parameter \
    --name "$name" \
    --description "$description" \
    --type SecureString \
    --value "$value" \
    --tags "Key=Project,Value=${PROJECT_NAME}" >/dev/null
  log "Created SSM SecureString: ${name}"
}

get_ssm_param() {
  local name="$1"
  aws_cli ssm get-parameter \
    --name "$name" \
    --with-decryption \
    --query 'Parameter.Value' \
    --output text
}

generate_random_password() {
  # Alphanumeric only so URI encoding in DATABASE_URL / PowerSync URIs never breaks.
  openssl rand -base64 36 | tr -dc 'A-Za-z0-9' | head -c 28
}

get_stack_output() {
  local output_key="$1"
  local val
  val="$(aws_cli cloudformation describe-stacks \
    --stack-name "$PROJECT_NAME" \
    --query "Stacks[0].Outputs[?OutputKey=='${output_key}'].OutputValue | [0]" \
    --output text)"
  if [ -z "$val" ] || [ "$val" = "None" ]; then
    die "CloudFormation stack '${PROJECT_NAME}' is missing output '${output_key}'"
  fi
  printf '%s' "$val"
}

resolve_free_tier_instance_type() {
  if [ -n "${INSTANCE_TYPE:-}" ]; then
    printf '%s' "$INSTANCE_TYPE"
    return 0
  fi

  local types
  types="$(aws_cli ec2 describe-instance-types \
    --filters Name=free-tier-eligible,Values=true Name=processor-info.supported-architecture,Values=x86_64 \
    --query 'InstanceTypes[].InstanceType' \
    --output text)"

  for candidate in t3.micro t2.micro t3.small; do
    if printf '%s\n' "$types" | tr '\t' '\n' | grep -qx "$candidate"; then
      printf '%s' "$candidate"
      return 0
    fi
  done

  local first
  first="$(printf '%s\n' "$types" | tr '\t' '\n' | head -n 1)"
  if [ -n "$first" ]; then
    printf '%s' "$first"
    return 0
  fi

  printf '%s' "t3.micro"
}

resolve_cf_prefix_list_id() {
  local pl_id
  pl_id="$(aws_cli ec2 describe-managed-prefix-lists \
    --filters Name=prefix-list-name,Values=com.amazonaws.global.cloudfront.origin-facing \
    --query 'PrefixLists[0].PrefixListId' \
    --output text)"
  if [ -z "$pl_id" ] || [ "$pl_id" = "None" ]; then
    die "Could not resolve com.amazonaws.global.cloudfront.origin-facing prefix list in ${AWS_REGION}"
  fi
  printf '%s' "$pl_id"
}

resolve_pg17_engine_version() {
  if [ -n "${DB_ENGINE_VERSION:-}" ]; then
    printf '%s' "$DB_ENGINE_VERSION"
    return 0
  fi

  local ver
  ver="$(aws_cli rds describe-db-engine-versions \
    --engine postgres \
    --query "DBEngineVersions[?starts_with(EngineVersion, '17.')].EngineVersion" \
    --output text | tr '\t' '\n' | sort -V | tail -n 1)"
  if [ -z "$ver" ] || [ "$ver" = "None" ]; then
    die "Could not find an available Amazon RDS PostgreSQL 17 engine version in ${AWS_REGION}"
  fi
  printf '%s' "$ver"
}

wait_ssm_online() {
  local instance_id="$1"
  local max_attempts="${2:-40}"
  log "Waiting for SSM agent to come online on ${instance_id}..."
  for _ in $(seq 1 "$max_attempts"); do
    local status
    status="$(aws_cli ssm describe-instance-information \
      --filters "Key=InstanceIds,Values=${instance_id}" \
      --query 'InstanceInformationList[0].PingStatus' \
      --output text 2>/dev/null || true)"
    if [ "$status" = "Online" ]; then
      log "SSM agent is Online on ${instance_id}"
      return 0
    fi
    sleep 10
  done
  die "Timed out waiting for SSM agent on ${instance_id}"
}

# Execute a bash script file on EC2 via AWS-RunShellScript, streaming output and
# returning non-zero if the remote command fails.
run_ssm_script() {
  local instance_id="$1"
  local comment="$2"
  local script_file="$3"

  local params_json
  params_json="$(mktemp)"
  local params_uri
  if command -v cygpath >/dev/null 2>&1; then
    params_uri="file://$(cygpath -m "$params_json")"
  else
    params_uri="file://${params_json}"
  fi

  node -e '
    const fs = require("node:fs");
    const script = fs.readFileSync(process.argv[1], "utf8");
    const lines = script.replace(/\r\n/g, "\n").split("\n");
    const asciiJson = JSON.stringify({ commands: lines }).replace(
      /[\u0080-\uffff]/g,
      (ch) => "\\u" + ch.charCodeAt(0).toString(16).padStart(4, "0"),
    );
    fs.writeFileSync(process.argv[2], asciiJson, "ascii");
  ' "$script_file" "$params_json"

  local cmd_id
  cmd_id="$(aws_cli ssm send-command \
    --instance-ids "$instance_id" \
    --document-name AWS-RunShellScript \
    --comment "$comment" \
    --parameters "$params_uri" \
    --query 'Command.CommandId' \
    --output text)"
  rm -f "$params_json"

  log "SSM command ${cmd_id} dispatched (${comment}); waiting for completion..."

  local status="Pending"
  for _ in $(seq 1 120); do
    sleep 5
    status="$(aws_cli ssm get-command-invocation \
      --command-id "$cmd_id" \
      --instance-id "$instance_id" \
      --query 'Status' \
      --output text 2>/dev/null || echo "Pending")"
    case "$status" in
      Success|Failed|TimedOut|Cancelled|Cancelling)
        break
        ;;
    esac
  done

  local stdout stderr
  stdout="$(aws_cli ssm get-command-invocation \
    --command-id "$cmd_id" \
    --instance-id "$instance_id" \
    --query 'StandardOutputContent' \
    --output text 2>/dev/null || true)"
  stderr="$(aws_cli ssm get-command-invocation \
    --command-id "$cmd_id" \
    --instance-id "$instance_id" \
    --query 'StandardErrorContent' \
    --output text 2>/dev/null || true)"

  if [ -n "$stdout" ] && [ "$stdout" != "None" ]; then
    printf '%s\n' "$stdout"
  fi
  if [ -n "$stderr" ] && [ "$stderr" != "None" ]; then
    printf '%s\n' "$stderr" >&2
  fi

  if [ "$status" != "Success" ]; then
    die "SSM command ${cmd_id} (${comment}) ended with status: ${status}"
  fi
}

base64_single_line() {
  base64 "$1" | tr -d '\r\n'
}
