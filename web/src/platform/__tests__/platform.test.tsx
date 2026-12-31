import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import App from '@/App';
import { ReadOnlyProvider } from '@/ops/readOnly';
import { getOpsDatabase } from '@/ops/OpsApp';
import { UserGroupsView } from '@/ops/components/UserGroupsView';
import {
  changeSession,
  clearAuthSession,
  getAccessToken,
  ensureFreshToken,
  getCurrentTenant,
  getSessionEpoch,
  refreshSession,
} from '@/shared/api';
import { getAuthSessionIdentityKey } from '@/shared/opsStorage';
import type { UserGroupRecord, UserRecord } from '@/shared/types';
import { jsonResponse, pageOf } from '@/test-utils/apiResponse';
import { selectRadixOption } from '@/test-utils/radix';

const ACME = {
  id: 'tenant-acme',
  slug: 'acme',
  display_name: 'Acme Inc.',
  is_active: true,
  require_mfa: false,
  user_count: 1,
  created_at: '2026-12-26T00:00:00Z',
  updated_at: '2026-12-26T00:00:00Z',
};

function session(overrides: Record<string, unknown> = {}) {
  return {
    access_token: 'root-token',
    token_type: 'Bearer',
    expires_in: 900,
    user: {
      id: 'root',
      display_name: 'Root',
      email: 'root@example.com',
      role: 'super_admin',
      avatar_style: 'emblem',
    },
    tenant: null,
    impersonated_by: null,
    ...overrides,
  };
}

const REQUESTER_SESSION = session({
  access_token: 'requester-token',
  user: {
    id: 'bob',
    display_name: 'Bob',
    email: 'bob@acme.test',
    role: 'requester',
    avatar_style: 'emblem',
  },
  tenant: ACME,
  impersonated_by: { id: 'root', display_name: 'Root' },
});

const originalFetch = globalThis.fetch;
let requests: { url: string; method: string; body: unknown }[];

/** Serves `routes` by URL prefix (longest first) and records every request. */
function mockFetch(routes: Record<string, (url: string) => Response>) {
  const prefixes = Object.keys(routes).sort((a, b) => b.length - a.length);
  globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    requests.push({
      url,
      method: init?.method ?? 'GET',
      body: init?.body ? JSON.parse(String(init.body)) : undefined,
    });
    const prefix = prefixes.find((candidate) => url.startsWith(candidate));
    return prefix ? routes[prefix](url) : jsonResponse({ code: 'not_found', message: 'nope' }, 404);
  }) as typeof fetch;
}

function renderApp(path: string) {
  render(
    <MemoryRouter initialEntries={[path]}>
      <App />
    </MemoryRouter>,
  );
}

// Transform the lazy workspaces up front, so the first test does not wait for it.
beforeAll(async () => {
  await Promise.all([import('../PlatformApp'), import('@/portal/PortalApp')]);
});

beforeEach(() => {
  requests = [];
  clearAuthSession();
});

afterEach(() => {
  cleanup();
  clearAuthSession();
  globalThis.fetch = originalFetch;
  vi.restoreAllMocks();
});

describe('Platform Administration', () => {
  it('is the home of super admins, who cannot open the workbench without a tenant', async () => {
    mockFetch({
      '/api/v1/auth/refresh': () => jsonResponse(session()),
      '/api/v1/platform/tenants': () => jsonResponse(pageOf([ACME])),
    });
    renderApp('/ops');
    expect(await screen.findByRole('heading', { name: 'Platform Administration' })).toBeTruthy();
    expect(await screen.findByRole('link', { name: 'Acme Inc.' })).toBeTruthy();
    expect(screen.getByRole('combobox', { name: 'Browse tenant' }).textContent).toBe('No tenant');
  });

  it('navigates to Sign-up CAPTCHA settings via the platform navigation bar', async () => {
    mockFetch({
      '/api/v1/auth/refresh': () => jsonResponse(session()),
      '/api/v1/platform/tenants': () => jsonResponse(pageOf([ACME])),
      '/api/v1/platform/captcha': () =>
        jsonResponse({
          provider: 'none',
          site_key: null,
          secret_key_set: false,
          project_id: null,
          recaptcha_mode: 'checkbox',
          min_score: 0.5,
          updated_at: '2026-12-30T00:00:00Z',
        }),
    });
    renderApp('/platform/tenants');
    const captchaLink = await screen.findByRole('link', { name: 'Sign-up CAPTCHA' });
    fireEvent.click(captchaLink);
    expect(await screen.findByLabelText(/captcha provider/i)).toBeTruthy();
  });

  /** Serves `total` tenants page by page and returns the queries of the tenant table so far. */
  function serveTenants(total: () => number) {
    mockFetch({
      '/api/v1/auth/refresh': () => jsonResponse(session()),
      '/api/v1/platform/tenants': (url) => {
        const query = new URL(url, 'http://localhost').searchParams;
        const [limit, offset] = [Number(query.get('limit')), Number(query.get('offset'))];
        const count = Math.max(0, Math.min(limit, total() - offset));
        const items = Array.from({ length: count }, (_, index) => ({
          ...ACME,
          id: `t${offset + index + 1}`,
          display_name: `Tenant ${offset + index + 1}`,
        }));
        return jsonResponse(pageOf(items, total(), offset, limit));
      },
    });
    renderApp('/platform/tenants');
    return () =>
      requests
        .filter(({ url }) => url.startsWith('/api/v1/platform/tenants?') && !url.includes('limit=1000'))
        .map(({ url }) => decodeURIComponent(url.split('?')[1]));
  }

  it('pages through tenants', async () => {
    const queries = serveTenants(() => 30);
    expect(await screen.findByText('Showing 1–25 of 30')).toBeTruthy();
    expect(screen.getByText('30 tenants')).toBeTruthy();
    const button = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement;
    expect(button('Previous').disabled).toBe(true);

    fireEvent.click(button('Next'));
    expect(await screen.findByText('Showing 26–30 of 30')).toBeTruthy();
    expect(screen.getByRole('link', { name: 'Tenant 30' })).toBeTruthy();
    expect(button('Next').disabled).toBe(true);

    fireEvent.click(button('Previous'));
    expect(await screen.findByText('Showing 1–25 of 30')).toBeTruthy();
    expect(queries()).toEqual(['limit=25&offset=0', 'limit=25&offset=25', 'limit=25&offset=0']);
  });

  it('returns to the first page when a filter or sort changes', async () => {
    const queries = serveTenants(() => 60);
    fireEvent.click(await screen.findByRole('button', { name: 'Next' }));
    await screen.findByText('Showing 26–50 of 60');

    fireEvent.click(screen.getByTestId('data-table-header-display_name'));
    fireEvent.click(screen.getByRole('button', { name: 'Sort descending' }));
    await waitFor(() => expect(queries().at(-1)).toBe('s=-display_name&limit=25&offset=0'));
    await screen.findByText('Showing 1–25 of 60');

    fireEvent.click(screen.getByRole('button', { name: 'Next' }));
    await screen.findByText('Showing 26–50 of 60');
    fireEvent.click(screen.getByTestId('data-table-header-slug'));
    fireEvent.change(screen.getByTestId('data-table-header-slug-filter'), {
      target: { value: 'a&b:50%' },
    });
    await waitFor(() =>
      expect(new URLSearchParams(requests.at(-1)!.url.split('?')[1]).get('q')).toBe(
        'slug:like:a&b:50%',
      ),
    );
    expect(requests.at(-1)!.url).toContain('offset=0');
  });

  it('steps back when the page no longer exists', async () => {
    let total = 26;
    const queries = serveTenants(() => total);
    const next = await screen.findByRole('button', { name: 'Next' });
    total = 25;
    fireEvent.click(next);
    expect(await screen.findByText('Showing 1–25 of 25')).toBeTruthy();
    expect(queries().slice(-2)).toEqual(['limit=25&offset=25', 'limit=25&offset=0']);
  });

  it('lets the tenant switcher offer every tenant', async () => {
    serveTenants(() => 30);
    await screen.findByText('Showing 1–25 of 30');
    expect(requests.map(({ url }) => url)).toContain(
      '/api/v1/platform/tenants?limit=1000&offset=0',
    );
  });

  it('redirects tenant users away', async () => {
    mockFetch({
      '/api/v1/auth/refresh': () =>
        jsonResponse({ ...REQUESTER_SESSION, impersonated_by: null }),
      '/api/v1/portal/tickets': () => jsonResponse(pageOf([])),
    });
    renderApp('/platform/tenants');
    expect(await screen.findByRole('heading', { name: 'Requester Portal' })).toBeTruthy();
    expect(screen.queryByText(/acting as/i)).toBeNull();
  });

  it('creates a tenant with its first admin', async () => {
    mockFetch({
      '/api/v1/auth/refresh': () => jsonResponse(session()),
      '/api/v1/platform/tenants': () => jsonResponse(pageOf([ACME])),
    });
    renderApp('/platform/tenants');
    fireEvent.click(await screen.findByRole('button', { name: 'New Tenant' }));
    const form = screen.getByRole('form', { name: 'New tenant' });
    const draft = {
      display_name: 'Globex',
      slug: 'globex',
      admin_display_name: 'Hank',
      admin_email: 'hank@globex.test',
      admin_password: 'GlobexPass123!',
    };
    for (const [label, value] of [
      ['Display name', draft.display_name],
      ['Tenant name', draft.slug],
      ['First admin’s name', draft.admin_display_name],
      ['First admin’s email', draft.admin_email],
      ['Initial password', draft.admin_password],
    ]) {
      fireEvent.change(within(form).getByLabelText(label), { target: { value } });
    }
    fireEvent.submit(form);
    await waitFor(() =>
      expect(requests).toContainEqual({
        url: '/api/v1/platform/tenants',
        method: 'POST',
        body: draft,
      }),
    );
    await waitFor(() => expect(screen.queryByRole('form', { name: 'New tenant' })).toBeNull());
  });

  it('impersonates a user, shows whom, and returns to the platform', async () => {
    mockFetch({
      '/api/v1/auth/refresh': () => jsonResponse(session()),
      '/api/v1/platform/tenants': () => jsonResponse(pageOf([ACME])),
      '/api/v1/platform/tenants/tenant-acme': () => jsonResponse(ACME),
      '/api/v1/platform/tenants/tenant-acme/users': () =>
        jsonResponse(
          pageOf([
          {
            id: 'bob',
            display_name: 'Bob',
            email: 'bob@acme.test',
            role: 'requester',
            is_active: true,
          },
        ]),
        ),
      '/api/v1/auth/impersonate': () => jsonResponse(REQUESTER_SESSION),
      '/api/v1/auth/impersonate/stop': () => jsonResponse(session()),
      '/api/v1/portal/tickets': () => jsonResponse(pageOf([])),
    });
    renderApp('/platform/tenants/tenant-acme');
    const button = await screen.findByRole('button', { name: 'Impersonate Bob' });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(button);

    expect(await screen.findByRole('heading', { name: 'Requester Portal' })).toBeTruthy();
    expect(screen.getByText(/Acting as Bob \(bob@acme\.test\) in Acme Inc\./)).toBeTruthy();
    expect(getAccessToken()).toBe('requester-token');

    fireEvent.click(screen.getByRole('button', { name: 'Stop impersonating' }));
    expect(await screen.findByRole('heading', { name: 'Platform Administration' })).toBeTruthy();
    expect(getAccessToken()).toBe('root-token');
  });

  it('warns before discarding unsent changes when the impersonation is stopped', async () => {
    const operator = session({
      access_token: 'operator-token',
      user: { ...REQUESTER_SESSION.user, role: 'operator' },
      tenant: ACME,
      impersonated_by: { id: 'root', display_name: 'Root' },
    });
    const stats = vi
      .spyOn(getOpsDatabase(getAuthSessionIdentityKey(operator as never)), 'getUploadQueueStats')
      .mockResolvedValue({ count: 2 } as never);
    mockFetch({
      '/api/v1/auth/refresh': () => jsonResponse(operator),
      '/api/v1/auth/impersonate/stop': () => jsonResponse(session()),
      '/api/v1/platform/tenants': () => jsonResponse(pageOf([ACME])),
    });
    const stopped = () => requests.some((r) => r.url.endsWith('/impersonate/stop'));
    renderApp('/ops');

    fireEvent.click(await screen.findByRole('button', { name: 'Stop impersonating' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Cancel' }));
    expect(stopped()).toBe(false);

    // Not knowing whether there are any is no reason to drop them silently.
    stats.mockRejectedValue(new Error('database closed'));
    fireEvent.click(screen.getByRole('button', { name: 'Stop impersonating' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Discard and leave' }));
    expect(await screen.findByRole('heading', { name: 'Platform Administration' })).toBeTruthy();
    expect(stopped()).toBe(true);
  });

  it('warns before discarding unsent changes when the user signs out', async () => {
    const operatorSession = session({
      user: { ...REQUESTER_SESSION.user, role: 'operator' },
      tenant: ACME,
    });
    const stats = vi
      .spyOn(
        getOpsDatabase(getAuthSessionIdentityKey(operatorSession as never)),
        'getUploadQueueStats',
      )
      .mockResolvedValue({ count: 1 } as never);
    mockFetch({
      '/api/v1/auth/refresh': () => jsonResponse(operatorSession),
      '/api/v1/auth/logout': () => new Response(null, { status: 204 }),
    });
    const signedOut = () => requests.some((r) => r.url.endsWith('/logout'));
    const signOut = async () => {
      fireEvent.keyDown(await screen.findByTestId('user-menu-button'), { key: 'Enter' });
      fireEvent.click(await screen.findByRole('menuitem', { name: /sign out/i }));
    };
    renderApp('/ops');

    await signOut();
    fireEvent.click(await screen.findByRole('button', { name: 'Cancel' }));
    expect(signedOut()).toBe(false);

    await signOut();
    fireEvent.click(await screen.findByRole('button', { name: 'Discard and leave' }));
    await waitFor(() => expect(signedOut()).toBe(true));
    expect(stats).toHaveBeenCalledTimes(2);
  });

  it('reopens the selected tenant, and clears its local data on the way back', async () => {
    const browsingSession = session({ tenant: ACME });
    const clear = vi
      .spyOn(
        getOpsDatabase(getAuthSessionIdentityKey(browsingSession as never)),
        'disconnectAndClear',
      )
      .mockResolvedValue(undefined);
    mockFetch({
      '/api/v1/auth/refresh': () => jsonResponse(browsingSession),
      '/api/v1/platform/tenants': () => jsonResponse(pageOf([ACME])),
    });
    renderApp('/platform/tenants');
    fireEvent.click(await screen.findByRole('link', { name: 'Open workbench' }));
    expect(await screen.findByRole('heading', { name: 'Operator Workbench' })).toBeTruthy();

    clear.mockClear();
    cleanup();
    await waitFor(() => expect(clear).toHaveBeenCalled());
  });

  it('displays MFA status in TenantsView and filters by require_mfa', async () => {
    const globex = {
      ...ACME,
      id: 'tenant-globex',
      slug: 'globex',
      display_name: 'Globex Corp.',
      require_mfa: true,
    };
    mockFetch({
      '/api/v1/auth/refresh': () => jsonResponse(session()),
      '/api/v1/platform/tenants': () => jsonResponse(pageOf([ACME, globex])),
    });
    renderApp('/platform/tenants');

    const acmeRow = (await screen.findByRole('link', { name: 'Acme Inc.' })).closest('tr')!;
    const globexRow = screen.getByRole('link', { name: 'Globex Corp.' }).closest('tr')!;
    expect(within(acmeRow).getByText('Optional')).toBeTruthy();
    expect(within(globexRow).getByText('Required')).toBeTruthy();

    fireEvent.click(screen.getByTestId('data-table-header-require_mfa'));
    selectRadixOption('Filter MFA', 'Required');
    await waitFor(() =>
      expect(requests.at(-1)?.url).toContain('q=require_mfa%3Aeq%3Atrue'),
    );
  });

  it('toggles Require multi-factor authentication on TenantDetailView via PATCH', async () => {
    let requireMfa = false;
    mockFetch({
      '/api/v1/auth/refresh': () => jsonResponse(session()),
      '/api/v1/platform/tenants': () => jsonResponse(pageOf([{ ...ACME, require_mfa: requireMfa }])),
      '/api/v1/platform/tenants/tenant-acme': () => {
        const last = requests.at(-1);
        if (last?.method === 'PATCH' && typeof last.body === 'object' && last.body !== null) {
          requireMfa = Boolean((last.body as { require_mfa?: boolean }).require_mfa);
        }
        return jsonResponse({ ...ACME, require_mfa: requireMfa });
      },
      '/api/v1/platform/tenants/tenant-acme/users': () => jsonResponse(pageOf([])),
    });
    renderApp('/platform/tenants/tenant-acme');

    const mfaSwitch = await screen.findByRole('switch', {
      name: /require multi-factor authentication/i,
    });
    expect(mfaSwitch.getAttribute('aria-checked')).toBe('false');

    fireEvent.click(mfaSwitch);
    await waitFor(() =>
      expect(requests).toContainEqual({
        url: '/api/v1/platform/tenants/tenant-acme',
        method: 'PATCH',
        body: { require_mfa: true },
      }),
    );
    await waitFor(() => expect(mfaSwitch.getAttribute('aria-checked')).toBe('true'));
  });
});

describe('refreshSession', () => {
  it('counts as a session change when another tab switched the user or tenant', async () => {
    let next = session({ tenant: ACME });
    mockFetch({ '/api/v1/auth/refresh': () => jsonResponse(next) });
    await refreshSession();
    const epoch = getSessionEpoch();
    await refreshSession();
    expect(getSessionEpoch()).toBe(epoch);

    next = session({ tenant: { ...ACME, id: 'tenant-globex' } });
    await refreshSession();
    expect(getSessionEpoch()).toBe(epoch + 1);

    // Work started as the previous user must not get the new user's token.
    const expired = `x.${btoa(JSON.stringify({ exp: 1 }))}.x`;
    next = session({ access_token: expired });
    await refreshSession();
    next = REQUESTER_SESSION;
    await expect(ensureFreshToken()).rejects.toThrow('Session changed');
  });
});

describe('changeSession', () => {
  it('never runs together with a refresh, whose cookie it would invalidate', async () => {
    let finishRefresh: (response: Response) => void = () => undefined;
    const order: string[] = [];
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      order.push(String(input));
      return String(input).endsWith('/refresh')
        ? new Promise<Response>((resolve) => {
            finishRefresh = resolve;
          })
        : jsonResponse(session({ tenant: ACME }));
    }) as typeof fetch;

    const refresh = refreshSession();
    const change = changeSession('/api/v1/auth/tenant', { tenant_id: ACME.id });
    await Promise.resolve();
    expect(order).toEqual(['/api/v1/auth/refresh']);
    finishRefresh(jsonResponse(session()));
    await refresh;
    await change;
    expect(order).toEqual(['/api/v1/auth/refresh', '/api/v1/auth/tenant']);
    expect(getCurrentTenant()?.slug).toBe('acme');
  });

  it('keeps the current session when the server rejects the change', async () => {
    mockFetch({
      '/api/v1/auth/refresh': () => jsonResponse(session()),
      '/api/v1/auth/tenant': () => jsonResponse({ code: 'not_found', message: 'Not found' }, 404),
    });
    await refreshSession();
    await expect(changeSession('/api/v1/auth/tenant', { tenant_id: 'x' })).rejects.toThrow();
    expect(getAccessToken()).toBe('root-token');
  });
});

describe('read-only workbench', () => {
  it('hides every control that changes data', () => {
    const group = {
      id: 'g1',
      name: 'Network',
      slug: 'network',
      description: '',
      is_active: true,
      member_ids: ['u1'],
    } as unknown as UserGroupRecord;
    const operators = [
      { id: 'u1', display_name: 'Alice' },
      { id: 'u2', display_name: 'Carol' },
    ] as unknown as UserRecord[];
    const view = (
      <UserGroupsView
        groups={[group]}
        operators={operators}
        usersById={new Map(operators.map((user) => [user.id, user]))}
        onBackToActive={vi.fn()}
      />
    );
    const { rerender } = render(view);
    expect(screen.getAllByRole('button').length).toBeGreaterThan(1);

    rerender(<ReadOnlyProvider value={true}>{view}</ReadOnlyProvider>);
    expect(screen.getByText('Alice')).toBeTruthy();
    expect(screen.getAllByRole('button').map((button) => button.textContent)).toEqual([
      'Back to Tickets',
    ]);
    expect(screen.queryByRole('combobox')).toBeNull();
    expect(screen.queryByRole('form')).toBeNull();
  });
});
