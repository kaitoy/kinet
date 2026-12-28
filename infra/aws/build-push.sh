#!/usr/bin/env bash
# Build linux/amd64 container images for kinet-api and kinet-web and push them
# to Docker Hub (default namespace: kaitoy).
#
# Usage: bash infra/aws/build-push.sh [TAG]
set -euo pipefail

# shellcheck source=lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

load_demo_env
require_cmd docker
require_cmd git

TAG="${1:-${IMAGE_TAG:-}}"
if [ -z "$TAG" ]; then
  TAG="$(git -C "$REPO_ROOT" rev-parse --short HEAD)"
  if [ -n "$(git -C "$REPO_ROOT" status --porcelain)" ]; then
    TAG="${TAG}-dirty"
  fi
fi

API_IMAGE="${DOCKERHUB_NAMESPACE}/kinet-api"
WEB_IMAGE="${DOCKERHUB_NAMESPACE}/kinet-web"
BRIDGE_IMAGE="${DOCKERHUB_NAMESPACE}/kinet-resend-smtp-bridge"

log "Building and pushing linux/amd64 images with tag '${TAG}' (and 'latest')"
log "  API:    ${API_IMAGE}:${TAG}"
log "  WEB:    ${WEB_IMAGE}:${TAG}"
log "  BRIDGE: ${BRIDGE_IMAGE}:${TAG}"

docker buildx build \
  --platform linux/amd64 \
  --file "${REPO_ROOT}/crates/kinet-api/Dockerfile" \
  --tag "${API_IMAGE}:${TAG}" \
  --tag "${API_IMAGE}:latest" \
  --push \
  "${REPO_ROOT}/crates/kinet-api"

docker buildx build \
  --platform linux/amd64 \
  --file "${REPO_ROOT}/web/Dockerfile" \
  --tag "${WEB_IMAGE}:${TAG}" \
  --tag "${WEB_IMAGE}:latest" \
  --push \
  "${REPO_ROOT}"

docker buildx build \
  --platform linux/amd64 \
  --file "${REPO_ROOT}/crates/resend-smtp-bridge/Dockerfile" \
  --tag "${BRIDGE_IMAGE}:${TAG}" \
  --tag "${BRIDGE_IMAGE}:latest" \
  --push \
  "${REPO_ROOT}/crates/resend-smtp-bridge"

log "Pushed ${API_IMAGE}:${TAG}, ${WEB_IMAGE}:${TAG}, and ${BRIDGE_IMAGE}:${TAG} successfully."
log "Next: bash infra/aws/deploy.sh ${TAG}"
