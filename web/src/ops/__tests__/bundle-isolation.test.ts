import fs from 'node:fs';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  ApiClientError,
  apiFetch,
  clearAuthSession,
  ensureFreshToken,
  getAccessToken,
  setAccessToken,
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

describe('portal build chunk isolation', () => {
  it('portal build chunk does not reference powersync or wa-sqlite and index does not eagerly bundle powersync', () => {
    const distDir = path.resolve(__dirname, '../../../dist/assets');
    expect(fs.existsSync(distDir)).toBe(true);

    const jsFiles = fs.readdirSync(distDir).filter((file) => file.endsWith('.js'));
    const portalFiles = jsFiles.filter((file) => file.includes('PortalApp'));
    const indexFiles = jsFiles.filter((file) => file.startsWith('index-'));

    expect(portalFiles.length).toBeGreaterThan(0);
    expect(indexFiles.length).toBeGreaterThan(0);

    for (const file of portalFiles) {
      const content = fs.readFileSync(path.join(distDir, file), 'utf8');
      expect(content).not.toContain('powersync');
      expect(content).not.toContain('wa-sqlite');
      expect(content).not.toContain('WASQLite');
      expect(content.toLowerCase()).not.toContain('powersync');
    }

    for (const file of indexFiles) {
      const content = fs.readFileSync(path.join(distDir, file), 'utf8');
      expect(content).not.toContain('powersync');
      expect(content).not.toContain('wa-sqlite');
      expect(content).not.toContain('WASQLite');
      expect(content.toLowerCase()).not.toContain('powersync');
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
});
