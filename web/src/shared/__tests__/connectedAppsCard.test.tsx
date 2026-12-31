import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '@/shared/api';
import { jsonResponse, pageOf } from '@/test-utils/apiResponse';
import { ConnectedAppsCard } from '../ConnectedAppsCard';

const APP = {
  id: '01950000-0000-7000-8000-000000000020',
  client_name: 'Claude Code',
  created_at: '2026-12-30T00:00:00Z',
  last_used_at: '2026-12-31T00:00:00Z',
};

describe('ConnectedAppsCard', () => {
  const originalFetch = globalThis.fetch;
  let apps: (typeof APP)[];
  let deleteStatus: number;

  beforeEach(() => {
    setAccessToken('token');
    apps = [APP];
    deleteStatus = 204;
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      if (init?.method === 'DELETE') {
        expect(String(input)).toBe(`/api/v1/oauth/connections/${APP.id}`);
        if (deleteStatus === 204) {
          apps = [];
        }
        return jsonResponse({ code: 'error', message: 'Try later' }, deleteStatus);
      }
      return jsonResponse(pageOf(apps));
    }) as typeof fetch;
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
  });

  it('lists apps and drops one after disconnecting it', async () => {
    render(<ConnectedAppsCard />);
    await screen.findByText('Claude Code');
    fireEvent.click(screen.getByRole('button', { name: /^Disconnect Claude Code/ }));
    await screen.findByText('No apps are connected.');
  });

  it('keeps the app and says why when disconnecting fails', async () => {
    deleteStatus = 500;
    render(<ConnectedAppsCard />);
    fireEvent.click(await screen.findByRole('button', { name: /^Disconnect Claude Code/ }));
    await screen.findByText('Try later');
    expect(screen.getByText('Claude Code')).toBeTruthy();
  });
});
