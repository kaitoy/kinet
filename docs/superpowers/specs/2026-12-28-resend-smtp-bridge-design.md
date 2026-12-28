# Local Rust SMTP-to-Resend HTTP Bridge Sidecar Design

**Date:** 2026-12-28
**Status:** Approved

## Intent & Why

The AWS demo stack (`infra/aws/`) runs on an IPv6-only `t3.micro` EC2 instance (no public IPv4 address or NAT Gateway) to keep operating costs minimal. Resend's SMTP relay (`smtp.resend.com`) publishes only IPv4 `A` records (no `AAAA`), causing outbound SMTP connections from `kinet-api` to hang until CloudFront returns `504 Gateway Timeout`. Resend's HTTP API (`https://api.resend.com/emails`) is fronted by Cloudflare and is reachable over IPv6.

Adding a minimal Rust sidecar container that accepts local SMTP on the private Docker network and forwards messages to Resend's HTTPS API solves IPv6 email delivery with minimal memory overhead (~5–10 MB RSS on a 1 GB host) and zero Resend-specific coupling in `kinet-api`.

## Goals, Non-Goals & Anti-Goals

- **Goals:**
  - Add a standalone Rust crate `crates/resend-smtp-bridge/` and container image `<DOCKERHUB_NAMESPACE>/kinet-resend-smtp-bridge` (`rust:1-bookworm` builder, `debian:bookworm-slim` runtime, matching `AGENTS.md`).
  - Keep runtime memory footprint minimal: single-threaded Tokio runtime (`current_thread`), `MALLOC_ARENA_MAX=2`, `mem_limit: 24m`, bounded per-connection and per-message memory limits, and built-in `--healthcheck` (no `curl` needed in the runtime image).
  - Support `lettre`'s pooled SMTP client (`EHLO`/`HELO`, `AUTH PLAIN`, `AUTH LOGIN`, `MAIL FROM`, `RCPT TO`, `DATA`, `RSET`, `NOOP`, `QUIT`, persistent multi-message sessions) and forward the SMTP AUTH password directly as `Authorization: Bearer <key>` to `POST https://api.resend.com/emails` (configurable endpoint URL for testing).
  - Properly decode MIME/RFC 5322 plain-text messages produced by `kinet-api` (header unfolding, RFC 2047 encoded words in `Subject`/`From`, `7bit`/`8bit`/`quoted-printable`/`base64` transfer encodings, and threading headers `In-Reply-To`/`References`).
  - Wire everything automatically in `infra/aws/` via a single `SMTP_RESEND_BRIDGE=true` flag: `build-push.sh` builds & pushes the bridge image, `deploy.sh` validates & propagates the flag, `bootstrap.sh` activates the `resend-bridge` Compose profile and routes `kinet-api`'s `SMTP_HOST`/`SMTP_PORT`/`SMTP_SECURITY`/`SMTP_ENABLED`/`SMTP_USERNAME` to the sidecar, while continuing to reuse existing `SMTP_PASSWORD` (SSM `/<PROJECT_NAME>/smtp/password`) and `SMTP_FROM_*`.
  - Keep `AGENTS.md`, `infra/aws/README.md`, `infra/aws/demo.env.example`, and bilingual manual pages (`website/docs/` & `website/i18n/ja/`) in sync.
- **Non-Goals:**
  - Adding HTTP email provider support directly into `kinet-api`.
  - Supporting attachments, arbitrary multipart HTML emails, or TLS on the internal Docker-network-only SMTP listener (the port is never exposed to the host or public network).
  - Adding the bridge to the local development `docker-compose.yml` (this is an opt-in sidecar for `infra/aws/`).
- **Anti-Goals:**
  - Logging API keys, `AUTH` payloads, or email bodies.
  - Leaving the bridge container running when `SMTP_RESEND_BRIDGE` is disabled (`false`/empty).
  - Introducing a separate SSM secret or requiring manual `SMTP_HOST=smtp-bridge` / `SMTP_SECURITY=none` overrides when `SMTP_RESEND_BRIDGE=true`.

## Constraints

- Host is a 1 GB RAM `t3.micro` running `postgres` (`256m`), `kinet-api` (`192m`), `powersync` (`384m`), and `kinet-web` (`64m`); the sidecar must fit cleanly within `mem_limit: 24m`.
- Toolchain pins must follow `AGENTS.md` (`rust:1-bookworm` builder, `debian:bookworm-slim` runtime, `edition = "2021"`).
- All documentation, code comments, and commit messages must be in English (`AGENTS.md`), except `website/i18n/ja/`.
- Static checks (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`) and bilingual docs build (`website` `pnpm run build`) must pass.

## Approaches

1. **Dedicated Rust crate `crates/resend-smtp-bridge/` + dedicated container image `<namespace>/kinet-resend-smtp-bridge` (Chosen):** Clean separation from `kinet-api`, minimal dependencies, fast independent builds/tests, tiny memory footprint (~5–10 MB RSS, `mem_limit: 24m`), and opt-in via Compose `profiles: ["resend-bridge"]`. Trade-off: adds a third Docker Hub image managed by `build-push.sh`.
2. **Second binary bundled inside the `kinet-api` image (Rejected):** Avoids a third Docker Hub repo, but mixes demo-specific Resend bridge code into `crates/kinet-api`'s build context.
3. **Node.js (`node:26-alpine`) or host Python `systemd` sidecar (Rejected):** Node.js uses more RAM (~30–40 MB) than desired on a 1 GB host; a host `systemd` Python service splits lifecycle and networking out of Docker Compose.

## Design Summary

### 1. Rust Sidecar (`crates/resend-smtp-bridge/`)
- **Runtime & limits:** `#[tokio::main(flavor = "current_thread")]`, listens on `BRIDGE_BIND` (default `0.0.0.0:2525`), enforces max concurrent connections (e.g. `16`), per-command/session idle timeout (`60s`), max message size (`1 MiB`), and outbound HTTP timeout (`15s`).
- **CLI healthcheck:** `resend-smtp-bridge --healthcheck` connects to `127.0.0.1:<port>`, verifies the `220` banner, sends `QUIT`, and exits `0` — eliminating `curl`/`nc` from the runtime container.
- **SMTP session & auth:** Advertises `250-AUTH PLAIN LOGIN`, `250-8BITMIME`, `250-SIZE 1048576`. Requires authentication before `MAIL FROM`/`RCPT TO`/`DATA` (`530 5.7.0 Authentication required`). Accepts `AUTH PLAIN` (initial-response or 2-step) and `AUTH LOGIN` (2-step) with any non-empty password, using the password as the Resend API Bearer token. Resets transaction state (`MAIL FROM`, `RCPT TO`) after `DATA` or `RSET` while preserving auth state for pooled `lettre` sessions.
- **Message parsing & Resend API call:**
  - Unfolds headers, decodes RFC 2047 `=?charset?B|Q?...?=` encoded-words (UTF-8 / ASCII / Latin-1), parses `From`, `Subject`, `Content-Type`, `Content-Transfer-Encoding`, `In-Reply-To`, `References`, `Reply-To`.
  - Decodes `7bit`, `8bit`, `quoted-printable`, and `base64` plain-text bodies (plus fallback `html` if `Content-Type` is `text/html`).
  - Uses envelope `RCPT TO` list for Resend `to` and `From` header (falling back to envelope `MAIL FROM`) for Resend `from`.
  - Sends `POST <RESEND_API_URL>` (default `https://api.resend.com/emails`) with `Authorization: Bearer <password>` and JSON `{ from, to, subject, text, reply_to?, headers? }` (forwarding `In-Reply-To` and `References` in `headers` when present).
  - HTTP status mapping: `2xx` → `250 2.0.0 OK`; `429` or `5xx` or network/timeout error → `451 4.4.1 ...` (transient); other `4xx` → `550 5.7.1 ...` (permanent).
- **Tests:** Unit tests for RFC 2047 decoding, transfer encodings, MIME header parsing, SMTP command/auth parsing, and error mapping, plus end-to-end integration tests running `lettre`'s `AsyncSmtpTransport` (including pooled multi-message reuse and Japanese UTF-8 subjects/bodies) against the bridge backed by a local mock HTTP server.

### 2. AWS Demo Stack Wiring (`infra/aws/`)
- **`infra/aws/docker-compose.yml`:** Add `smtp-bridge` service with `image: "${DOCKERHUB_NAMESPACE}/kinet-resend-smtp-bridge:${IMAGE_TAG}"`, `profiles: ["resend-bridge"]`, `mem_limit: 24m`, `MALLOC_ARENA_MAX: "2"`, attached to `default` and `egress` networks (no `ports:`), with `--healthcheck`.
- **`infra/aws/build-push.sh`:** Build and push `linux/amd64` image `<DOCKERHUB_NAMESPACE>/kinet-resend-smtp-bridge:<TAG>` (and `:latest`) alongside `kinet-api` and `kinet-web`.
- **`infra/aws/lib.sh` & `infra/aws/demo.env.example`:** Add `SMTP_RESEND_BRIDGE` (default `false`).
- **`infra/aws/deploy.sh`:** Validate `SMTP_RESEND_BRIDGE` is `true` or `false`; when `true`, verify `<DOCKERHUB_NAMESPACE>/kinet-resend-smtp-bridge:${TAG}` exists via `docker manifest inspect` and propagate `SMTP_RESEND_BRIDGE` into `config.env`.
- **`infra/aws/bootstrap.sh`:** When `SMTP_RESEND_BRIDGE=true`:
  - Write `COMPOSE_PROFILES="resend-bridge"` into `/opt/kinet/.env` (otherwise `COMPOSE_PROFILES=""`, so disabling the flag tears down the sidecar via `docker compose up -d --remove-orphans`).
  - Automatically wire `kinet-api`'s SMTP env vars in `/opt/kinet/.env`: `SMTP_ENABLED="true"` (unless explicitly `false`), `SMTP_HOST="smtp-bridge"`, `SMTP_PORT="2525"`, `SMTP_SECURITY="none"`, `SMTP_USERNAME="${SMTP_USERNAME:-resend}"`.
  - Keep `SMTP_PASSWORD` in SSM (`/<PROJECT_NAME>/smtp/password` → `/opt/kinet/smtp.env`) and `SMTP_FROM_EMAIL` / `SMTP_FROM_NAME` unchanged.

## Decisions & Builder Notes

- Putting `COMPOSE_PROFILES` in `/opt/kinet/.env` ensures `docker compose pull`, `docker compose up -d --remove-orphans`, and `docker compose ps` all honor the flag automatically without wrapper scripts.
- Keeping `SMTP_HOST` / `SMTP_PORT` / `SMTP_SECURITY` auto-overridden in `bootstrap.sh` when `SMTP_RESEND_BRIDGE=true` prevents misconfiguration if a user still has `SMTP_HOST=smtp.resend.com` in `demo.env`.
- Do not modify `infra/aws/demo.env` automatically unless requested (it is git-ignored and holds live credentials); document the updated `demo.env` settings clearly for the operator.
