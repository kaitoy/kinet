import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import App from '@/App';
import { ReadOnlyProvider } from '@/ops/readOnly';
import { UserGroupsView } from '@/ops/components/UserGroupsView';
import {
  changeSession,
  clearAuthSession,
  getAccessToken,
  getCurrentTenant,
  refreshSession,
} from '@/shared/api';
import type { UserGroupRecord, UserRecord } from '@/shared/types';
import { jsonResponse } from '@/test-utils/apiResponse';

const ACME = {
  id: 'tenant-acme',
  slug: 'acme',
  display_name: 'Acme Inc.',
  is_active: true,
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
function mockFetch(routes: Record<string, () => Response>) {
  const prefixes = Object.keys(routes).sort((a, b) => b.length - a.length);
  globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    requests.push({
      url,
      method: init?.method ?? 'GET',
      body: init?.body ? JSON.parse(String(init.body)) : undefined,
    });
    const prefix = prefixes.find((candidate) => url.startsWith(candidate));
    return prefix ? routes[prefix]() : jsonResponse({ code: 'not_found', message: 'nope' }, 404);
  }) as typeof fetch;
}

function renderApp(path: string) {
  render(
    <MemoryRouter initialEntries={[path]}>
      <App />
    </MemoryRouter>,
  );
}

beforeEach(() => {
  requests = [];
  clearAuthSession();
});

afterEach(() => {
  cleanup();
  clearAuthSession();
  globalThis.fetch = originalFetch;
});

describe('Platform Administration', () => {
  it('is the home of super admins, who cannot open the workbench without a tenant', async () => {
    mockFetch({
      '/api/v1/auth/refresh': () => jsonResponse(session()),
      '/api/v1/platform/tenants': () => jsonResponse([ACME]),
    });
    renderApp('/ops');
    expect(await screen.findByRole('heading', { name: 'Platform Administration' })).toBeTruthy();
    expect(await screen.findByRole('link', { name: 'Acme Inc.' })).toBeTruthy();
    expect(screen.getByRole('combobox', { name: 'Browse tenant' }).textContent).toBe('No tenant');
  });

  it('sorts and filters the tenant list', async () => {
    mockFetch({
      '/api/v1/auth/refresh': () => jsonResponse(session()),
      '/api/v1/platform/tenants': () =>
        jsonResponse([
          { ...ACME, user_count: 9 },
          { ...ACME, id: 'g', slug: 'globex', display_name: 'Globex', user_count: 10 },
          { ...ACME, id: 'i', slug: 'initech', display_name: 'Initech', is_active: false },
        ]),
    });
    renderApp('/platform/tenants');
    await screen.findByRole('link', { name: 'Acme Inc.' });
    const names = () => screen.queryAllByRole('link', { name: /Acme|Globex|Initech/ }).map((el) => el.textContent);

    fireEvent.click(screen.getByTestId('data-table-header-user_count'));
    fireEvent.click(screen.getByRole('button', { name: 'Sort descending' }));
    expect(names()).toEqual(['Globex', 'Acme Inc.', 'Initech']);

    fireEvent.click(screen.getByTestId('data-table-header-is_active'));
    fireEvent.click(screen.getByRole('combobox', { name: 'Filter Status' }));
    fireEvent.click(screen.getByRole('option', { name: 'Active' }));
    expect(names()).toEqual(['Globex', 'Acme Inc.']);
    fireEvent.keyDown(window, { key: 'Escape' });

    fireEvent.click(screen.getByTestId('data-table-header-slug'));
    fireEvent.change(screen.getByTestId('data-table-header-slug-filter'), {
      target: { value: 'ACM' },
    });
    await waitFor(() => expect(names()).toEqual(['Acme Inc.']));
    fireEvent.change(screen.getByTestId('data-table-header-slug-filter'), {
      target: { value: 'nothing' },
    });
    expect(await screen.findByText('No records match the current filters.')).toBeTruthy();
  });

  it('redirects tenant users away', async () => {
    mockFetch({
      '/api/v1/auth/refresh': () =>
        jsonResponse({ ...REQUESTER_SESSION, impersonated_by: null }),
      '/api/v1/portal/tickets': () => jsonResponse({ items: [] }),
    });
    renderApp('/platform/tenants');
    expect(await screen.findByRole('heading', { name: 'Requester Portal' })).toBeTruthy();
    expect(screen.queryByText(/acting as/i)).toBeNull();
  });

  it('creates a tenant with its first admin', async () => {
    mockFetch({
      '/api/v1/auth/refresh': () => jsonResponse(session()),
      '/api/v1/platform/tenants': () => jsonResponse([ACME]),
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
      '/api/v1/platform/tenants': () => jsonResponse([ACME]),
      '/api/v1/platform/tenants/tenant-acme': () => jsonResponse(ACME),
      '/api/v1/platform/tenants/tenant-acme/users': () =>
        jsonResponse([
          {
            id: 'bob',
            display_name: 'Bob',
            email: 'bob@acme.test',
            role: 'requester',
            is_active: true,
          },
        ]),
      '/api/v1/auth/impersonate': () => jsonResponse(REQUESTER_SESSION),
      '/api/v1/auth/impersonate/stop': () => jsonResponse(session()),
      '/api/v1/portal/tickets': () => jsonResponse({ items: [] }),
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
