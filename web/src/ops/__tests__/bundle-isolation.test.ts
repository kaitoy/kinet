import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  ApiClientError,
  apiFetch,
  applyAuthSession,
  clearAuthSession,
  ensureFreshToken,
  getAccessToken,
  refreshSession,
  setAccessToken,
  subscribeAuthSession,
} from '../../shared/api';
import { generateUuidV7 } from '../../shared/uuid';

const UUID_V7_REGEX =
  /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

describe('generateUuidV7', () => {
  it('generates valid RFC 9562 UUIDv7 strings that stay strictly monotonic across rapid calls', () => {
    const generated: string[] = [];
    for (let i = 0; i < 500; i++) {
      generated.push(generateUuidV7());
    }

    for (let i = 0; i < generated.length; i++) {
      expect(generated[i]).toMatch(UUID_V7_REGEX);
      if (i > 0) {
        expect(generated[i] > generated[i - 1]).toBe(true);
      }
    }

    expect(new Set(generated).size).toBe(generated.length);
  });
});

const STATIC_IMPORT_RE =
  /(?:^|[;}\n\r])\s*(?:import(?:\s*\{[^}]*\}\s*from\s*|\s*\*\s*as\s+[\w$]+\s*from\s*|\s+[\w$]+(?:\s*,\s*(?:\{[^}]*\}|\*\s*as\s+[\w$]+))?\s*from\s*|\s*)|export(?:\s*\{[^}]*\}\s*from\s*|\s*\*(?:\s*as\s+[\w$]+)?\s*from\s*))["'](\.[^"']+)["']/g;

function extractStaticRelativeImports(code: string): string[] {
  const imports: string[] = [];
  STATIC_IMPORT_RE.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = STATIC_IMPORT_RE.exec(code)) !== null) {
    imports.push(match[1]);
  }
  return imports;
}

function collectStaticReachableChunks(entryFiles: string[]): string[] {
  const visited = new Set<string>();
  const queue = entryFiles.map((file) => path.resolve(file));

  while (queue.length > 0) {
    const current = queue.shift()!;
    if (visited.has(current)) {
      continue;
    }
    visited.add(current);

    if (!fs.existsSync(current)) {
      continue;
    }
    const content = fs.readFileSync(current, 'utf8');
    for (const specifier of extractStaticRelativeImports(content)) {
      const target = path.resolve(path.dirname(current), specifier);
      if (!visited.has(target)) {
        queue.push(target);
      }
    }
  }

  return Array.from(visited);
}

function stripViteMapDeps(code: string): string {
  return code.replace(/const\s+__vite__mapDeps\s*=[^;]+;/g, '');
}

function assertNoForbiddenReferences(code: string, label: string): void {
  expect(code, `${label} must not reference powersync`).not.toMatch(/powersync/i);
  expect(code, `${label} must not reference wa-sqlite`).not.toMatch(/wa-sqlite/i);
  expect(code, `${label} must not reference WASQLite`).not.toContain('WASQLite');
}

function assertBundleIsolation(distDir: string): void {
  expect(fs.existsSync(distDir)).toBe(true);

  const jsFiles = fs.readdirSync(distDir).filter((file) => file.endsWith('.js'));
  const portalFiles = jsFiles.filter((file) => file.includes('PortalApp'));
  const indexFiles = jsFiles.filter((file) => file.startsWith('index-'));

  expect(portalFiles.length).toBeGreaterThan(0);
  expect(indexFiles.length).toBeGreaterThan(0);

  const indexSet = new Set(indexFiles);

  // 1. Traverse all static ES imports reachable from PortalApp*.js.
  const portalReachable = collectStaticReachableChunks(
    portalFiles.map((file) => path.join(distDir, file)),
  );
  for (const chunkPath of portalReachable) {
    const fileName = path.basename(chunkPath);
    expect(fileName, `portal must not statically reach ${fileName}`).not.toMatch(
      /powersync|wa-sqlite|WASQLite|OpsApp/i,
    );
    const rawContent = fs.readFileSync(chunkPath, 'utf8');
    const contentToScan = indexSet.has(fileName) ? stripViteMapDeps(rawContent) : rawContent;
    assertNoForbiddenReferences(contentToScan, `portal reachable chunk ${fileName}`);
  }

  // 2. Verify entry chunk(s) do not statically import OpsApp/powersync/wa-sqlite or bundle them eagerly.
  const indexReachable = collectStaticReachableChunks(
    indexFiles.map((file) => path.join(distDir, file)),
  );
  for (const chunkPath of indexReachable) {
    const fileName = path.basename(chunkPath);
    expect(fileName, `entry must not statically reach ${fileName}`).not.toMatch(
      /powersync|wa-sqlite|WASQLite|OpsApp/i,
    );
    const rawContent = fs.readFileSync(chunkPath, 'utf8');
    for (const specifier of extractStaticRelativeImports(rawContent)) {
      expect(specifier, `entry ${fileName} has forbidden static import ${specifier}`).not.toMatch(
        /powersync|wa-sqlite|WASQLite|OpsApp/i,
      );
    }
    const contentToScan = indexSet.has(fileName) ? stripViteMapDeps(rawContent) : rawContent;
    assertNoForbiddenReferences(contentToScan, `entry reachable chunk ${fileName}`);
  }
}

describe('portal build chunk isolation', () => {
  it('portal build chunk and its transitive static imports do not reference powersync or wa-sqlite, and entry has no static ops/powersync imports', () => {
    const distDir = path.resolve(__dirname, '../../../dist/assets');
    assertBundleIsolation(distDir);
  });

  it('catches transitive static imports from PortalApp and allows lazy __vite__mapDeps entries in index', () => {
    const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'kinet-bundle-check-'));
    try {
      const assetsDir = path.join(tmpRoot, 'assets');
      fs.mkdirSync(assetsDir, { recursive: true });

      // Valid lazy split layout: index has __vite__mapDeps referencing powersync & OpsApp,
      // and PortalApp statically imports index + shared helper without any powersync.
      fs.writeFileSync(
        path.join(assetsDir, 'index-abc.js'),
        'const __vite__mapDeps=(i,m=__vite__mapDeps,d=(m.f||(m.f=["assets/OpsApp-1.js","assets/powersync-2.js"])))=>i.map(i=>d[i]);const load=()=>import("./OpsApp-1.js");',
      );
      fs.writeFileSync(
        path.join(assetsDir, 'shared-1.js'),
        'export const label="Inquiry";',
      );
      fs.writeFileSync(
        path.join(assetsDir, 'PortalApp-1.js'),
        'import{label}from"./shared-1.js";import"./index-abc.js";export default label;',
      );

      expect(() => assertBundleIsolation(assetsDir)).not.toThrow();

      // Inject a transitive leak: shared-1.js statically imports wa-sqlite chunk.
      fs.writeFileSync(
        path.join(assetsDir, 'wa-sqlite-9.js'),
        'export const WASQLite = {};',
      );
      fs.writeFileSync(
        path.join(assetsDir, 'shared-1.js'),
        'import{WASQLite}from"./wa-sqlite-9.js";export const label=WASQLite;',
      );

      expect(() => assertBundleIsolation(assetsDir)).toThrow();
    } finally {
      fs.rmSync(tmpRoot, { recursive: true, force: true });
    }
  });
});

describe('apiFetch', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    clearAuthSession();
  });

  afterEach(() => {
    clearAuthSession();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('triggers a single-flight refresh on 401, updates in-memory token, and retries with new Bearer header', async () => {
    setAccessToken('expired-token');

    let refreshCount = 0;
    const seenAuthHeaders: Array<string | null> = [];

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const headers = new Headers(init?.headers);

      expect(init?.credentials).toBe('include');

      if (url === '/api/v1/auth/refresh') {
        expect(init?.method).toBe('POST');
        refreshCount += 1;
        await new Promise((resolve) => setTimeout(resolve, 10));
        return new Response(
          JSON.stringify({
            access_token: 'fresh-token',
            token_type: 'Bearer',
            expires_in: 900,
            user: {
              id: '01950000-0000-7000-8000-000000000001',
              display_name: 'Alice',
              email: 'alice@example.com',
              role: 'requester',
            },
          }),
          {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          },
        );
      }

      if (url === '/api/v1/portal/tickets') {
        const authHeader = headers.get('Authorization');
        seenAuthHeaders.push(authHeader);

        if (authHeader === 'Bearer expired-token') {
          return new Response(
            JSON.stringify({
              error: 'unauthorized',
              message: 'Unauthorized',
            }),
            {
              status: 401,
              headers: { 'Content-Type': 'application/json' },
            },
          );
        }

        if (authHeader === 'Bearer fresh-token') {
          return new Response(
            JSON.stringify({
              items: ['INQ-1'],
            }),
            {
              status: 200,
              headers: { 'Content-Type': 'application/json' },
            },
          );
        }
      }

      return new Response('Unexpected request', { status: 500 });
    });

    globalThis.fetch = fetchMock as typeof fetch;

    const [first, second] = await Promise.all([
      apiFetch<{ items: string[] }>('/api/v1/portal/tickets'),
      apiFetch<{ items: string[] }>('/api/v1/portal/tickets'),
    ]);

    expect(first).toEqual({ items: ['INQ-1'] });
    expect(second).toEqual({ items: ['INQ-1'] });
    expect(refreshCount).toBe(1);
    expect(getAccessToken()).toBe('fresh-token');
    expect(seenAuthHeaders).toEqual([
      'Bearer expired-token',
      'Bearer expired-token',
      'Bearer fresh-token',
      'Bearer fresh-token',
    ]);
  });

  it('parses JSON conflict error envelopes into ApiClientError without retrying non-401 errors', async () => {
    setAccessToken('valid-token');

    const fetchMock = vi.fn(async () => {
      return new Response(
        JSON.stringify({
          error: 'conflict',
          message: 'Conflict',
          conflicts: [
            {
              field: 'status',
              server_value: 'mitigated',
              client_value: 'resolved',
            },
          ],
        }),
        {
          status: 409,
          headers: { 'Content-Type': 'application/json' },
        },
      );
    });

    globalThis.fetch = fetchMock as typeof fetch;

    await expect(
      apiFetch('/api/v1/sync/upload', { method: 'POST', body: '{}' }),
    ).rejects.toMatchObject({
      name: 'ApiClientError',
      status: 409,
      code: 'conflict',
      message: 'Conflict',
      conflicts: [
        {
          field: 'status',
          server_value: 'mitigated',
          client_value: 'resolved',
        },
      ],
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(ApiClientError).toBeDefined();
  });

  it('does not trigger refresh on 401 from /api/v1/auth/login', async () => {
    const fetchMock = vi.fn(async () => {
      return new Response(
        JSON.stringify({
          error: 'unauthorized',
          message: 'Unauthorized',
        }),
        {
          status: 401,
          headers: { 'Content-Type': 'application/json' },
        },
      );
    });

    globalThis.fetch = fetchMock as typeof fetch;

    await expect(
      apiFetch('/api/v1/auth/login', {
        method: 'POST',
        body: JSON.stringify({ email: 'a@b.com', password: 'wrong' }),
      }),
    ).rejects.toMatchObject({
      status: 401,
      code: 'unauthorized',
      message: 'Unauthorized',
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it('ensureFreshToken reuses non-expiring JWT and silently refreshes near-expiry JWT', async () => {
    const makeJwt = (expOffsetSecs: number) => {
      const header = Buffer.from(JSON.stringify({ alg: 'RS256', typ: 'JWT' })).toString(
        'base64url',
      );
      const payload = Buffer.from(
        JSON.stringify({ exp: Math.floor(Date.now() / 1000) + expOffsetSecs }),
      ).toString('base64url');
      return `${header}.${payload}.sig`;
    };

    const validJwt = makeJwt(600);
    setAccessToken(validJwt);

    const fetchMock = vi.fn(async () => {
      return new Response(
        JSON.stringify({
          access_token: makeJwt(900),
          token_type: 'Bearer',
          expires_in: 900,
          user: {
            id: '01950000-0000-7000-8000-000000000001',
            display_name: 'Ops',
            email: 'ops@kinet.local',
            role: 'operator',
          },
        }),
        {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        },
      );
    });
    globalThis.fetch = fetchMock as typeof fetch;

    expect(await ensureFreshToken()).toBe(validJwt);
    expect(fetchMock).toHaveBeenCalledTimes(0);

    const expiringJwt = makeJwt(10);
    setAccessToken(expiringJwt);
    const refreshed = await ensureFreshToken();
    expect(refreshed).not.toBe(expiringJwt);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it('does not restore stale token or user when clearAuthSession is called while refreshSession is in flight', async () => {
    let resolveRefresh!: (value: Response) => void;
    const refreshDeferred = new Promise<Response>((resolve) => {
      resolveRefresh = resolve;
    });

    globalThis.fetch = vi.fn(async () => refreshDeferred) as typeof fetch;

    const observed: Array<string | null> = [];
    const unsubscribe = subscribeAuthSession((session) => {
      observed.push(session?.access_token ?? null);
    });

    try {
      const pendingRefresh = refreshSession();
      clearAuthSession();

      resolveRefresh(
        new Response(
          JSON.stringify({
            access_token: 'stale-refreshed-token',
            token_type: 'Bearer',
            expires_in: 900,
            user: {
              id: '01950000-0000-7000-8000-000000000001',
              display_name: 'Alice',
              email: 'alice@example.com',
              role: 'requester',
            },
          }),
          {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          },
        ),
      );

      const result = await pendingRefresh;
      expect(result).toBeNull();
      expect(getAccessToken()).toBeNull();
      expect(observed).toEqual([null]);
    } finally {
      unsubscribe();
    }
  });

  it('does not overwrite a newer login session when an older refreshSession resolves later', async () => {
    let resolveRefresh!: (value: Response) => void;
    const refreshDeferred = new Promise<Response>((resolve) => {
      resolveRefresh = resolve;
    });

    globalThis.fetch = vi.fn(async () => refreshDeferred) as typeof fetch;

    const pendingRefresh = refreshSession();

    applyAuthSession({
      access_token: 'newer-login-token',
      token_type: 'Bearer',
      expires_in: 900,
      user: {
        id: '01950000-0000-7000-8000-000000000099',
        display_name: 'New User',
        email: 'new@example.com',
        role: 'operator',
      },
    });

    resolveRefresh(
      new Response(
        JSON.stringify({
          access_token: 'stale-boot-token',
          token_type: 'Bearer',
          expires_in: 900,
          user: {
            id: '01950000-0000-7000-8000-000000000001',
            display_name: 'Old User',
            email: 'old@example.com',
            role: 'requester',
          },
        }),
        {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        },
      ),
    );

    const result = await pendingRefresh;
    expect(result).toBeNull();
    expect(getAccessToken()).toBe('newer-login-token');
  });
});
