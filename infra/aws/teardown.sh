#!/usr/bin/env bash
# Cleanly tear down all AWS resources created by deploy.sh:
#   1. Delete the CloudFormation stack (EC2, VPC, SG, CloudFront, Budget) and deploy-managed us-east-1 ACM cert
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

empty_s3_bucket() {
  local bucket="$1"
  if [ -z "$bucket" ] || [ "$bucket" = "None" ]; then
    return 0
  fi
  if ! aws_cli s3api head-bucket --bucket "$bucket" >/dev/null 2>&1; then
    log "S3 bucket '${bucket}' does not exist (already deleted)."
    return 0
  fi

  log "Emptying S3 bucket '${bucket}' before stack deletion..."
  aws_cli s3 rm "s3://${bucket}" --recursive

  local uploads key upload_id
  uploads="$(aws_cli s3api list-multipart-uploads \
    --bucket "$bucket" \
    --query 'Uploads[].[Key,UploadId]' \
    --output text)"
  if [ -n "$uploads" ] && [ "$uploads" != "None" ]; then
    while IFS=$'\t' read -r key upload_id; do
      upload_id="${upload_id%$'\r'}"
      [ -z "$key" ] || [ "$key" = "None" ] || [ -z "$upload_id" ] && continue
      aws_cli s3api abort-multipart-upload \
        --bucket "$bucket" \
        --key "$key" \
        --upload-id "$upload_id" >/dev/null
    done <<< "$uploads"
  fi
}

log "=== Step 1/3: Deleting CloudFormation stack '${PROJECT_NAME}' ==="
if aws_cli cloudformation describe-stacks --stack-name "$PROJECT_NAME" >/dev/null 2>&1; then
  ATTACHMENT_BUCKET="$(get_stack_output_optional AttachmentBucketName)"
  DEPLOY_BUNDLE_BUCKET="$(get_stack_output_optional DeployBundleBucketName)"

  empty_s3_bucket "$ATTACHMENT_BUCKET"
  empty_s3_bucket "$DEPLOY_BUNDLE_BUCKET"

  STACK_INSTANCE_ID="$(get_stack_output_optional InstanceId)"
  # Cancel any leftover persistent Spot Instance Requests (e.g. from older stacks)
  # before deleting the stack so AWS never relaunches orphaned instances.
  cancel_spot_requests_for_project --extra-instance-id "$STACK_INSTANCE_ID"

  aws_cli cloudformation delete-stack --stack-name "$PROJECT_NAME"
  log "Waiting for stack deletion (CloudFront disable/delete can take 5-15 minutes)..."
  aws_cli cloudformation wait stack-delete-complete --stack-name "$PROJECT_NAME"
  log "CloudFormation stack '${PROJECT_NAME}' deleted."
else
  log "CloudFormation stack '${PROJECT_NAME}' does not exist (already deleted)."
  # Still cancel any leftover tagged persistent Spot requests if a previous teardown was interrupted.
  cancel_spot_requests_for_project --terminate-orphans
fi

delete_managed_acm_certs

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
CHECK_REGIONS=("$AWS_REGION")
if [ "$AWS_REGION" != "us-east-1" ]; then
  CHECK_REGIONS+=("us-east-1")
fi

ACTIVE_LEFTOVERS=()
for check_region in "${CHECK_REGIONS[@]}"; do
  RAW_LEFTOVERS="$(aws_cli_in_region "$check_region" resourcegroupstaggingapi get-resources \
    --tag-filters "Key=Project,Values=${PROJECT_NAME}" \
    --query 'ResourceTagMappingList[].ResourceARN' \
    --output text 2>/dev/null || true)"

  if [ -n "$RAW_LEFTOVERS" ] && [ "$RAW_LEFTOVERS" != "None" ]; then
    while IFS= read -r arn; do
      arn="${arn%$'\r'}"
      [ -z "$arn" ] && continue
      # AWS retains terminated EC2 instances in the Tagging API for ~1 hour; ignore them.
      if [[ "$arn" =~ :ec2:[^:]+:[^:]+:instance/(i-[a-z0-9]+)$ ]]; then
        inst_id="${BASH_REMATCH[1]}"
        state="$(aws_cli_in_region "$check_region" ec2 describe-instances \
          --instance-ids "$inst_id" \
          --query 'Reservations[0].Instances[0].State.Name' \
          --output text 2>/dev/null || echo "terminated")"
        state="${state%$'\r'}"
        if [ "$state" = "terminated" ]; then
          log "Ignoring terminated EC2 instance: ${inst_id}"
          continue
        fi
      fi
      # AWS retains cancelled/closed Spot Instance Requests in the Tagging API; ignore inactive ones.
      if [[ "$arn" =~ :ec2:[^:]+:[^:]+:spot-instances-request/(sir-[a-z0-9]+)$ ]]; then
        sir_id="${BASH_REMATCH[1]}"
        sir_state="$(aws_cli_in_region "$check_region" ec2 describe-spot-instance-requests \
          --spot-instance-request-ids "$sir_id" \
          --query 'SpotInstanceRequests[0].State' \
          --output text 2>/dev/null || echo "cancelled")"
        sir_state="${sir_state%$'\r'}"
        if [ "$sir_state" = "cancelled" ] || [ "$sir_state" = "closed" ] || [ "$sir_state" = "failed" ]; then
          log "Ignoring ${sir_state} Spot Instance Request: ${sir_id}"
          continue
        fi
      fi
      ACTIVE_LEFTOVERS+=("$arn")
    done < <(printf '%s\n' "$RAW_LEFTOVERS" | tr '\t' '\n')
  fi
done

if [ "${#ACTIVE_LEFTOVERS[@]}" -gt 0 ]; then
  log "WARNING: Found remaining active resources tagged Project=${PROJECT_NAME}:"
  printf '  - %s\n' "${ACTIVE_LEFTOVERS[@]}"
  die "Teardown left resources behind. Inspect and remove them in the AWS Console."
fi

log "Teardown complete! Zero active resources tagged Project=${PROJECT_NAME} remain."
