import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter, useLocation } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import App, { resolveSafePostLoginRoute } from '../App';
import { clearAuthSession } from '../shared/api';
import { jsonResponse } from '@/test-utils/apiResponse';

function LocationProbe() {
  const location = useLocation();
  return (
    <span data-testid="current-location">
      {`${location.pathname}${location.search}${location.hash}`}
    </span>
  );
}

describe('resolveSafePostLoginRoute', () => {
  it('returns every role to the consent page with its query, but to nothing below it', () => {
    const from = { pathname: '/oauth/authorize', search: '?client_id=x&state=a%2Fb', hash: '' };
    for (const role of ['operator', 'requester', 'super_admin'] as const) {
      expect(resolveSafePostLoginRoute(from, role)).toBe(
        '/oauth/authorize?client_id=x&state=a%2Fb',
      );
    }
    expect(resolveSafePostLoginRoute({ ...from, pathname: '/oauth/token' }, 'operator')).toBe('/ops');
    expect(resolveSafePostLoginRoute({ ...from, pathname: '/oauth/authorize/x' }, 'operator')).toBe(
      '/ops',
    );
  });

  it('allows same-workspace deep links with search and hash', () => {
    expect(
      resolveSafePostLoginRoute(
        { pathname: '/portal/tickets/abc', search: '?tab=1', hash: '#reply' },
        'requester',
      ),
    ).toBe('/portal/tickets/abc?tab=1#reply');

    expect(
      resolveSafePostLoginRoute(
        { pathname: '/ops/tickets/abc', search: '?view=full', hash: '' },
        'operator',
      ),
    ).toBe('/ops/tickets/abc?view=full');

    expect(
      resolveSafePostLoginRoute({ pathname: '/ops', search: '', hash: '' }, 'admin'),
    ).toBe('/ops');
  });

  it('rejects cross-role, external, protocol-relative, prefix-confusion, and malformed targets', () => {
    expect(
      resolveSafePostLoginRoute({ pathname: '/ops/tickets/abc', search: '', hash: '' }, 'requester'),
    ).toBe('/portal');
    expect(
      resolveSafePostLoginRoute(
        { pathname: '//evil.example/portal/tickets/abc', search: '', hash: '' },
        'requester',
      ),
    ).toBe('/portal');
    expect(
      resolveSafePostLoginRoute({ pathname: '/portal-evil', search: '', hash: '' }, 'requester'),
    ).toBe('/portal');
    expect(
      resolveSafePostLoginRoute(
        { pathname: '/portal\\evil', search: '', hash: '' },
        'requester',
      ),
    ).toBe('/portal');
    expect(
      resolveSafePostLoginRoute(
        { pathname: '/portal/tickets/\u0000bad', search: '', hash: '' },
        'requester',
      ),
    ).toBe('/portal');
    expect(
      resolveSafePostLoginRoute({ pathname: '/portal/tickets/abc', search: '', hash: '' }, 'operator'),
    ).toBe('/ops');
    expect(
      resolveSafePostLoginRoute({ pathname: '/ops-evil', search: '', hash: '' }, 'admin'),
    ).toBe('/ops');
    expect(
      resolveSafePostLoginRoute(
        { pathname: '/portal/../ops/tickets/abc', search: '', hash: '' },
        'requester',
      ),
    ).toBe('/portal');
    expect(
      resolveSafePostLoginRoute(
        { pathname: '/portal/%2e%2e/ops/tickets/abc', search: '', hash: '' },
        'requester',
      ),
    ).toBe('/portal');
    expect(
      resolveSafePostLoginRoute(
        { pathname: '/portal/%2E%2E/ops/tickets/abc', search: '', hash: '' },
        'requester',
      ),
    ).toBe('/portal');
    expect(
      resolveSafePostLoginRoute(
        { pathname: '/portal/..%2fops/tickets/abc', search: '', hash: '' },
        'requester',
      ),
    ).toBe('/portal');
    expect(
      resolveSafePostLoginRoute(
        { pathname: '/ops/../..//evil.example', search: '', hash: '' },
        'operator',
      ),
    ).toBe('/ops');
    expect(
      resolveSafePostLoginRoute(
        { pathname: '/portal/./tickets/abc', search: '', hash: '' },
        'requester',
      ),
    ).toBe('/portal');
    expect(
      resolveSafePostLoginRoute(
        { pathname: '/portal/tickets/%E0%A4%A', search: '', hash: '' },
        'requester',
      ),
    ).toBe('/portal');
    expect(resolveSafePostLoginRoute(null, 'requester')).toBe('/portal');
    expect(resolveSafePostLoginRoute('/portal/tickets/abc', 'requester')).toBe('/portal');
    expect(resolveSafePostLoginRoute(['/portal/tickets/abc'], 'requester')).toBe('/portal');
  });
});

describe('PublicLoginRoute post-login deep-link redirect', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    clearAuthSession();
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  async function signInAs(role: 'requester' | 'operator', initialFrom: unknown) {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      if (url === '/api/v1/auth/login') {
        return jsonResponse({
          access_token: `${role}-token`,
          token_type: 'Bearer',
          expires_in: 900,
          attachments: {
            enabled: false,
            max_bytes: 0,
            part_bytes: 0,
            single_upload_max_bytes: 0,
          },
          user: {
            id: `01950000-0000-7000-8000-${role === 'requester' ? '000000000020' : '000000000010'}`,
            display_name: role === 'requester' ? 'Req User' : 'Ops User',
            email: `${role}@kinet.local`,
            role,
            avatar_style: 'emblem',
          },
        });
      }
      if (url.startsWith('/api/v1/portal/tickets?')) {
        return jsonResponse({ items: [], total: 0, limit: 25, offset: 0 });
      }
      if (url === '/api/v1/portal/schema') {
        return jsonResponse({ fields: [] });
      }
      if (url.startsWith('/api/v1/notifications')) {
        return jsonResponse({ items: [], total: 0, unread_count: 0, limit: 50, offset: 0 });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={[{ pathname: '/login', state: { from: initialFrom } }]}>
        <LocationProbe />
        <App />
      </MemoryRouter>,
    );

    fireEvent.change(await screen.findByLabelText(/email/i), {
      target: { value: `${role}@kinet.local` },
    });
    fireEvent.change(screen.getByLabelText(/^password$/i), {
      target: { value: 'correct-horse-battery' },
    });
    fireEvent.click(screen.getByRole('button', { name: /^sign in$/i }));
  }

  it('redirects a requester signing in with a valid portal deep link to that path and search', async () => {
    await signInAs('requester', { pathname: '/portal/tickets/abc', search: '?tab=1', hash: '' });

    await waitFor(() => {
      expect(screen.getByTestId('current-location').textContent).toBe('/portal/tickets/abc?tab=1');
    });
  });

  it('redirects a requester with cross-role or external from state safely to /portal', async () => {
    for (const badFrom of [
      { pathname: '/ops/tickets/abc', search: '', hash: '' },
      { pathname: '//evil.example/portal/tickets/abc', search: '', hash: '' },
      { pathname: '/portal-evil', search: '', hash: '' },
    ]) {
      await signInAs('requester', badFrom);
      await waitFor(() => {
        expect(screen.getByTestId('current-location').textContent).toBe('/portal');
      });
      cleanup();
      clearAuthSession();
    }
  });

  it('redirects an operator signing in with /ops/tickets/abc to that deep link', async () => {
    await signInAs('operator', { pathname: '/ops/tickets/abc', search: '', hash: '' });

    await waitFor(() => {
      expect(screen.getByTestId('current-location').textContent).toBe('/ops/tickets/abc');
    });
  });

  it('redirects an operator signing in with /portal/tickets/abc safely to /ops', async () => {
    await signInAs('operator', { pathname: '/portal/tickets/abc', search: '', hash: '' });

    await waitFor(() => {
      expect(screen.getByTestId('current-location').textContent).toBe('/ops');
    });
  });
});
