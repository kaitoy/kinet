import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { jsonResponse } from '@/test-utils/apiResponse';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import { IntegrationsView } from '../components/IntegrationsView';
import { ReadOnlyProvider } from '../readOnly';

const KEY = {
  id: 'key-1',
  name: 'deploy bot',
  key_prefix: 'kinet_AbCdEf',
  service_user_id: 'service-1',
  scopes: ['tickets:read'],
  expires_at: null,
  last_used_at: null,
  revoked_at: null as string | null,
  created_by: 'admin-1',
  created_by_name: 'Ada Admin',
  created_at: '2027-01-01T00:00:00Z',
};

describe('IntegrationsView', () => {
  const originalFetch = globalThis.fetch;
  const calls: { method: string; url: string; body?: unknown }[] = [];
  let keys: (typeof KEY)[] = [];

  beforeEach(() => {
    clearAuthSession();
    setAccessToken('admin-token');
    calls.length = 0;
    keys = [KEY];
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      const body = init?.body ? (JSON.parse(String(init.body)) as unknown) : undefined;
      if (method !== 'GET') {
        calls.push({ method, url, body });
        if (url.endsWith('/revoke')) {
          keys = [{ ...KEY, revoked_at: '2027-01-02T00:00:00Z' }];
          return jsonResponse(keys[0]);
        }
        return jsonResponse({ api_key: KEY, secret: 'kinet_AbCdEf-the-secret' }, 201);
      }
      const items = url.startsWith('/api/v1/api-keys/audit-logs')
        ? [
            {
              id: 'log-1',
              api_key_id: KEY.id,
              api_key_name: KEY.name,
              actor_id: 'admin-1',
              actor_display_name: 'Ada Admin',
              action: 'created',
              diffs: {},
              request_id: null,
              created_at: KEY.created_at,
            },
          ]
        : keys;
      return jsonResponse({ items, total: items.length, limit: 25, offset: 0 });
    }) as typeof fetch;
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('creates a key and shows its secret once', async () => {
    render(<IntegrationsView />);
    const form = await screen.findByRole('form', { name: 'New API key' });
    const create = within(form).getByRole('button', { name: 'Create Key' }) as HTMLButtonElement;
    fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'ci' } });
    // A key needs at least one scope.
    expect(create.disabled).toBe(true);
    fireEvent.click(within(form).getByRole('checkbox', { name: /tickets:write/ }));
    fireEvent.click(create);

    const dialog = await screen.findByRole('dialog');
    expect(dialog.textContent).toContain('kinet_AbCdEf-the-secret');
    expect(calls).toEqual([
      {
        method: 'POST',
        url: '/api/v1/api-keys',
        body: { name: 'ci', scopes: ['tickets:write'], expires_at: null },
      },
    ]);
    fireEvent.click(within(dialog).getByRole('button', { name: 'Done' }));
    await waitFor(() => expect(document.body.textContent).not.toContain('the-secret'));
  });

  it('rotates a key, keeping its expiry unless it is changed', async () => {
    render(<IntegrationsView />);
    fireEvent.click(await screen.findByRole('button', { name: 'Rotate deploy bot' }));
    fireEvent.click(screen.getByRole('button', { name: 'Rotate Key' }));
    await screen.findByText('kinet_AbCdEf-the-secret');
    expect(calls).toEqual([{ method: 'POST', url: '/api/v1/api-keys/key-1/rotate', body: {} }]);
  });

  it('revokes a key only after confirmation', async () => {
    render(<IntegrationsView />);
    fireEvent.click(await screen.findByRole('button', { name: 'Revoke deploy bot' }));
    const confirm = screen.getByRole('alertdialog');
    expect(calls).toEqual([]);
    fireEvent.click(within(confirm).getByRole('button', { name: 'Revoke' }));
    await screen.findByText('Revoked');
    expect(calls[0].url).toBe('/api/v1/api-keys/key-1/revoke');
    expect(screen.queryByRole('button', { name: 'Rotate deploy bot' })).toBeNull();
  });

  it('shows who changed keys, and no controls to a browsing super admin', async () => {
    render(
      <ReadOnlyProvider value>
        <IntegrationsView />
      </ReadOnlyProvider>,
    );
    await screen.findByRole('heading', { name: 'deploy bot' });
    await waitFor(() =>
      expect(screen.getByLabelText('API key history').textContent).toContain(
        'Ada Admin created deploy bot',
      ),
    );
    expect(screen.queryByRole('form', { name: 'New API key' })).toBeNull();
    expect(screen.queryByRole('button', { name: /^Revoke/ })).toBeNull();
  });
});
