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
    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'long-enough-pw' } });
    fireEvent.click(button);
    await screen.findByText('acme-3fa9c1');
    expect(screen.getByText('https://acme-3fa9c1.kinet.example.com')).toBeTruthy();
    expect(sent('signup/complete')).toEqual([
      { token: 'the-token', password: 'long-enough-pw' },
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
    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'long-enough-pw' } });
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
    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'long-enough-pw' } });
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

  it('disables signup until visible CAPTCHA is solved, sends captcha_token, and resets on error', async () => {
    const win = window as unknown as Record<string, unknown>;
    let solveCallback: ((token: string) => void) | undefined;
    const resetMock = vi.fn();
    win.turnstile = {
      render: vi.fn((_el: HTMLElement, opts: { callback?: (token: string) => void }) => {
        solveCallback = opts.callback;
        return 'w-1';
      }),
      reset: resetMock,
      remove: vi.fn(),
    };

    let attempt = 0;
    try {
      const sent = open('/signup', {
        'login-options': () =>
          jsonResponse({
            tenant: null,
            signup: true,
            captcha: { provider: 'turnstile', site_key: 'ts-key' },
          }),
        signup: () => {
          attempt += 1;
          if (attempt === 1) {
            return jsonResponse(
              { code: 'unprocessable_entity', message: 'CAPTCHA verification failed' },
              422,
            );
          }
          return jsonResponse(null, 204);
        },
      });

      fireEvent.change(await screen.findByLabelText('Organization name'), {
        target: { value: 'Acme' },
      });
      fireEvent.change(screen.getByLabelText('Your name'), { target: { value: 'Ann' } });
      fireEvent.change(screen.getByLabelText('Email'), { target: { value: 'ann@example.com' } });

      const submitBtn = screen.getByRole('button', { name: 'Sign Up' }) as HTMLButtonElement;
      await waitFor(() => expect(solveCallback).toBeDefined());
      expect(submitBtn.disabled).toBe(true);

      // Solve CAPTCHA -> button enables -> submit -> server returns 422 -> widget resets and button disables.
      solveCallback?.('tok-1');
      await waitFor(() => expect(submitBtn.disabled).toBe(false));
      fireEvent.click(submitBtn);

      expect((await screen.findByRole('alert')).textContent).toMatch(/CAPTCHA verification failed/);
      expect(resetMock).toHaveBeenCalledWith('w-1');
      await waitFor(() => expect(submitBtn.disabled).toBe(true));

      // Re-solve CAPTCHA -> retry succeeds.
      solveCallback?.('tok-2');
      await waitFor(() => expect(submitBtn.disabled).toBe(false));
      fireEvent.click(submitBtn);

      await screen.findByRole('heading', { name: 'Check your email' });
      expect(sent('signup')).toEqual([
        {
          organization_name: 'Acme',
          display_name: 'Ann',
          email: 'ann@example.com',
          captcha_token: 'tok-1',
        },
        {
          organization_name: 'Acme',
          display_name: 'Ann',
          email: 'ann@example.com',
          captcha_token: 'tok-2',
        },
      ]);
    } finally {
      delete win.turnstile;
    }
  });

  it('executes invisible reCAPTCHA Enterprise score mode on submit and recovers from execute errors', async () => {
    const win = window as unknown as Record<string, unknown>;
    const executeMock = vi
      .fn<() => Promise<string>>()
      .mockRejectedValueOnce(new Error('network blocked'))
      .mockResolvedValueOnce('score-token-ok');
    win.grecaptcha = {
      enterprise: {
        ready: (cb: () => void) => cb(),
        render: vi.fn(),
        reset: vi.fn(),
        execute: executeMock,
      },
    };

    try {
      const sent = open('/signup', {
        'login-options': () =>
          jsonResponse({
            tenant: null,
            signup: true,
            captcha: {
              provider: 'recaptcha_enterprise',
              site_key: 'rc-score-key',
              recaptcha_mode: 'score',
            },
          }),
        signup: () => jsonResponse(null, 204),
      });

      fireEvent.change(await screen.findByLabelText('Organization name'), {
        target: { value: 'Acme' },
      });
      fireEvent.change(screen.getByLabelText('Your name'), { target: { value: 'Ann' } });
      fireEvent.change(screen.getByLabelText('Email'), { target: { value: 'ann@example.com' } });

      const submitBtn = screen.getByRole('button', { name: 'Sign Up' }) as HTMLButtonElement;
      await waitFor(() => expect(submitBtn.disabled).toBe(false));

      // First submit: execute() rejects -> preserves detailed error message, button re-enabled, no signup POST.
      fireEvent.click(submitBtn);
      expect((await screen.findByRole('alert')).textContent).toMatch(/network blocked/);
      await waitFor(() => expect(submitBtn.disabled).toBe(false));
      expect(sent('signup')).toEqual([]);

      // Second submit: execute() succeeds -> POST sends fresh token.
      fireEvent.click(submitBtn);
      await screen.findByRole('heading', { name: 'Check your email' });
      expect(sent('signup')).toEqual([
        {
          organization_name: 'Acme',
          display_name: 'Ann',
          email: 'ann@example.com',
          captcha_token: 'score-token-ok',
        },
      ]);
    } finally {
      delete win.grecaptcha;
    }
  });

  it('keeps CAPTCHA load error visible when typing into form fields while submit remains disabled', async () => {
    open('/signup', {
      'login-options': () =>
        jsonResponse({
          tenant: null,
          signup: true,
          captcha: { provider: 'turnstile', site_key: 'ts-key' },
        }),
    });

    const orgInput = await screen.findByLabelText('Organization name');
    const script = await waitFor(() => {
      const el = document.head.querySelector('script');
      expect(el).toBeTruthy();
      return el!;
    });
    script.dispatchEvent(new Event('error'));

    expect((await screen.findByRole('alert')).textContent).toMatch(/CAPTCHA/i);
    expect((screen.getByRole('button', { name: 'Sign Up' }) as HTMLButtonElement).disabled).toBe(
      true,
    );

    // Typing into form inputs must NOT dismiss the persistent CAPTCHA load error.
    fireEvent.change(orgInput, { target: { value: 'Acme' } });
    fireEvent.change(screen.getByLabelText('Your name'), { target: { value: 'Ann' } });
    fireEvent.change(screen.getByLabelText('Email'), { target: { value: 'ann@example.com' } });

    expect(screen.getByRole('alert').textContent).toMatch(/CAPTCHA/i);
    expect((screen.getByRole('button', { name: 'Sign Up' }) as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it('ignores programmatic form submission while login-options are still loading', async () => {
    let resolveOptions!: (resp: Response) => void;
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      if (String(input) === '/api/v1/auth/login-options') {
        return new Promise<Response>((resolve) => {
          resolveOptions = resolve;
        });
      }
      return jsonResponse({ code: 'unauthorized', message: 'No' }, 401);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/signup']}>
        <App />
      </MemoryRouter>,
    );

    const orgInput = await screen.findByLabelText('Organization name');
    fireEvent.change(orgInput, { target: { value: 'Acme' } });
    fireEvent.change(screen.getByLabelText('Your name'), { target: { value: 'Ann' } });
    fireEvent.change(screen.getByLabelText('Email'), { target: { value: 'ann@example.com' } });

    const formEl = orgInput.closest('form');
    expect(formEl).toBeTruthy();
    fireEvent.submit(formEl!);

    expect(
      fetchMock.mock.calls.filter(([input]) => String(input) === '/api/v1/auth/signup'),
    ).toHaveLength(0);

    resolveOptions(jsonResponse({ tenant: null, signup: true }));
  });
});
