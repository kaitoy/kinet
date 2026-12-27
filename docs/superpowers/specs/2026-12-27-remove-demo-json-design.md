# Remove `/demo.json` Credential Exposure Design

**Date:** 2026-12-27
**Status:** Approved

## Intent & Why

Stop exposing default tenant demo user passwords on the `/login` page by removing the `/demo.json` mechanism completely, while preserving automatic seeding of the demo accounts (`admin`, `operator`, `requester`) and sample tickets in the AWS demo environment.

## Goals, Non-Goals & Anti-Goals

- **Goals:**
  - Remove `/demo.json` fetching, parsing, and the Demo Accounts quick-fill panel from `web/src/auth/LoginPage.tsx` (and the now-unused `footer` prop on `AuthCard`).
  - Remove `location = /demo.json` from `infra/nginx/default.conf`.
  - Stop generating, mounting, configuring (`DEMO_NOTICE`), and probing `/demo.json` in `infra/aws/`, and delete any stale `/opt/kinet/demo.json` during Day-2 EC2 rollouts.
  - Keep all tests, AWS operational docs, `README.md`, and bilingual user manual (`website/`, EN & JA) synchronized.
- **Non-Goals:**
  - Removing automatic seeding of the default tenant's `admin`, `operator`, and `requester` accounts or sample tickets (`AUTO_SEED_DEMO`, `DEMO_OPERATOR_*`, `DEMO_REQUESTER_*`, SSM password parameters, `seed-demo.mjs`, `seed.sh`, `demo-reset.sh`, `demo-reset.sql` remain intact).
  - Adding a replacement login-page notice banner for `DEMO_NOTICE`.
- **Anti-Goals:**
  - Leaving dead `/demo.json` client fetches or Nginx routes that generate unnecessary `404` requests on `/login`.
  - Breaking `verify.sh` / E2E tests or Day-2 upgrades on existing EC2 instances that still have `/opt/kinet/demo.json` on disk.

## Constraints

- Documentation, code comments, and commit messages must be in English (`AGENTS.md`), except `website/i18n/ja/` Japanese manual pages.
- Frontend tests must follow `pnpm run build` so `bundle-isolation.test.ts` inspects the fresh production bundle.
- Manual site (`website/`) must update both English and Japanese pages together and pass `pnpm run build`.

## Approaches

1. **Remove `/demo.json` end-to-end while keeping demo user seeding (Chosen):** Delete `/demo.json` across frontend, Nginx, AWS deploy/verify scripts, tests, and docs, while keeping SSM password generation, `seed-demo.mjs`, and daily reset untouched.
2. **Disable `/demo.json` generation only in `infra/aws/` (Rejected):** Leaves unused UI code, Nginx config, and `404 /demo.json` requests on every `/login` page load.
3. **Remove demo user seeding as well (Rejected):** Violates the requirement to keep automatic demo user creation (and breaks `seed-demo.mjs` / `verify.sh` E2E verification).

## Decisions

- `DEMO_NOTICE` was only ever rendered inside the `/demo.json` panel, so it is removed together with `/demo.json` from `infra/aws/deploy.sh`, `infra/aws/lib.sh`, and `infra/aws/demo.env.example` (coder's call, approved).
- `infra/aws/bootstrap.sh` runs `rm -f /opt/kinet/demo.json` so existing EC2 hosts remove any previously generated file on re-deploy.
- `README.md` live demo instructions are updated to stop referencing the removed Demo Accounts **Use** panel.
