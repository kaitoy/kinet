---
title: Architecture overview
description: High-level system architecture, single-origin Nginx routing, and strict workspace isolation in kinet.
---

# Architecture overview

kinet combines a local-first **Command Query Responsibility Segregation (CQRS)** design for IT operators with a traditional lightweight REST path for end-user requesters—all behind a single web origin.

![kinet system architecture diagram](/img/readme-architecture.svg#gh-light-mode-only)
![kinet system architecture diagram](/img/readme-architecture-dark.svg#gh-dark-mode-only)

## Core components

| Component | Technology | Responsibility |
|---|---|---|
| **Web proxy & SPA (`kinet-web`)** | Nginx + React / TypeScript SPA (Tailwind CSS & shadcn/ui) | Serves static assets with route-level code splitting (`/ops/*` vs. `/portal/*`) and reverse-proxies API and PowerSync traffic under one origin. |
| **API server (`kinet-api`)** | Stateless Rust (Axum + SQLx) | Handles authentication, JWKS publication, optimistic sync uploads, 3-way conflict merging, archive search, portal REST endpoints, the MCP server for AI agents, administration, optional Decision API suggestions, and the daily archive scheduler. |
| **Sync engine (`powersync`)** | PowerSync Service | Consumes PostgreSQL 17 logical replication WAL, maintains bucket state in isolated storage, verifies operator JWTs against JWKS, and streams active changes to Operator Workbench clients. |
| **Primary database (`postgres`)** | PostgreSQL 17 (`wal_level=logical`) | Single source of truth for users, tickets, comments, links, custom field schemas, audit logs, and full-history `pg_trgm` search. |
| **Attachment storage** | S3-compatible object storage (AWS S3, Cloudflare R2, MinIO; `adobe/s3mock` in local Compose) | Holds ticket and comment attachment files. Only metadata lives in PostgreSQL and syncs to browsers; files are streamed through `kinet-api` with per-request authorization. |
| **PowerSync bucket storage (`postgres-powersync-storage`)** | PostgreSQL 17 | Dedicated database storing PowerSync internal sync buckets so sync metadata never contends with application queries. |

## Single-origin Nginx routing

Serving everything through one origin keeps cookie authentication (`SameSite=Lax`) simple and avoids cross-origin overhead:

| Path | Upstream | Notes |
|---|---|---|
| `/assets/` | Static files | Hashed Vite bundles cached with `max-age=31536000, immutable`. |
| `/healthz`, `/readyz` | `kinet-api:8080` | Liveness and PostgreSQL readiness probes. |
| `/openapi.json`, `/api-doc`, `/api-doc/scalar.js` | `kinet-api:8080` | Operator/admin-gated OpenAPI spec and self-hosted Scalar API reference. |
| `/.well-known/` | `kinet-api:8080` | Public RFC 7517 JWKS endpoint (`/.well-known/jwks.json`) and OAuth discovery for MCP clients. |
| `/mcp`, `/oauth/token` | `kinet-api:8080` | [MCP server](../guides/ai-agents.md) for AI agents, including their unbuffered event streams, and the [token endpoint](./authentication.md#mcp-oauth) of its OAuth flow. |
| `/api/` | `kinet-api:8080` | REST endpoints (auth, sync upload, archive search, portal, admin, suggestions, attachments; request bodies up to `30m`). |
| `/powersync/` | `powersync:8080/` | Streaming NDJSON/WebSocket proxy with buffering disabled and `3600s` read/send timeouts. |
| `/` | Static SPA fallback | Serves `/index.html` for client-side routes (`/login`, `/ops/*`, `/portal/*`). |

## Zero-WASM Requester Portal boundary

Route-level lazy loading keeps `/portal/*` completely isolated from the Operator Workbench:

- Operators visiting `/ops/*` load the PowerSync Web SDK and WA-SQLite WebAssembly module to maintain their local OPFS cache.
- Requesters visiting `/portal/*` never download `@powersync/web`, SQLite WASM, or any workbench code, and never open a sync stream. Automated bundle-isolation tests verify this separation on every build.
