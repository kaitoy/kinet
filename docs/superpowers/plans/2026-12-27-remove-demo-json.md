# Remove `/demo.json` Mechanism Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Remove the `/demo.json` public credential exposure mechanism across frontend, Nginx, AWS deployment/verification scripts, tests, and documentation while preserving automatic seeding of demo accounts and sample tickets.

**Architecture:** Cleanly delete `/demo.json` fetching and rendering from `LoginPage` (plus the unused `AuthCard.footer` prop), drop the Nginx `location = /demo.json` rule, remove `/opt/kinet/demo.json` generation/mount/`DEMO_NOTICE` wiring from `infra/aws/` (adding `rm -f /opt/kinet/demo.json` for Day-2 cleanup), and keep all demo seeding scripts (`seed-demo.mjs`, `seed.sh`, `demo-reset.*`, SSM parameters) untouched.

**Tech Stack:** React 19, TypeScript, Vitest, Nginx, Bash/Python (AWS EC2 bootstrap), Docusaurus (`website/`).

**Spec:** `docs/superpowers/specs/2026-12-27-remove-demo-json-design.md`

## Global Constraints

- All code comments, documentation, and commit messages must be in English, except `website/i18n/ja/` Japanese manual translations.
- Preserve automatic seeding of `admin`, `operator`, and `requester` accounts (`AUTO_SEED_DEMO`, `DEMO_OPERATOR_*`, `DEMO_REQUESTER_*`, SSM secrets, `seed-demo.mjs`, `seed.sh`, `demo-reset.sh`, `demo-reset.sql`).
- Run `pnpm run build` before `pnpm test --run` in `web/` so `bundle-isolation.test.ts` inspects the updated bundle.
- Update both English and Japanese manual pages under `website/` in the same change and verify `cd website && pnpm run build`.

## Review Focus

- **Unnecessary `/demo.json` network request on `/login`:** Loading `/login` (on apex or any tenant subdomain) must never call `fetch('/demo.json')`; pinned by the new assertion in Task 1.
- **Day-2 EC2 rollout with pre-existing `/opt/kinet/demo.json`:** Existing EC2 instances retain files under `/opt/kinet/` across deploys, so `bootstrap.sh` must explicitly remove `/opt/kinet/demo.json` before bringing up containers (Task 2).
- **Unused `import json` or `CardFooter`/`Separator` imports causing lint/typecheck errors:** `tsconfig.json` enforces `noUnusedLocals`; Task 1 removes unused UI imports and Task 2 removes unused `import json` in `bootstrap.sh`.
- **Stale `infra/aws/verify.sh` failing after `/demo.json` removal:** `verify.sh` previously failed deployment verification if `GET /demo.json` did not return `"accounts"`; Task 2 updates `verify.sh` so live verification passes without `/demo.json` while still testing subdomain sign-in and E2E with SSM demo operator credentials.
- **Documentation drift between `README.md`, `infra/aws/README.md`, and `website/` (EN + JA):** Task 3 updates every doc and verifies `website/` builds cleanly for both locales and `git grep` finds no stale `/demo.json` or `DEMO_NOTICE` references outside `docs/superpowers/`.

---

### Task 1: Remove `/demo.json` Fetch and Demo Panel from Auth UI

**Files:**
- Modify: `web/src/auth/LoginPage.tsx`
- Modify: `web/src/auth/AuthCard.tsx`
- Test: `web/src/auth/__tests__/auth-routing.test.tsx`

**Interfaces:**
- Consumes: `useAuth`, `useLoginOptions`, `readLastTenant`, `AuthCard`, `AuthLink`
- Produces: `AuthCard({ title, description, error, children })` (without `footer` prop) and `LoginPage()` (never fetches `/demo.json` or renders a demo accounts panel)

- [ ] **Step 1: Update tests in `web/src/auth/__tests__/auth-routing.test.tsx` to assert `/login` never fetches `/demo.json` or renders a demo accounts panel**

Replace the five `/demo.json` tests (lines 429–646) with a single test:

```tsx
  it('renders the sign-in form without requesting /demo.json or showing a demo accounts panel', async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/login-options') {
        return jsonResponse({ tenant: null, signup: true });
      }
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/login']}>
        <App />
      </MemoryRouter>,
    );

    await screen.findByRole('heading', { name: /sign in/i });
    await screen.findByRole('link', { name: /create an account/i });

    const requestedUrls = fetchMock.mock.calls.map(([input]) =>
      typeof input === 'string' ? input : input.toString(),
    );
    expect(requestedUrls).not.toContain('/demo.json');
    expect(screen.queryByRole('complementary', { name: /demo accounts/i })).toBeNull();
  });
```

- [ ] **Step 2: Run the auth-routing test to verify it fails before removing `/demo.json` fetch**

Run: `cd web && pnpm test --run src/auth/__tests__/auth-routing.test.tsx`
Expected: FAIL because `LoginPage` still calls `fetch('/demo.json', ...)`.

- [ ] **Step 3: Remove `/demo.json` logic from `web/src/auth/LoginPage.tsx` and unused `footer` prop from `web/src/auth/AuthCard.tsx`**

In `web/src/auth/LoginPage.tsx`:
- Delete `DemoAccount`, `DemoConfig`, `parseDemoConfig`, `demoConfig` state, the `/demo.json` `useEffect`, `applyDemoAccount`, and the `footer={...}` prop passed to `<AuthCard>`.
- Remove unused imports `CardFooter` (`@/components/ui/card`) and `Separator` (`@/components/ui/separator`).

In `web/src/auth/AuthCard.tsx`:
- Remove the `footer?: ReactNode` prop from `AuthCard`'s signature and `{footer}` from its JSX (check that no other callers pass `footer`).

- [ ] **Step 4: Build and run the full frontend test suite**

Run: `cd web && pnpm run build && pnpm test --run`
Expected: TypeScript compilation (`tsc --noEmit`), Vite production build, `auth-routing.test.tsx`, and `bundle-isolation.test.ts` all PASS with zero errors.

- [ ] **Step 5: Commit Task 1**

```bash
git add web/src/auth/LoginPage.tsx web/src/auth/AuthCard.tsx web/src/auth/__tests__/auth-routing.test.tsx
git commit -m "refactor(web): remove /demo.json fetch and demo accounts panel from LoginPage"
```

---

### Task 2: Remove `/demo.json` and `DEMO_NOTICE` from Nginx and AWS Deployment Scripts

**Files:**
- Modify: `infra/nginx/default.conf`
- Modify: `infra/aws/bootstrap.sh`
- Modify: `infra/aws/docker-compose.yml`
- Modify: `infra/aws/deploy.sh`
- Modify: `infra/aws/lib.sh`
- Modify: `infra/aws/demo.env.example`
- Modify: `infra/aws/verify.sh`

**Interfaces:**
- Consumes: SSM parameters `/<PROJECT_NAME>/admin/password`, `/<PROJECT_NAME>/demo/operator-password`, `/<PROJECT_NAME>/demo/requester-password`; `infra/aws/seed-demo.mjs`
- Produces: AWS deployment bundle without `/demo.json` or `DEMO_NOTICE`, while still seeding `admin`, `operator`, and `requester` accounts and demo tickets when `AUTO_SEED_DEMO=true`.

- [ ] **Step 1: Remove `location = /demo.json` from `infra/nginx/default.conf`**

Delete the `# Optional public demo credentials metadata (404 when absent)` comment and `location = /demo.json { ... }` block (lines 129–133).

- [ ] **Step 2: Remove `/opt/kinet/demo.json` generation and mount from `infra/aws/bootstrap.sh` and `infra/aws/docker-compose.yml`**

In `infra/aws/bootstrap.sh`:
- Inside the inline Python block: remove `import json` (unused once `demo_payload` is gone) and remove the `demo_payload = { ... }` / `open("/opt/kinet/demo.json", ...)` / `os.chmod("/opt/kinet/demo.json", ...)` block.
- Add `rm -f /opt/kinet/demo.json` (in bash, before `docker compose up`) so existing EC2 instances upgraded via Day-2 deploy remove any previously written `/opt/kinet/demo.json`.
- Keep reading `demo_op_pw` and `demo_req_pw` from SSM, writing them to `/opt/kinet/.env`, and running `seed-demo.mjs` when `AUTO_SEED_DEMO=true`.

In `infra/aws/docker-compose.yml`:
- Under `services.kinet-web`, remove the `volumes:` section (`- ./demo.json:/usr/share/nginx/html/demo.json:ro`).

- [ ] **Step 3: Remove `DEMO_NOTICE` from `infra/aws/deploy.sh`, `infra/aws/lib.sh`, and `infra/aws/demo.env.example`**

- `infra/aws/deploy.sh`: remove `DEMO_NOTICE="$DEMO_NOTICE" \` from the `node -e` env list and `"DEMO_NOTICE",` from the `keys` array.
- `infra/aws/lib.sh`: remove `export DEMO_NOTICE="${DEMO_NOTICE:-Public demo — data resets daily at 03:00 JST.}"`.
- `infra/aws/demo.env.example`: update comment on `DEMO_OPERATOR_EMAIL`/`DEMO_REQUESTER_EMAIL` from `(passwords are auto-generated in SSM and published in /demo.json)` to `(passwords are auto-generated and stored only in SSM Parameter Store)`, and delete the `DEMO_NOTICE` comment and variable.

- [ ] **Step 4: Update `infra/aws/verify.sh` to drop `/demo.json` checks and update the manual checklist**

- Update header comment and step 1 log line to list `/healthz`, `/readyz`, and `/.well-known/jwks.json`.
- Remove `curl -fsS "${APP_URL}/demo.json" | grep -q '"accounts"' || die "/demo.json check failed"`.
- Update the manual browser checklist at the bottom so it instructs signing in with the seeded Operator/Requester credentials from SSM Parameter Store instead of checking for a Demo Accounts panel or clicking **Use**.

- [ ] **Step 5: Verify shell syntax and check for lingering references in `infra/`**

Run:
```bash
bash -n infra/aws/bootstrap.sh infra/aws/deploy.sh infra/aws/lib.sh infra/aws/verify.sh
git grep -n "demo\.json\|DEMO_NOTICE" infra/ web/
```
Expected: `bash -n` exits 0 with no output; `git grep` exits 1 (zero matches).

- [ ] **Step 6: Commit Task 2**

```bash
git add infra/nginx/default.conf infra/aws/bootstrap.sh infra/aws/docker-compose.yml infra/aws/deploy.sh infra/aws/lib.sh infra/aws/demo.env.example infra/aws/verify.sh
git commit -m "refactor(infra): remove /demo.json generation, Nginx route, and DEMO_NOTICE"
```

---

### Task 3: Update Documentation and Bilingual Manual (`website/` EN & JA)

**Files:**
- Modify: `README.md`
- Modify: `infra/aws/README.md`
- Modify: `website/docs/architecture/overview.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/architecture/overview.md`
- Modify: `website/docs/getting-started/initial-setup.md`
- Modify: `website/i18n/ja/docusaurus-plugin-content-docs/current/getting-started/initial-setup.md`
- Modify: `.claude/skills/verify/SKILL.md`

**Interfaces:**
- Consumes: Updated behavior from Tasks 1 and 2.
- Produces: Accurate English and Japanese documentation with zero references to `/demo.json` or the removed Demo Accounts **Use** panel.

- [ ] **Step 1: Update `README.md` and `infra/aws/README.md`**

- `README.md` (`## Live demo`): remove the instruction to click **Use** in the demo accounts panel and the pre-configured Operator/Requester email table; explain instead that visitors can open `https://kinet-demo.kaitoy.xyz` and click **Create an account** to spin up their own temporary tenant (reset daily at 03:00 JST / 18:00 UTC) and access it at `https://<tenant>.kinet-demo.kaitoy.xyz/login`.
- `infra/aws/README.md`:
  - Architecture diagram: change `(Nginx reverse proxy + React SPA + /demo.json, 64m limit)` to `(Nginx reverse proxy + React SPA, 64m limit)`.
  - Step 5 (`verify.sh`): remove `and /demo.json` from the checked paths list.
  - `## Public Demo Accounts & Daily Reset` (rename to `## Seeded Demo Accounts & Daily Reset`): replace the `/demo.json` / **Use** button bullet with a note that `operator@demo.kinet.invalid` and `requester@demo.kinet.invalid` are seeded automatically with random passwords stored only in SSM Parameter Store (`/<PROJECT_NAME>/demo/operator-password` and `/<PROJECT_NAME>/demo/requester-password`), not exposed on `/login`.

- [ ] **Step 2: Update `website/` English and Japanese manuals and `.claude/skills/verify/SKILL.md`**

- `website/docs/architecture/overview.md` & `website/i18n/ja/docusaurus-plugin-content-docs/current/architecture/overview.md`: remove the `/demo.json` row from the Nginx routing table.
- `website/docs/getting-started/initial-setup.md` & `website/i18n/ja/docusaurus-plugin-content-docs/current/getting-started/initial-setup.md`: remove the `Optional demo login hints` / `デモログインヒント（任意）` section and remove demo login hints from the frontmatter `description`.
- `.claude/skills/verify/SKILL.md`: remove `and 404 /demo.json` from the login page expected-noise sentence.

- [ ] **Step 3: Build the Docusaurus manual site across locales and run final repo-wide grep**

Run:
```bash
cd website && pnpm run build
git grep -n "demo\.json\|DEMO_NOTICE" -- ":!docs/superpowers/"
```
Expected: `website` builds cleanly for both `en` and `ja`; `git grep` returns zero matches outside `docs/superpowers/`.

- [ ] **Step 4: Commit Task 3**

```bash
git add README.md infra/aws/README.md website/ .claude/skills/verify/SKILL.md
git commit -m "docs: remove /demo.json references across README, AWS guide, and manual"
```
