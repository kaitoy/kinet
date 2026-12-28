import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { jsonResponse } from '@/test-utils/apiResponse';
import App from '../../App';
import { clearAuthSession } from '../../shared/api';

describe('Email verification page', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    clearAuthSession();
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
  });

  function open(path: string, routes: Record<string, () => Response>) {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, _init?: RequestInit) => {
      const route = routes[String(input).replace('/api/v1/auth/', '')];
      return route ? route() : jsonResponse({ code: 'unauthorized', message: 'No' }, 401);
    });
    globalThis.fetch = fetchMock as typeof fetch;
    render(
      <MemoryRouter initialEntries={[path]}>
        <App />
      </MemoryRouter>,
    );
    return (route: string) =>
      fetchMock.mock.calls
        .filter(([input]) => String(input) === `/api/v1/auth/${route}`)
        .map(([, init]) => JSON.parse(String(init?.body)) as unknown);
  }

  it('verifies token only after the user clicks the confirmation button', async () => {
    const sent = open('/verify-email?token=verify-tok-123', {
      'verify-email': () =>
        jsonResponse({ email_verified: true, email_verified_at: '2026-12-28T05:00:00Z' }),
    });

    const button = await screen.findByRole('button', { name: 'Verify email address' });
    // Opening the link alone must not consume the token.
    expect(sent('verify-email')).toEqual([]);

    fireEvent.click(button);
    await screen.findByRole('heading', { name: 'Email address verified' });
    expect(sent('verify-email')).toEqual([{ token: 'verify-tok-123' }]);
    expect(screen.getByRole('link', { name: 'Sign in' }).getAttribute('href')).toBe('/login');
  });

  it('shows server validation error for invalid or expired tokens', async () => {
    open('/verify-email?token=expired-tok', {
      'verify-email': () =>
        jsonResponse(
          {
            code: 'validation_error',
            message: 'this verification link is invalid, already used, or expired',
          },
          400,
        ),
    });

    const button = await screen.findByRole('button', { name: 'Verify email address' });
    fireEvent.click(button);

    await waitFor(() => {
      expect(screen.getByRole('alert').textContent).toContain(
        'this verification link is invalid, already used, or expired',
      );
    });
  });

  it('shows incomplete link notice when token is absent', async () => {
    open('/verify-email', {});
    await screen.findByText(/verification link is incomplete/i);
    expect(screen.queryByRole('button', { name: 'Verify email address' })).toBeNull();
  });
});
