import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import App from '../../App';
import { clearAuthSession, getAccessToken } from '../../shared/api';
import { jsonResponse } from '@/test-utils/apiResponse';

function session(email: string, slug: string, tenantUrl: string | null = null) {
  return {
    access_token: `token-${slug}`,
    token_type: 'Bearer',
    expires_in: 900,
    user: { id: `user-${slug}`, display_name: 'Ann', email, role: 'admin' },
    tenant: { id: `tenant-${slug}`, slug, display_name: slug },
    tenant_url: tenantUrl,
  };
}

describe('Self-service sign-up', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    clearAuthSession();
    window.localStorage.clear();
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
  });

  /** Serves `routes` by path and opens the app at `path`; anything else is a 401. */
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

  const offered = { 'login-options': () => jsonResponse({ tenant: null, signup: true }) };

  async function submitForm() {
    fireEvent.change(await screen.findByLabelText('Organization name'), {
      target: { value: 'Acme' },
    });
    fireEvent.change(screen.getByLabelText('Your name'), { target: { value: 'Ann' } });
    fireEvent.change(screen.getByLabelText('Email'), { target: { value: 'ann@example.com' } });
    await waitFor(() =>
      expect((screen.getByRole('button', { name: 'Sign Up' }) as HTMLButtonElement).disabled).toBe(
        false,
      ),
    );
    fireEvent.click(screen.getByRole('button', { name: 'Sign Up' }));
  }

  it('is reached from the sign-in page and asks to check the inbox', async () => {
    const sent = open('/login', { ...offered, signup: () => jsonResponse(null, 204) });
    fireEvent.click(await screen.findByRole('link', { name: 'Create an account' }));
    await submitForm();
    await screen.findByRole('heading', { name: 'Check your email' });
    expect(screen.getByText('ann@example.com')).toBeTruthy();
    expect(sent('signup')).toEqual([
      {
        organization_name: 'Acme',
        display_name: 'Ann',
        email: 'ann@example.com',
      },
    ]);
  });

  it('is hidden where the server does not offer it', async () => {
    open('/signup', { 'login-options': () => jsonResponse({ tenant: null, signup: false }) });
    await screen.findByRole('heading', { name: 'Sign in' });
    expect(screen.queryByRole('link', { name: 'Create an account' })).toBeNull();
  });

  it('keeps the form when the address was mailed a moment ago', async () => {
    open('/signup', {
      ...offered,
      signup: () =>
        jsonResponse({ code: 'too_many_requests', message: 'try again in a minute' }, 429),
    });
    await submitForm();
    expect((await screen.findByRole('alert')).textContent).toMatch(/try again in a minute/);
    expect((screen.getByLabelText('Organization name') as HTMLInputElement).value).toBe('Acme');
  });

  it('explains a refusal, for which the server has no message', async () => {
    open('/signup', {
      ...offered,
      signup: () => jsonResponse({ code: 'forbidden', message: 'Forbidden' }, 403),
    });
    await submitForm();
    expect((await screen.findByRole('alert')).textContent).toBe(
      'Sign-up is not available right now.',
    );
  });

  it('completes with the chosen password, shows the tenant address, and links to the tenant subdomain', async () => {
    const sent = open('/signup/verify#the-token', {
      'signup/complete': () =>
        jsonResponse(
          session('ann@example.com', 'acme-3fa9c1', 'https://acme-3fa9c1.kinet.example.com'),
        ),
    });
    const button = await screen.findByRole('button', { name: 'Complete sign-up' });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    expect(sent('signup/complete')).toEqual([]);
    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'long-enough' } });
    fireEvent.click(button);
    await screen.findByText('acme-3fa9c1');
    expect(screen.getByText('https://acme-3fa9c1.kinet.example.com')).toBeTruthy();
    expect(sent('signup/complete')).toEqual([
      { token: 'the-token', password: 'long-enough' },
    ]);
    expect(getAccessToken()).toBe('token-acme-3fa9c1');
    expect(window.localStorage.getItem('kinet.lastTenant')).toBe('acme-3fa9c1');
    expect(screen.getByRole('link', { name: 'Sign in' }).getAttribute('href')).toBe(
      'https://acme-3fa9c1.kinet.example.com',
    );
  });

  it('falls back to opening the workspace when the tenant has no address of its own', async () => {
    open('/signup/verify#the-token', {
      'signup/complete': () => jsonResponse(session('ann@example.com', 'acme-3fa9c1', null)),
    });
    const button = await screen.findByRole('button', { name: 'Complete sign-up' });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'long-enough' } });
    fireEvent.click(button);
    await screen.findByText('acme-3fa9c1');
    expect(screen.queryByText('Tenant address')).toBeNull();
    expect(screen.getByRole('link', { name: 'Open workspace' }).getAttribute('href')).toBe('/ops');
  });

  it('warns a signed-in user, and a bad link leaves their session alone', async () => {
    open('/signup/verify#used', {
      ...offered,
      refresh: () => jsonResponse(session('bob@example.com', 'beta')),
      'signup/complete': () =>
        jsonResponse({ code: 'validation_error', message: 'already used, or expired' }, 400),
    });
    await screen.findByText('bob@example.com');
    const button = screen.getByRole('button', { name: 'Complete sign-up' });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'long-enough' } });
    fireEvent.click(button);
    expect((await screen.findByRole('alert')).textContent).toMatch(/already used, or expired/);
    expect(getAccessToken()).toBe('token-beta');
    fireEvent.click(screen.getByRole('link', { name: 'Start over' }));
    await screen.findByRole('heading', { name: 'Create an account' });
  });

  it('cannot complete a link without its token', async () => {
    open('/signup/verify', {});
    await screen.findByText(/link is incomplete/);
    expect(screen.queryByRole('button', { name: 'Complete sign-up' })).toBeNull();
  });
});
