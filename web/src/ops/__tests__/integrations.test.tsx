import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { jsonResponse, pageOf } from '@/test-utils/apiResponse';
import { selectRadixOption } from '@/test-utils/radix';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import { DEFAULT_TICKET_SCHEMA } from '../../shared/ticketSchema';
import { AlertIntegrations } from '../components/AlertIntegrations';
import { IntegrationsView } from '../components/IntegrationsView';
import { TicketAlert } from '../components/TicketAlert';
import { ReadOnlyProvider } from '../readOnly';

const KEY = {
  id: 'key-1',
  name: 'deploy bot',
  key_prefix: 'kinet_AbCdEf',
  service_user_id: 'service-1',
  scopes: ['tickets:read'],
  expires_at: null as string | null,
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
      return jsonResponse(pageOf<unknown>(items));
    }) as typeof fetch;
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('creates a key and shows its secret once', async () => {
    render(<IntegrationsView schema={DEFAULT_TICKET_SCHEMA} />);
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
    render(<IntegrationsView schema={DEFAULT_TICKET_SCHEMA} />);
    fireEvent.click(await screen.findByRole('button', { name: 'Rotate deploy bot' }));
    fireEvent.click(screen.getByRole('button', { name: 'Rotate Key' }));
    await screen.findByText('kinet_AbCdEf-the-secret');
    expect(calls).toEqual([{ method: 'POST', url: '/api/v1/api-keys/key-1/rotate', body: {} }]);
  });

  it('asks for a new expiry when the rotated key has expired', async () => {
    keys = [{ ...KEY, expires_at: '2020-01-01T00:00:00Z' }];
    render(<IntegrationsView schema={DEFAULT_TICKET_SCHEMA} />);
    fireEvent.click(await screen.findByRole('button', { name: 'Rotate deploy bot' }));
    const dialog = screen.getByRole('dialog');
    const rotate = within(dialog).getByRole('button', { name: 'Rotate Key' });
    const date = within(dialog).getByLabelText('Expires after') as HTMLInputElement;
    expect(date.required).toBe(true);
    fireEvent.click(rotate);
    expect(calls).toEqual([]);

    fireEvent.click(within(dialog).getByRole('checkbox', { name: 'Never expires' }));
    expect(date.disabled).toBe(true);
    fireEvent.click(rotate);
    await screen.findByText('kinet_AbCdEf-the-secret');
    expect(calls.map((call) => call.body)).toEqual([{ expires_at: null }]);
  });

  it('revokes a key only after confirmation', async () => {
    render(<IntegrationsView schema={DEFAULT_TICKET_SCHEMA} />);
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
        <IntegrationsView schema={DEFAULT_TICKET_SCHEMA} />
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

const INTEGRATION = {
  id: 'integration-1',
  name: 'prod alerts',
  api_key_id: 'key-2',
  key_prefix: 'kinet_XyZ',
  expires_at: null,
  revoked_at: null,
  source: 'alertmanager',
  severity_map: { critical: { priority: 'urgent', severity: 'sev1' } },
  on_resolve: 'comment',
  resolve_status: null,
  created_at: '2027-01-01T00:00:00Z',
  updated_at: '2027-01-01T00:00:00Z',
};

const LOG = {
  id: 'log-1',
  integration_id: INTEGRATION.id,
  integration_name: INTEGRATION.name,
  fingerprint: 'c0ffee',
  outcome: 'failed',
  ticket_id: null,
  ticket_key: null,
  error: 'the alert has no title',
  created_at: '2027-01-01T00:00:00Z',
};

describe('AlertIntegrations', () => {
  const originalFetch = globalThis.fetch;
  const calls: { method: string; url: string; body?: unknown }[] = [];
  const queries: string[] = [];

  beforeEach(() => {
    clearAuthSession();
    setAccessToken('admin-token');
    calls.length = 0;
    queries.length = 0;
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      if (method === 'GET') {
        queries.push(decodeURIComponent(url));
        const items = url.includes('/logs') ? [LOG] : [INTEGRATION];
        return jsonResponse({ items, total: 1, limit: 25, offset: 0 });
      }
      calls.push({ method, url, body: JSON.parse(String(init?.body)) as unknown });
      return method === 'POST'
        ? jsonResponse({ integration: INTEGRATION, secret: 'kinet_XyZ-the-secret' }, 201)
        : jsonResponse(INTEGRATION);
    }) as typeof fetch;
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('creates an integration and shows where to send alerts with which key', async () => {
    render(<AlertIntegrations schema={DEFAULT_TICKET_SCHEMA} />);
    const form = screen.getByRole('form', { name: 'New alert integration' });
    fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'grafana' } });
    selectRadixOption('Monitoring tool', 'Grafana', form);
    fireEvent.click(within(form).getByRole('button', { name: 'Create' }));

    const dialog = await screen.findByRole('dialog');
    expect(dialog.textContent).toContain('/api/v1/integrations/alerts');
    expect(dialog.textContent).toContain('kinet_XyZ-the-secret');
    expect(calls[0]).toEqual({
      method: 'POST',
      url: '/api/v1/alert-integrations',
      body: { name: 'grafana', source: 'grafana', expires_at: null },
    });
  });

  it('configures severities and what happens when an alert is resolved', async () => {
    render(<AlertIntegrations schema={DEFAULT_TICKET_SCHEMA} />);
    fireEvent.click(await screen.findByRole('button', { name: 'Edit prod alerts' }));
    const form = screen.getByRole('form', { name: 'Edit prod alerts' });
    const submit = within(form).getByRole('button', { name: 'Save' }) as HTMLButtonElement;
    selectRadixOption('When an alert is resolved', 'Change the status', form);
    expect(submit.disabled).toBe(true);
    selectRadixOption('New status', 'Resolved', form);
    fireEvent.click(within(form).getByRole('button', { name: 'Add Severity' }));
    const row = within(form).getByRole('group', { name: 'Severity new' });
    fireEvent.change(within(row).getByLabelText('Reported severity'), {
      target: { value: 'page' },
    });
    selectRadixOption('Priority', 'High', row);
    fireEvent.click(submit);

    await waitFor(() =>
      expect(calls).toEqual([
        {
          method: 'PATCH',
          url: '/api/v1/alert-integrations/integration-1',
          body: {
            on_resolve: 'transition',
            resolve_status: 'resolved',
            severity_map: {
              critical: { priority: 'urgent', severity: 'sev1' },
              page: { priority: 'high', severity: null },
            },
          },
        },
      ]),
    );
  });

  it('shows why alerts failed and filters them through the API', async () => {
    render(<AlertIntegrations schema={DEFAULT_TICKET_SCHEMA} />);
    await screen.findByText('the alert has no title');
    selectRadixOption('Result', 'Failed');
    await waitFor(() =>
      expect(queries.some((url) => url.includes('/logs?q=outcome:eq:failed'))).toBe(true),
    );
  });
});

const ALERT = {
  integration_name: 'prod alerts',
  source: 'alertmanager',
  fingerprint: 'c0ffee',
  url: 'http://prometheus/graph',
  severity: 'critical',
  occurrence_count: 3,
  last_fired_at: '2027-01-01T00:00:00Z',
  resolved_at: null,
};

describe('TicketAlert', () => {
  const originalFetch = globalThis.fetch;

  afterEach(() => {
    cleanup();
    globalThis.fetch = originalFetch;
  });

  it('shows the alert of a ticket, and nothing for tickets without one', async () => {
    const respond = (data: unknown) => {
      globalThis.fetch = vi.fn(async () => jsonResponse(data)) as typeof fetch;
    };
    respond(ALERT);
    const { rerender } = render(<TicketAlert ticketId="t-1" revision="1/0" />);
    const alert = await screen.findByRole('region', { name: 'Alert' });
    expect(alert.textContent).toContain('prod alerts (Prometheus Alertmanager)');
    expect(alert.textContent).toContain('c0ffee');
    const link = within(alert).getByRole('link', { name: 'Open alert' });
    expect(link.getAttribute('href')).toBe('http://prometheus/graph');
    expect(alert.textContent).toContain('Not yet');

    // The alert is resolved, which adds a comment to the ticket.
    respond({ ...ALERT, resolved_at: '2027-01-01T01:00:00Z' });
    rerender(<TicketAlert ticketId="t-1" revision="1/1" />);
    await waitFor(() => expect(alert.textContent).not.toContain('Not yet'));
    cleanup();

    respond(null);
    const { container } = render(<TicketAlert ticketId="t-2" revision="1/0" />);
    await waitFor(() => expect(globalThis.fetch).toHaveBeenCalled());
    expect(container.innerHTML).toBe('');
  });
});
