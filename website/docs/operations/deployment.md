---
title: Deployment
description: Production deployment checklist, HTTPS and OPFS requirements, Docker Compose hardening, and AWS deployment overview.
---

# Deployment

Moving kinet from local development to a shared or production environment requires HTTPS, persistent RS256 signing keys, hardened database credentials, and PostgreSQL 17 logical replication.

## Production readiness checklist

Before exposing kinet to users outside `localhost`:

1. **Terminate HTTPS in front of `kinet-web`**:
   - Modern browsers restrict the Origin Private File System (**OPFS**) used by the Operator Workbench's WA-SQLite database to **secure contexts** (`https://` or `http://localhost`). Serving over plain HTTP on a non-localhost hostname disables OPFS persistence.
   - Set `COOKIE_SECURE=true` on `kinet-api` so the `kinet_refresh` cookie is only transmitted over HTTPS.
2. **Configure a persistent RS256 signing key**:
   - Generate an RSA >=2048-bit PKCS#8 private key and pass it via `JWT_PRIVATE_KEY_PEM` (stored in your secret manager).
   - Never rely on the ephemeral dev keypair in production or multi-replica deployments—all `kinet-api` replicas must share the same `JWT_PRIVATE_KEY_PEM`.
3. **Replace default database passwords**:
   - Override `DATABASE_URL` and PowerSync's PostgreSQL connection strings with strong, environment-specific credentials and TLS (`sslmode=verify-full` where supported).
4. **Configure `CORS_ALLOWED_ORIGINS` (if needed)**:
   - When serving the SPA and API behind the single-origin Nginx proxy (`kinet-web`), browsers make same-origin requests. If you also allow cross-origin clients, list explicit origins separated by commas (wildcard `*` is rejected because credentialed requests are enabled).
5. **Preserve streaming headers on any outer proxy/CDN**:
   - Ensure `/powersync/*` disables response buffering and permits long-lived HTTP/1.1 streaming and WebSocket upgrades (the bundled Nginx config sets `proxy_buffering off` and `3600s` timeouts).
   - Forward the client IP in `X-Forwarded-For` from a trusted proxy hop so the [built-in Nginx rate and connection limits](#proxy-limits) apply per client rather than to the proxy itself.
6. **Seed the initial administrator**:
   - Run `kinet-api seed-admin` once after the first deployment to create your initial `admin` account.

## Reverse proxy rate, connection, and body size limits {#proxy-limits}

The bundled `kinet-web` Nginx proxy enforces per-client-IP rate limits, concurrent connection limits (returning `429 Too Many Requests`), short request body/header timeouts (`15s`), and route-specific body size caps out of the box:

| Route group | Body size limit | Concurrency / rate limit (per client IP) |
|---|---|---|
| `/api/v1/auth/login` | `64 KB` | Up to 10 concurrent connections; `30 req/min` (burst `25`) |
| `/api/v1/auth/signup`, `/api/v1/auth/signup/complete` | `64 KB` | Up to 10 concurrent connections; `10 req/min` (burst `5`) |
| Other `/api/v1/auth/*` routes | `64 KB` | Up to 10 concurrent connections; `60 req/min` (burst `30`) |
| `/api/v1/auth/me/avatar` | `3 MB` | Up to 32 concurrent connections; `30 req/s` (burst `60`) |
| Single-POST and chunked attachment upload routes | `6 MB` | Up to 32 concurrent connections; `30 req/s` (burst `60`); chunked part uploads stream unbuffered |
| General `/api/*` routes | `2 MB` | Up to 32 concurrent connections; `30 req/s` (burst `60`) |
| `/powersync/*` streaming sync | `256 KB` | Up to 16 concurrent streams |

Operational notes:

- **Trusted proxy headers**: `kinet-web` resolves the client IP recursively from `X-Forwarded-For` only when the upstream peer is on loopback or a private network (`127.0.0.1/32`, `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `::1/128`, `fc00::/7`), ignoring spoofed headers from untrusted direct clients. If an outer proxy or CDN connects from a public IP range without a local proxy hop, add its CIDR to `set_real_ip_from` in `infra/nginx/default.conf` or enforce equivalent limits at the edge (for example, CloudFront WAF).
- **Shared office NATs**: If many operators share a single egress IP address, raise the `/powersync/` connection limit (`powersync_conn`) or `/api/v1/auth/login` burst to match your team size.
- **Isolating Nginx temp storage**: On single-node deployments where `kinet-web` shares a disk with PostgreSQL, mount `/var/cache/nginx` on a size-limited `tmpfs` (for example `64m`) so buffered upload bodies can never compete for database disk space.

## Generating an RS256 signing key

Generate a 2048-bit PKCS#8 RSA keypair with OpenSSL:

```bash
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out jwt-private.pem
openssl pkey -in jwt-private.pem -pubout -out jwt-public.pem
```

Pass the contents of `jwt-private.pem` into `JWT_PRIVATE_KEY_PEM` (either raw multiline PEM or with literal `\n` escapes). Optionally pass `jwt-public.pem` to `JWT_PUBLIC_KEY_PEM` for startup consistency verification.

For rotating keys later without dropping active sessions, follow [Zero-downtime RS256 key rotation](../architecture/authentication.md#zero-downtime-rs256-key-rotation).

## Email delivery worker process layout

Outbound email notifications run inside a single-active-sender background worker with automatic PostgreSQL-coordinated failover:

- **In-process default (`EMAIL_WORKER_IN_PROCESS=true`)**: By default, every `kinet-api` server process runs the email delivery worker alongside the HTTP API. This requires no extra container and is used by the default Docker Compose and AWS reference stacks.
- **Dedicated worker container (`kinet-api email-worker`)**: To isolate email delivery from API serving—for example, to control outbound egress or restart workers independently—set `EMAIL_WORKER_IN_PROCESS=false` on your `kinet-api` API replicas and run `kinet-api email-worker` as a separate container or process (with the same `DATABASE_URL` and email queue settings). Note that `kinet-api email-worker` does not run database migrations or apply `SMTP_*` startup overrides; keep the `kinet-api` server process running those.
- **Single-active-sender HA failover**: Whether running in-process or as standalone worker containers, only one active worker drains the delivery queue at a time so the configured SMTP send rate (`EMAIL_SEND_RATE_PER_SECOND`) stays exact across the relay. Additional replicas remain on warm standby and take over automatically within one poll interval (`EMAIL_QUEUE_POLL_INTERVAL_SECONDS`, default 5 seconds) if the active sender exits or loses its database connection. Scaling replicas increases failover availability rather than parallel SMTP throughput.
- **Crash-safe lease reclamation**: If an active sender crashes while sending a batch, its in-flight deliveries expire after 15 minutes and are reclaimed automatically without consuming retry attempts.
- **Share encryption keys across API and worker**: Every `kinet-api` API replica and `kinet-api email-worker` container must share the same `SECRET_ENCRYPTION_KEY` (or shared `SECRET_KEY_FILE`), plus any active `SECRET_ENCRYPTION_KEY_FALLBACKS` during key rotation, so the worker can decrypt saved SMTP credentials. See [Secret encryption](./configuration.md#secret-encryption) and [Outgoing email queue worker](./configuration.md#outgoing-email-queue-worker).

## Tenant subdomains {#tenant-subdomains}

Every tenant can be opened at `<tenant name>.<host of APP_BASE_URL>`. There is no switch to turn on, but the address must reach kinet:

1. Set `APP_BASE_URL` to the main address, for example `https://kinet.example.com`.
2. Add a wildcard DNS record (`*.kinet.example.com`) pointing to the same server.
3. Use a TLS certificate that covers both `kinet.example.com` and `*.kinet.example.com`.
4. If your own reverse proxy or load balancer sits in front, make it pass the original `Host` header to `kinet-web`.

The names `admin`, `api`, `app`, `staging`, and `www` are reserved: no tenant can be created with them, and the sign-in page at such an address, for example `https://www.kinet.example.com`, asks for the tenant name like the main address does. Any other single name in front of the main host is treated as a tenant name, so do not use one as an alias for the main address.

To try it locally, set `APP_BASE_URL=http://localhost:3000` and open `http://default.localhost:3000`. Subdomains do not work when `APP_BASE_URL` is unset or holds an IP address. In the AWS deployment (`infra/aws/`), set `CUSTOM_DOMAIN` in `infra/aws/demo.env` to enable wildcard subdomains on CloudFront with a free ACM certificate; when `CUSTOM_DOMAIN` is unset, it falls back to `*.cloudfront.net` and users type the tenant name.

## AWS deployment reference (`infra/aws/`)

The repository includes a self-contained CloudFormation and Docker Compose deployment under `infra/aws/` tailored for an AWS Free Tier demo or single-node cloud deployment:

- **CloudFront** provides HTTPS termination required for OPFS and `COOKIE_SECURE=true`, forwarding `/api/*`, `/.well-known/*`, `/powersync/*`, and the viewer `Host` header without caching. By default it uses `*.cloudfront.net`; setting `CUSTOM_DOMAIN` in `infra/aws/demo.env` attaches a free `us-east-1` ACM wildcard certificate (`<domain>` and `*.<domain>`) so tenants can sign in at per-tenant subdomains (`https://<tenant>.<domain>/login`). Browsers can connect over IPv4 or IPv6; CloudFront reaches EC2 over IPv6 only, which avoids the public IPv4 address charge.
- **EC2 Auto Scaling Group + stable IPv6 origin** (single-node `Desired=1` Auto Scaling Group in a single AZ running Amazon Linux 2023 with 2 GB swap, using `MixedInstancesPolicy` (`price-capacity-optimized`) over candidate x86_64 Spot types `t3.micro` / `t3a.micro` / `t2.micro` by default or On-Demand via `USE_SPOT=false`, auto-attaching a network interface with a stable IPv6 address and self-bootstrapping from a private deploy S3 bucket on Spot replacement, and managed via AWS Systems Manager Session Manager with no SSH port exposed) runs `kinet-web`, `kinet-api`, `powersync`, and a memory-tuned **PostgreSQL 17** container (logical replication enabled, hosting both `kinet` and `powersync_storage`) via Docker Compose.
- **Amazon S3** provides a private, encrypted attachment bucket managed by CloudFormation and accessed through the EC2 instance role (zero static access keys), supporting up to 1 GiB file uploads with a 2-day lifecycle rule, daily reset cleanup, and automatic bucket emptying during `teardown.sh`.

Because the instance has no public IPv4 address, any external service you configure, such as a custom Decision API, storage endpoint, or direct SMTP relay, must be reachable over IPv6. For Resend (whose SMTP endpoint is IPv4-only), set `SMTP_RESEND_BRIDGE=true` in `infra/aws/demo.env` to enable the optional local Rust sidecar that relays SMTP traffic over IPv6 to Resend's HTTPS API.

The deployment scripts follow a repeatable lifecycle (`infra/aws/README.md` has the step-by-step commands):

1. Configure `infra/aws/demo.env`.
2. Build and push `linux/amd64` images with `build-push.sh`.
3. Provision secrets, CloudFormation stack, and containers with `deploy.sh`.
4. Seed accounts (and optional sample data) with `seed.sh`.
5. Run end-to-end checks against the live HTTPS URL with `verify.sh`.
6. Clean up all resources with `teardown.sh` when finished.

## Health checks and monitoring probes

Configure your load balancer or container orchestrator against `kinet-api`'s health endpoints (also proxied through `kinet-web`):

| Endpoint | Purpose | Success |
|---|---|---|
| `GET /healthz` | Liveness probe — confirms the HTTP server process is responsive. | `200 OK` |
| `GET /readyz` | Readiness probe — verifies active PostgreSQL connectivity. | `200 OK` |
| `GET /.well-known/jwks.json` | Confirms public RS256 keys are published for PowerSync. | `200 OK` |
