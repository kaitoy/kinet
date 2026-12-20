#!/usr/bin/env bash
# Cleanly tear down all AWS resources created by deploy.sh:
#   1. Delete the CloudFormation stack (EC2, VPC, SG, CloudFront, Budget)
#   2. Delete all SSM Parameter Store parameters under /<PROJECT_NAME>/
#   3. Verify zero tagged resources remain via Resource Groups Tagging API
#
# Usage: bash infra/aws/teardown.sh [--yes]
set -euo pipefail

# shellcheck source=lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

load_demo_env
require_cmd aws

AUTO_YES=0
for arg in "$@"; do
  case "$arg" in
    --yes|-y) AUTO_YES=1 ;;
    -h|--help)
      echo "Usage: bash infra/aws/teardown.sh [--yes]"
      exit 0
      ;;
    *) die "Unknown argument: ${arg}" ;;
  esac
done

if [ "$AUTO_YES" -ne 1 ]; then
  printf "This will permanently delete stack '%s' and all SSM parameters under '%s/' in %s.\n" \
    "$PROJECT_NAME" "$SSM_PREFIX" "$AWS_REGION"
  printf "Type '%s' to confirm: " "$PROJECT_NAME"
  read -r CONFIRM
  if [ "$CONFIRM" != "$PROJECT_NAME" ]; then
    log "Aborted."
    exit 1
  fi
fi

log "=== Step 1/3: Deleting CloudFormation stack '${PROJECT_NAME}' ==="
if aws_cli cloudformation describe-stacks --stack-name "$PROJECT_NAME" >/dev/null 2>&1; then
  ATTACHMENT_BUCKET="$(aws_cli cloudformation describe-stacks \
    --stack-name "$PROJECT_NAME" \
    --query "Stacks[0].Outputs[?OutputKey=='AttachmentBucketName'].OutputValue | [0]" \
    --output text 2>/dev/null || true)"
  ATTACHMENT_BUCKET="${ATTACHMENT_BUCKET%$'\r'}"

  if [ -n "$ATTACHMENT_BUCKET" ] && [ "$ATTACHMENT_BUCKET" != "None" ]; then
    if aws_cli s3api head-bucket --bucket "$ATTACHMENT_BUCKET" >/dev/null 2>&1; then
      log "Emptying S3 attachment bucket '${ATTACHMENT_BUCKET}' before stack deletion..."
      aws_cli s3 rm "s3://${ATTACHMENT_BUCKET}" --recursive

      uploads="$(aws_cli s3api list-multipart-uploads \
        --bucket "$ATTACHMENT_BUCKET" \
        --query 'Uploads[].[Key,UploadId]' \
        --output text 2>/dev/null || true)"
      if [ -n "$uploads" ] && [ "$uploads" != "None" ]; then
        while IFS=$'\t' read -r key upload_id; do
          upload_id="${upload_id%$'\r'}"
          [ -z "$key" ] || [ "$key" = "None" ] || [ -z "$upload_id" ] && continue
          aws_cli s3api abort-multipart-upload \
            --bucket "$ATTACHMENT_BUCKET" \
            --key "$key" \
            --upload-id "$upload_id" >/dev/null
        done <<< "$uploads"
      fi
    else
      log "S3 attachment bucket '${ATTACHMENT_BUCKET}' does not exist (already deleted)."
    fi
  fi

  aws_cli cloudformation delete-stack --stack-name "$PROJECT_NAME"
  log "Waiting for stack deletion (CloudFront disable/delete can take 5-15 minutes)..."
  aws_cli cloudformation wait stack-delete-complete --stack-name "$PROJECT_NAME"
  log "CloudFormation stack '${PROJECT_NAME}' deleted."
else
  log "CloudFormation stack '${PROJECT_NAME}' does not exist (already deleted)."
fi

log "=== Step 2/3: Deleting SSM parameters under '${SSM_PREFIX}/' ==="
PARAM_NAMES="$(aws_cli ssm get-parameters-by-path \
  --path "$SSM_PREFIX" \
  --recursive \
  --query 'Parameters[].Name' \
  --output text 2>/dev/null || true)"

if [ -n "$PARAM_NAMES" ] && [ "$PARAM_NAMES" != "None" ]; then
  # Delete in chunks of 10 (AWS API limit for delete-parameters)
  read -r -a NAMES_ARR <<< "$PARAM_NAMES"
  idx=0
  while [ "$idx" -lt "${#NAMES_ARR[@]}" ]; do
    chunk=("${NAMES_ARR[@]:idx:10}")
    aws_cli ssm delete-parameters --names "${chunk[@]}" >/dev/null
    log "Deleted SSM parameters: ${chunk[*]}"
    idx=$((idx + 10))
  done
else
  log "No SSM parameters found under '${SSM_PREFIX}/'."
fi

log "=== Step 3/3: Checking for leftover tagged resources (Project=${PROJECT_NAME}) ==="
RAW_LEFTOVERS="$(aws_cli resourcegroupstaggingapi get-resources \
  --tag-filters "Key=Project,Values=${PROJECT_NAME}" \
  --query 'ResourceTagMappingList[].ResourceARN' \
  --output text 2>/dev/null || true)"

ACTIVE_LEFTOVERS=()
if [ -n "$RAW_LEFTOVERS" ] && [ "$RAW_LEFTOVERS" != "None" ]; then
  while IFS= read -r arn; do
    [ -z "$arn" ] && continue
    # AWS retains terminated EC2 instances in the Tagging API for ~1 hour; ignore them.
    if [[ "$arn" =~ :ec2:[^:]+:[^:]+:instance/(i-[a-z0-9]+)$ ]]; then
      inst_id="${BASH_REMATCH[1]}"
      state="$(aws_cli ec2 describe-instances \
        --instance-ids "$inst_id" \
        --query 'Reservations[0].Instances[0].State.Name' \
        --output text 2>/dev/null || echo "terminated")"
      if [ "$state" = "terminated" ]; then
        log "Ignoring terminated EC2 instance: ${inst_id}"
        continue
      fi
    fi
    ACTIVE_LEFTOVERS+=("$arn")
  done < <(printf '%s\n' "$RAW_LEFTOVERS" | tr '\t' '\n')
fi

if [ "${#ACTIVE_LEFTOVERS[@]}" -gt 0 ]; then
  log "WARNING: Found remaining active resources tagged Project=${PROJECT_NAME}:"
  printf '  - %s\n' "${ACTIVE_LEFTOVERS[@]}"
  die "Teardown left resources behind. Inspect and remove them in the AWS Console."
fi

log "Teardown complete! Zero active resources tagged Project=${PROJECT_NAME} remain."
