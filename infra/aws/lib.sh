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
  export INSTANCE_TYPE="${INSTANCE_TYPE:-}"
  export SPOT_INSTANCE_TYPES="${SPOT_INSTANCE_TYPES:-t3.micro,t3a.micro,t2.micro}"
  export USE_SPOT="${USE_SPOT:-true}"
  export SPOT_MAX_PRICE="${SPOT_MAX_PRICE:-}"
  export AUTO_SEED_DEMO="${AUTO_SEED_DEMO:-true}"
  export ADMIN_EMAIL="${ADMIN_EMAIL:-admin@kinet.local}"
  export ADMIN_NAME="${ADMIN_NAME:-kinet Demo Admin}"
  export DEMO_OPERATOR_EMAIL="${DEMO_OPERATOR_EMAIL:-operator@demo.kinet.invalid}"
  export DEMO_OPERATOR_NAME="${DEMO_OPERATOR_NAME:-Demo Operator}"
  export DEMO_REQUESTER_EMAIL="${DEMO_REQUESTER_EMAIL:-requester@demo.kinet.invalid}"
  export DEMO_REQUESTER_NAME="${DEMO_REQUESTER_NAME:-Demo Requester}"
  export DEMO_RESET_ONCALENDAR="${DEMO_RESET_ONCALENDAR:-*-*-* 03:00:00 Asia/Tokyo}"
  export BUDGET_EMAIL="${BUDGET_EMAIL:-}"
  export BUDGET_LIMIT_USD="${BUDGET_LIMIT_USD:-3}"
  export CUSTOM_DOMAIN="${CUSTOM_DOMAIN:-}"
  export ACM_CERTIFICATE_ARN="${ACM_CERTIFICATE_ARN:-}"
  export DECISION_API_PROVIDER="${DECISION_API_PROVIDER:-}"
  export DECISION_API_BASE_URL="${DECISION_API_BASE_URL:-}"
  export DECISION_API_PATH="${DECISION_API_PATH:-}"
  export DECISION_API_MODEL="${DECISION_API_MODEL:-}"
  export DECISION_API_TIMEOUT_MS="${DECISION_API_TIMEOUT_MS:-}"
  export DECISION_API_AUTH_HEADER="${DECISION_API_AUTH_HEADER:-}"
  export DECISION_API_CONTEXT_FIELD="${DECISION_API_CONTEXT_FIELD:-}"
  export STORAGE_ENDPOINT="${STORAGE_ENDPOINT:-}"
  export STORAGE_BUCKET="${STORAGE_BUCKET:-}"
  export STORAGE_REGION="${STORAGE_REGION:-}"
  export STORAGE_ACCESS_KEY_ID="${STORAGE_ACCESS_KEY_ID:-}"
  export STORAGE_SECRET_ACCESS_KEY="${STORAGE_SECRET_ACCESS_KEY:-}"
  export ATTACHMENT_MAX_BYTES="${ATTACHMENT_MAX_BYTES:-1073741824}"
  export ATTACHMENT_UPLOAD_CONCURRENCY="${ATTACHMENT_UPLOAD_CONCURRENCY:-2}"
  export MCP_CLIENT_HOSTS="${MCP_CLIENT_HOSTS:-}"
  export SIGNUP_ENABLED="${SIGNUP_ENABLED:-}"
  export MAX_TENANTS="${MAX_TENANTS:-}"
  export SMTP_RESEND_BRIDGE="${SMTP_RESEND_BRIDGE:-false}"
  export SMTP_ENABLED="${SMTP_ENABLED:-}"
  export SMTP_HOST="${SMTP_HOST:-}"
  export SMTP_PORT="${SMTP_PORT:-}"
  export SMTP_SECURITY="${SMTP_SECURITY:-}"
  export SMTP_USERNAME="${SMTP_USERNAME:-}"
  export SMTP_FROM_EMAIL="${SMTP_FROM_EMAIL:-}"
  export SMTP_FROM_NAME="${SMTP_FROM_NAME:-}"
  export CAPTCHA_PROVIDER="${CAPTCHA_PROVIDER:-}"
  export CAPTCHA_SITE_KEY="${CAPTCHA_SITE_KEY:-}"
  export CAPTCHA_PROJECT_ID="${CAPTCHA_PROJECT_ID:-}"
  export CAPTCHA_RECAPTCHA_MODE="${CAPTCHA_RECAPTCHA_MODE:-}"
  export CAPTCHA_MIN_SCORE="${CAPTCHA_MIN_SCORE:-}"
  export SSM_PREFIX="/${PROJECT_NAME}"
}

aws_cli_in_region() {
  local region="$1"
  shift
  local args=(--region "$region")
  if [ -n "${AWS_PROFILE:-}" ]; then
    args=(--profile "$AWS_PROFILE" "${args[@]}")
  fi
  MSYS_NO_PATHCONV=1 aws "${args[@]}" "$@"
}

aws_cli() {
  aws_cli_in_region "$AWS_REGION" "$@"
}

# Validate CUSTOM_DOMAIN as a lowercase multi-label DNS hostname (no scheme, wildcard, path, or port).
validate_custom_domain() {
  local domain="$1"
  if [ -z "$domain" ]; then
    die "CUSTOM_DOMAIN must not be empty"
  fi
  if [ "${#domain}" -gt 253 ]; then
    die "CUSTOM_DOMAIN exceeds 253 characters: '${domain}'"
  fi
  if ! LC_ALL=C bash -c '[[ "$1" =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(\.[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)+$ ]]' _ "$domain"; then
    die "CUSTOM_DOMAIN must be a lowercase multi-label hostname without scheme, wildcard, port, or path (got: '${domain}', expected e.g. 'kinet-demo.kaitoy.xyz')"
  fi
}

# Validate an explicit us-east-1 ACM certificate ARN format for CloudFront.
validate_acm_certificate_arn() {
  local arn="$1"
  if ! LC_ALL=C bash -c '[[ "$1" =~ ^arn:aws[a-z-]*:acm:us-east-1:[0-9]{12}:certificate/[a-zA-Z0-9-]+$ ]]' _ "$arn"; then
    die "ACM_CERTIFICATE_ARN for CloudFront must be a valid us-east-1 ACM certificate ARN (got: '${arn}')"
  fi
}

# Ensure an ISSUED us-east-1 ACM certificate covering <domain> and *.<domain>,
# printing its ARN to stdout (all logs and CNAME instructions go to stderr).
ensure_us_east_1_acm_cert() {
  local domain="$1"
  local explicit_arn="${2:-}"
  local wildcard="*.${domain}"

  if [ -n "$explicit_arn" ]; then
    validate_acm_certificate_arn "$explicit_arn"
    local desc_json
    desc_json="$(aws_cli_in_region us-east-1 acm describe-certificate \
      --certificate-arn "$explicit_arn" \
      --output json)" || die "Failed to describe ACM certificate in us-east-1: ${explicit_arn}"

    node -e '
      const cert = JSON.parse(process.argv[1]).Certificate;
      const domain = process.argv[2].toLowerCase();
      const wildcard = process.argv[3].toLowerCase();
      if (!cert) {
        console.error("Certificate payload missing");
        process.exit(1);
      }
      if (cert.Status !== "ISSUED") {
        console.error(`ACM certificate status must be ISSUED (got: ${cert.Status})`);
        process.exit(1);
      }
      const names = new Set([cert.DomainName, ...(cert.SubjectAlternativeNames || [])].filter(Boolean).map((s) => s.toLowerCase()));
      if (!names.has(domain) || !names.has(wildcard)) {
        console.error(`ACM certificate must cover both ${domain} and ${wildcard} (found: ${[...names].join(", ")})`);
        process.exit(1);
      }
    ' "$desc_json" "$domain" "$wildcard" || die "Explicit ACM_CERTIFICATE_ARN is invalid for ${domain} and ${wildcard}: ${explicit_arn}"

    log "Using explicit us-east-1 ACM certificate: ${explicit_arn}" >&2
    printf '%s' "$explicit_arn"
    return 0
  fi

  local list_json
  list_json="$(aws_cli_in_region us-east-1 acm list-certificates \
    --certificate-statuses ISSUED PENDING_VALIDATION \
    --includes keyTypes=RSA_2048,EC_prime256v1,EC_secp384r1 \
    --output json)"

  local candidate_arns
  candidate_arns="$(node -e '
    const list = JSON.parse(process.argv[1]).CertificateSummaryList || [];
    const domain = process.argv[2].toLowerCase();
    const wildcard = process.argv[3].toLowerCase();
    const matches = list
      .filter((c) => {
        const names = new Set([c.DomainName, ...(c.SubjectAlternativeNameSummaries || [])].filter(Boolean).map((s) => s.toLowerCase()));
        return names.has(domain) || names.has(wildcard);
      })
      .sort((a, b) => (a.Status === "ISSUED" ? 0 : 1) - (b.Status === "ISSUED" ? 0 : 1));
    for (const c of matches) {
      if (c.CertificateArn) console.log(c.CertificateArn);
    }
  ' "$list_json" "$domain" "$wildcard")"

  local chosen_arn=""
  local chosen_priority=99
  local cand_arn desc_json tags_json priority
  while IFS= read -r cand_arn; do
    cand_arn="${cand_arn%$'\r'}"
    [ -z "$cand_arn" ] && continue
    desc_json="$(aws_cli_in_region us-east-1 acm describe-certificate \
      --certificate-arn "$cand_arn" \
      --output json 2>/dev/null || true)"
    [ -z "$desc_json" ] && continue
    tags_json="$(aws_cli_in_region us-east-1 acm list-tags-for-certificate \
      --certificate-arn "$cand_arn" \
      --output json 2>/dev/null || echo '{"Tags":[]}')"

    priority="$(node -e '
      const cert = JSON.parse(process.argv[1]).Certificate;
      const tags = JSON.parse(process.argv[2]).Tags || [];
      const domain = process.argv[3].toLowerCase();
      const wildcard = process.argv[4].toLowerCase();
      const project = process.argv[5];
      if (!cert || (cert.Status !== "ISSUED" && cert.Status !== "PENDING_VALIDATION")) {
        process.exit(0);
      }
      const names = new Set([cert.DomainName, ...(cert.SubjectAlternativeNames || [])].filter(Boolean).map((s) => s.toLowerCase()));
      if (!names.has(domain) || !names.has(wildcard)) {
        process.exit(0);
      }
      const sameProject = tags.some((t) => t.Key === "Project" && t.Value === project);
      const isIssued = cert.Status === "ISSUED";
      // Lower number wins: 0=ISSUED+Project, 1=ISSUED, 2=PENDING+Project, 3=PENDING
      console.log((isIssued ? 0 : 2) + (sameProject ? 0 : 1));
    ' "$desc_json" "$tags_json" "$domain" "$wildcard" "$PROJECT_NAME")"
    priority="${priority%$'\r'}"
    if [ -n "$priority" ] && [ "$priority" -lt "$chosen_priority" ]; then
      chosen_priority="$priority"
      chosen_arn="$cand_arn"
    fi
  done <<< "$candidate_arns"

  if [ -z "$chosen_arn" ]; then
    log "Requesting us-east-1 ACM certificate for ${domain} and ${wildcard} (DNS validation)..." >&2
    chosen_arn="$(aws_cli_in_region us-east-1 acm request-certificate \
      --domain-name "$domain" \
      --subject-alternative-names "$wildcard" \
      --validation-method DNS \
      --tags "Key=Project,Value=${PROJECT_NAME}" "Key=ManagedBy,Value=kinet-aws-deploy" \
      --query 'CertificateArn' \
      --output text)"
    chosen_arn="${chosen_arn%$'\r'}"
    if [ -z "$chosen_arn" ] || [ "$chosen_arn" = "None" ]; then
      die "Failed to request ACM certificate in us-east-1 for ${domain}"
    fi
    log "Requested ACM certificate: ${chosen_arn}" >&2
  fi

  local status=""
  desc_json="$(aws_cli_in_region us-east-1 acm describe-certificate \
    --certificate-arn "$chosen_arn" \
    --output json)"
  status="$(node -e 'console.log(JSON.parse(process.argv[1]).Certificate?.Status || "")' "$desc_json")"
  status="${status%$'\r'}"

  if [ "$status" = "ISSUED" ]; then
    log "Reusing issued us-east-1 ACM certificate: ${chosen_arn}" >&2
    printf '%s' "$chosen_arn"
    return 0
  fi

  if [ "$status" != "PENDING_VALIDATION" ]; then
    die "ACM certificate ${chosen_arn} has unexpected status: ${status}"
  fi

  # Wait briefly for ACM to populate DNS validation CNAME records after creation.
  local cname_lines=""
  for _ in $(seq 1 15); do
    cname_lines="$(node -e '
      const opts = JSON.parse(process.argv[1]).Certificate?.DomainValidationOptions || [];
      const seen = new Set();
      for (const opt of opts) {
        const rr = opt.ResourceRecord;
        if (!rr || !rr.Name || !rr.Value) continue;
        const name = rr.Name.replace(/\.$/, "");
        const value = rr.Value.replace(/\.$/, "");
        const key = `${rr.Type}\t${name}\t${value}`;
        if (!seen.has(key)) {
          seen.add(key);
          console.log(key);
        }
      }
    ' "$desc_json")"
    if [ -n "$cname_lines" ]; then
      break
    fi
    sleep 3
    desc_json="$(aws_cli_in_region us-east-1 acm describe-certificate \
      --certificate-arn "$chosen_arn" \
      --output json)"
  done

  log "" >&2
  log "ACM certificate is pending DNS validation (${chosen_arn})." >&2
  log "Add the following CNAME record(s) in your DNS provider (on Cloudflare: Proxy status = DNS only / gray cloud):" >&2
  if [ -n "$cname_lines" ]; then
    while IFS=$'\t' read -r rr_type rr_name rr_val; do
      rr_val="${rr_val%$'\r'}"
      log "  Type: ${rr_type} | Name: ${rr_name} | Target: ${rr_val}" >&2
    done <<< "$cname_lines"
  else
    log "  (ACM has not populated the validation record yet; inspect ${chosen_arn} in us-east-1 ACM console.)" >&2
  fi
  log "" >&2
  log "Waiting for ACM DNS validation to complete (you can Ctrl-C and re-run deploy.sh after DNS propagates)..." >&2

  aws_cli_in_region us-east-1 acm wait certificate-validated --certificate-arn "$chosen_arn"
  log "ACM certificate validated and issued: ${chosen_arn}" >&2
  printf '%s' "$chosen_arn"
}

# Delete us-east-1 ACM certificates created by deploy.sh for this project (never deletes externally managed certs).
delete_managed_acm_certs() {
  local raw_arns
  if ! raw_arns="$(aws_cli_in_region us-east-1 resourcegroupstaggingapi get-resources \
    --tag-filters "Key=Project,Values=${PROJECT_NAME}" "Key=ManagedBy,Values=kinet-aws-deploy" \
    --resource-type-filters acm:certificate \
    --query 'ResourceTagMappingList[].ResourceARN' \
    --output text)"; then
    die "Failed to query us-east-1 deploy-managed ACM certificates for Project=${PROJECT_NAME}"
  fi

  if [ -z "$raw_arns" ] || [ "$raw_arns" = "None" ]; then
    log "No deploy-managed us-east-1 ACM certificates found for Project=${PROJECT_NAME}."
    return 0
  fi

  local arn
  while IFS= read -r arn; do
    arn="${arn%$'\r'}"
    [ -z "$arn" ] || [ "$arn" = "None" ] && continue
    log "Deleting deploy-managed us-east-1 ACM certificate: ${arn}"
    aws_cli_in_region us-east-1 acm delete-certificate --certificate-arn "$arn"
  done < <(printf '%s\n' "$raw_arns" | tr '\t' '\n')
}

# Write a SecureString parameter via a mode-0600 temporary JSON payload so the
# secret never appears in external process command-line arguments or environments.
put_ssm_secret() {
  local name="$1"
  local value="$2"
  local description="$3"
  local overwrite="${4:-false}"

  local payload_file
  payload_file="$(
    umask 077
    mktemp
  )"
  chmod 600 "$payload_file"

  local payload_uri
  if command -v cygpath >/dev/null 2>&1; then
    payload_uri="file://$(cygpath -m "$payload_file")"
  else
    payload_uri="file://${payload_file}"
  fi

  local rc=0
  (
    trap 'rm -f "$payload_file"' EXIT
    # Pass metadata and secret NUL-delimited over stdin so secrets never appear in
    # argv or child environments, and MSYS2 on Windows never rewrites leading '/'
    # in SSM parameter names.
    printf '%s\0%s\0%s\0%s\0%s' "$name" "$description" "$overwrite" "$PROJECT_NAME" "$value" | \
      SSM_PAYLOAD_FILE="$payload_file" \
      node -e '
        const fs = require("node:fs");
        const parts = fs.readFileSync(0, "utf8").split("\0");
        const [paramName, description, overwrite, projectName, value] = parts;
        const payload = {
          Name: paramName,
          Description: description,
          Type: "SecureString",
          Value: value,
        };
        if (overwrite === "true") {
          payload.Overwrite = true;
        } else {
          payload.Tags = [{ Key: "Project", Value: projectName }];
        }
        fs.writeFileSync(
          process.env.SSM_PAYLOAD_FILE,
          JSON.stringify(payload),
          { encoding: "utf8", mode: 0o600 },
        );
      '
    aws_cli ssm put-parameter --cli-input-json "$payload_uri" >/dev/null
  ) || rc=$?

  rm -f "$payload_file"
  return "$rc"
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

  put_ssm_secret "$name" "$value" "$description" "false"
  log "Created SSM SecureString: ${name}"
}

# Create or update an SSM SecureString parameter (preserving Project tag on creation).
upsert_ssm_secret() {
  local name="$1"
  local value="$2"
  local description="$3"

  if aws_cli ssm get-parameter --name "$name" --query 'Parameter.Name' --output text >/dev/null 2>&1; then
    put_ssm_secret "$name" "$value" "$description" "true"
    log "Updated SSM SecureString: ${name}"
    return 0
  fi

  put_ssm_secret "$name" "$value" "$description" "false"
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
  val="${val%$'\r'}"
  if [ -z "$val" ] || [ "$val" = "None" ]; then
    die "CloudFormation stack '${PROJECT_NAME}' is missing output '${output_key}'"
  fi
  printf '%s' "$val"
}

get_stack_output_optional() {
  local output_key="$1"
  local val
  val="$(aws_cli cloudformation describe-stacks \
    --stack-name "$PROJECT_NAME" \
    --query "Stacks[0].Outputs[?OutputKey=='${output_key}'].OutputValue | [0]" \
    --output text 2>/dev/null || true)"
  val="${val%$'\r'}"
  if [ -z "$val" ] || [ "$val" = "None" ]; then
    return 0
  fi
  printf '%s' "$val"
}

# Cancel open/active EC2 Spot Instance Requests belonging to this stack/project so
# persistent Spot requests never relaunch orphaned instances after replacement or teardown.
# Options:
#   --keep-instance-id <id>   Preserve the Spot request attached to this active instance
#   --extra-instance-id <id>  Also inspect this instance ID (covers untagged requests)
#   --terminate-orphans       Terminate any non-kept instances tied to cancelled requests
cancel_spot_requests_for_project() {
  local keep_instance_id=""
  local extra_instance_id=""
  local terminate_orphans=0

  while [ "$#" -gt 0 ]; do
    case "$1" in
      --keep-instance-id)
        keep_instance_id="${2:-}"
        shift 2
        ;;
      --extra-instance-id)
        extra_instance_id="${2:-}"
        shift 2
        ;;
      --terminate-orphans)
        terminate_orphans=1
        shift
        ;;
      *)
        die "Unknown argument to cancel_spot_requests_for_project: $1"
        ;;
    esac
  done

  local -a sir_ids=()
  local -a orphan_instance_ids=()
  local raw_tagged raw_sir sir_info sir_state sir_inst

  raw_tagged="$(aws_cli ec2 describe-spot-instance-requests \
    --filters "Name=tag:Project,Values=${PROJECT_NAME}" "Name=state,Values=open,active" \
    --query 'SpotInstanceRequests[].[SpotInstanceRequestId,InstanceId]' \
    --output text 2>/dev/null || true)"

  if [ -n "$raw_tagged" ] && [ "$raw_tagged" != "None" ]; then
    while IFS=$'\t' read -r sir_id inst_id; do
      sir_id="${sir_id%$'\r'}"
      inst_id="${inst_id%$'\r'}"
      [ -z "$sir_id" ] || [ "$sir_id" = "None" ] && continue
      if [ -n "$keep_instance_id" ] && [ "$inst_id" = "$keep_instance_id" ]; then
        continue
      fi
      sir_ids+=("$sir_id")
      if [ "$terminate_orphans" -eq 1 ] && [ -n "$inst_id" ] && [ "$inst_id" != "None" ] && [ "$inst_id" != "$keep_instance_id" ]; then
        orphan_instance_ids+=("$inst_id")
      fi
    done <<< "$raw_tagged"
  fi

  if [ -n "$extra_instance_id" ] && [ "$extra_instance_id" != "None" ] && [ "$extra_instance_id" != "$keep_instance_id" ]; then
    raw_sir="$(aws_cli ec2 describe-instances \
      --instance-ids "$extra_instance_id" \
      --query 'Reservations[0].Instances[0].SpotInstanceRequestId' \
      --output text 2>/dev/null || true)"
    raw_sir="${raw_sir%$'\r'}"
    if [ -n "$raw_sir" ] && [ "$raw_sir" != "None" ]; then
      sir_info="$(aws_cli ec2 describe-spot-instance-requests \
        --spot-instance-request-ids "$raw_sir" \
        --query 'SpotInstanceRequests[0].[State,InstanceId]' \
        --output text 2>/dev/null || true)"
      IFS=$'\t' read -r sir_state sir_inst <<< "$sir_info"
      sir_state="${sir_state%$'\r'}"
      sir_inst="${sir_inst%$'\r'}"
      if [ "$sir_state" = "open" ] || [ "$sir_state" = "active" ]; then
        local already=0
        for existing in "${sir_ids[@]+"${sir_ids[@]}"}"; do
          if [ "$existing" = "$raw_sir" ]; then
            already=1
            break
          fi
        done
        if [ "$already" -eq 0 ]; then
          sir_ids+=("$raw_sir")
        fi
        if [ "$terminate_orphans" -eq 1 ] && [ -n "$sir_inst" ] && [ "$sir_inst" != "None" ] && [ "$sir_inst" != "$keep_instance_id" ]; then
          orphan_instance_ids+=("$sir_inst")
        fi
      fi
    fi
  fi

  if [ "${#sir_ids[@]}" -eq 0 ]; then
    return 0
  fi

  log "Cancelling persistent Spot Instance Request(s): ${sir_ids[*]}"
  aws_cli ec2 cancel-spot-instance-requests \
    --spot-instance-request-ids "${sir_ids[@]}" >/dev/null

  if [ "$terminate_orphans" -eq 1 ] && [ "${#orphan_instance_ids[@]}" -gt 0 ]; then
    log "Terminating orphaned Spot instance(s): ${orphan_instance_ids[*]}"
    aws_cli ec2 terminate-instances \
      --instance-ids "${orphan_instance_ids[@]}" >/dev/null || true
  fi
}

# Resolve 1..4 candidate x86_64 EC2 instance types for ASG MixedInstancesPolicy.
# Prints a comma-separated list (up to 4 types).
#   - If INSTANCE_TYPE is explicitly set, uses that single type.
#   - Otherwise uses SPOT_INSTANCE_TYPES (default: t3.micro,t3a.micro,t2.micro),
#     filtering out any types unavailable in AWS_REGION.
resolve_instance_type_candidates() {
  if [ -n "${INSTANCE_TYPE:-}" ]; then
    printf '%s' "$INSTANCE_TYPE"
    return 0
  fi

  local offered
  offered="$(aws_cli ec2 describe-instance-type-offerings \
    --location-type region \
    --query 'InstanceTypeOfferings[].InstanceType' \
    --output text 2>/dev/null || true)"

  local -a requested=()
  local -a filtered=()
  IFS=',' read -r -a requested <<< "${SPOT_INSTANCE_TYPES}"

  local raw trimmed
  for raw in "${requested[@]}"; do
    trimmed="$(printf '%s' "$raw" | tr -d '[:space:]')"
    [ -z "$trimmed" ] && continue
    if [ -n "$offered" ] && [ "$offered" != "None" ]; then
      if printf '%s\n' "$offered" | tr '\t' '\n' | tr -d '\r' | grep -qx "$trimmed"; then
        filtered+=("$trimmed")
      else
        log "Skipping instance type unavailable in ${AWS_REGION}: ${trimmed}" >&2
      fi
    else
      filtered+=("$trimmed")
    fi
  done

  if [ "${#filtered[@]}" -eq 0 ]; then
    local fallback
    fallback="$(resolve_free_tier_instance_type)"
    filtered+=("$fallback")
  fi

  if [ "${#filtered[@]}" -gt 4 ]; then
    die "SPOT_INSTANCE_TYPES supports at most 4 instance types (got ${#filtered[@]}: ${filtered[*]})"
  fi

  local IFS=','
  printf '%s' "${filtered[*]}"
}

# Return the active (running/pending) EC2 instance ID managed by the given ASG, or empty.
get_asg_running_instance_id() {
  local asg_name="$1"
  local exclude_id="${2:-}"
  local raw
  raw="$(aws_cli ec2 describe-instances \
    --filters \
      "Name=tag:aws:autoscaling:groupName,Values=${asg_name}" \
      "Name=instance-state-name,Values=running,pending" \
    --query 'Reservations[].Instances[].[InstanceId,State.Name,LaunchTime]' \
    --output text 2>/dev/null || true)"

  if [ -z "$raw" ] || [ "$raw" = "None" ]; then
    return 0
  fi

  local best_id=""
  local best_time=""
  local inst_id state launch_time
  while IFS=$'\t' read -r inst_id state launch_time; do
    inst_id="${inst_id%$'\r'}"
    state="${state%$'\r'}"
    launch_time="${launch_time%$'\r'}"
    [ -z "$inst_id" ] || [ "$inst_id" = "None" ] && continue
    if [ -n "$exclude_id" ] && [ "$inst_id" = "$exclude_id" ]; then
      continue
    fi
    if [ -z "$best_id" ] || [[ "$launch_time" > "$best_time" ]]; then
      best_id="$inst_id"
      best_time="$launch_time"
    fi
  done <<< "$raw"

  if [ -n "$best_id" ]; then
    printf '%s' "$best_id"
  fi
}

# Wait until an active EC2 instance is running in the given ASG and print its InstanceId.
# Optional args: wait_asg_instance_id <asg_name> [exclude_instance_id] [max_attempts]
wait_asg_instance_id() {
  local asg_name="$1"
  local exclude_id="${2:-}"
  local max_attempts="${3:-45}"

  log "Waiting for an active EC2 instance in Auto Scaling Group '${asg_name}'..." >&2
  for _ in $(seq 1 "$max_attempts"); do
    local inst_id
    inst_id="$(get_asg_running_instance_id "$asg_name" "$exclude_id")"
    if [ -n "$inst_id" ]; then
      local state
      state="$(aws_cli ec2 describe-instances \
        --instance-ids "$inst_id" \
        --query 'Reservations[0].Instances[0].State.Name' \
        --output text 2>/dev/null || true)"
      state="${state%$'\r'}"
      if [ "$state" = "running" ]; then
        log "Active ASG instance is running: ${inst_id}" >&2
        printf '%s' "$inst_id"
        return 0
      fi
    fi
    sleep 5
  done
  die "Timed out waiting for a running EC2 instance in ASG '${asg_name}'"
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
    --filters Name=prefix-list-name,Values=com.amazonaws.global.ipv6.cloudfront.origin-facing \
    --query 'PrefixLists[0].PrefixListId' \
    --output text)"
  if [ -z "$pl_id" ] || [ "$pl_id" = "None" ]; then
    die "Could not resolve com.amazonaws.global.ipv6.cloudfront.origin-facing prefix list in ${AWS_REGION}"
  fi
  printf '%s' "$pl_id"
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
