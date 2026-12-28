import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import App from '../../App';
import {
  clearAuthSession,
  getAccessToken,
  hasPendingLogout,
  refreshSession,
  setPendingLogout,
} from '../../shared/api';
import { jsonResponse } from '@/test-utils/apiResponse';

describe('AuthContext, LoginPage, and role-based route guards', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    clearAuthSession();
    setPendingLogout(false);
    delete document.documentElement.dataset.workspace;
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    setPendingLogout(false);
    delete document.documentElement.dataset.workspace;
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('redirects unauthenticated visitors from /ops to /login and renders an accessible sign-in form', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/ops']}>
        <App />
      </MemoryRouter>,
    );

    const heading = await screen.findByRole('heading', { name: /sign in/i });
    expect(heading).toBeTruthy();

    const emailInput = screen.getByLabelText(/email/i) as HTMLInputElement;
    const passwordInput = screen.getByLabelText(/^password$/i) as HTMLInputElement;
    expect(emailInput.type).toBe('email');
    expect(emailInput.autocomplete).toBe('username');
    const emailClasses = emailInput.className.split(/\s+/);
    expect(emailClasses).toContain('text-base');
    expect(emailClasses).not.toContain('text-sm');
    expect(passwordInput.type).toBe('password');
    expect(passwordInput.autocomplete).toBe('current-password');
    const passwordClasses = passwordInput.className.split(/\s+/);
    expect(passwordClasses).toContain('text-base');
    expect(passwordClasses).not.toContain('text-sm');

    const main = screen.getByRole('main');
    expect(main.getAttribute('data-workspace')).toBe('portal');
    expect(document.documentElement.dataset.workspace).toBe('portal');
    expect(main.querySelector('.kinet-logo-mark')?.getAttribute('aria-hidden')).toBe('true');
    expect(screen.getByRole('button', { name: /color theme/i })).toBeTruthy();
  });

  it('renders SessionLoading with role="status" and syncs portal workspace theme across route transitions', async () => {
    let resolveRefresh!: (res: Response) => void;
    const refreshDeferred = new Promise<Response>((resolve) => {
      resolveRefresh = resolve;
    });

    document.documentElement.dataset.workspace = 'ops';

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return refreshDeferred;
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/ops']}>
        <App />
      </MemoryRouter>,
    );

    const status = screen.getByRole('status', { name: /checking session/i });
    expect(status).toBeTruthy();
    expect(screen.getByRole('main').getAttribute('data-workspace')).toBe('portal');
    expect(document.documentElement.dataset.workspace).toBe('portal');

    resolveRefresh(jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401));

    await screen.findByRole('heading', { name: /sign in/i });
    expect(document.documentElement.dataset.workspace).toBe('portal');
    expect(screen.getByRole('main').getAttribute('data-workspace')).toBe('portal');
  });

  it('toggles password visibility, validates inputs with focus movement, and shows role="alert" for 403', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      if (url === '/api/v1/auth/login') {
        return jsonResponse({ code: 'forbidden', message: 'Inactive' }, 403);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/login']}>
        <App />
      </MemoryRouter>,
    );

    const emailInput = (await screen.findByLabelText(/email/i)) as HTMLInputElement;
    const passwordInput = screen.getByLabelText(/^password$/i) as HTMLInputElement;

    // Password visibility toggle
    const showBtn = screen.getByRole('button', { name: /show password/i });
    expect(showBtn.getAttribute('aria-pressed')).toBe('false');
    expect(showBtn.getAttribute('aria-controls')).toBe('login-password');
    expect(passwordInput.type).toBe('password');

    fireEvent.click(showBtn);
    const hideBtn = screen.getByRole('button', { name: /hide password/i });
    expect(hideBtn.getAttribute('aria-pressed')).toBe('true');
    expect(passwordInput.type).toBe('text');

    fireEvent.click(hideBtn);
    expect(screen.getByRole('button', { name: /show password/i }).getAttribute('aria-pressed')).toBe(
      'false',
    );
    expect(passwordInput.type).toBe('password');

    // Empty submit moves focus to email and sets aria-invalid + aria-describedby
    fireEvent.click(screen.getByRole('button', { name: /^sign in$/i }));
    expect(document.activeElement).toBe(emailInput);
    expect(emailInput.getAttribute('aria-invalid')).toBe('true');
    expect(emailInput.getAttribute('aria-describedby')).toBe('login-email-error');
    expect(screen.getByText('Enter your email address.')).toBeTruthy();

    // Blur validation for malformed email
    fireEvent.change(emailInput, { target: { value: 'invalid-email' } });
    fireEvent.blur(emailInput);
    expect(screen.getByText('Enter a valid email address.')).toBeTruthy();

    // Valid email + empty password moves focus to password
    fireEvent.change(emailInput, { target: { value: 'bob@kinet.local' } });
    fireEvent.click(screen.getByRole('button', { name: /^sign in$/i }));
    expect(document.activeElement).toBe(passwordInput);
    expect(passwordInput.getAttribute('aria-invalid')).toBe('true');
    expect(passwordInput.getAttribute('aria-describedby')).toBe('login-password-error');
    expect(screen.getByText('Enter your password.')).toBeTruthy();

    // Valid inputs + 403 response shows role="alert"
    fireEvent.change(passwordInput, { target: { value: 'some-password' } });
    fireEvent.click(screen.getByRole('button', { name: /^sign in$/i }));

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toMatch(/your account or tenant is inactive/i);
  });

  it('redirects an operator visiting /portal to /ops and loads OpsApp lazily', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({
          access_token: 'op-token',
          token_type: 'Bearer',
          expires_in: 900,
          user: {
            id: '01950000-0000-7000-8000-000000000010',
            display_name: 'Ops Admin',
            email: 'ops@kinet.local',
            role: 'operator',
          },
        });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/portal']}>
        <App />
      </MemoryRouter>,
    );

    const opsHeading = await screen.findByRole('heading', { name: /operator workbench/i });
    expect(opsHeading).toBeTruthy();
    expect(getAccessToken()).toBe('op-token');
  });

  it('redirects an admin visiting /portal to /ops and loads OpsApp lazily', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({
          access_token: 'admin-token',
          token_type: 'Bearer',
          expires_in: 900,
          user: {
            id: '01950000-0000-7000-8000-000000000011',
            display_name: 'Sys Admin',
            email: 'admin@kinet.local',
            role: 'admin',
          },
        });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/portal']}>
        <App />
      </MemoryRouter>,
    );

    const opsHeading = await screen.findByRole('heading', { name: /operator workbench/i });
    expect(opsHeading).toBeTruthy();
    expect(getAccessToken()).toBe('admin-token');
  });

  it('redirects a requester visiting /ops to /portal and loads PortalApp lazily', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({
          access_token: 'req-token',
          token_type: 'Bearer',
          expires_in: 900,
          user: {
            id: '01950000-0000-7000-8000-000000000020',
            display_name: 'Alice Requester',
            email: 'alice@kinet.local',
            role: 'requester',
          },
        });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/ops']}>
        <App />
      </MemoryRouter>,
    );

    const portalHeading = await screen.findByRole('heading', { name: /requester portal/i });
    expect(portalHeading).toBeTruthy();
    expect(getAccessToken()).toBe('req-token');
  });

  it('logs in via /api/v1/auth/login, routes to role home, and clears session on logout', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      if (url === '/api/v1/auth/login') {
        expect(init?.method).toBe('POST');
        expect(init?.credentials).toBe('include');
        expect(JSON.parse(String(init?.body))).toEqual({
          tenant: 'acme',
          email: 'bob@kinet.local',
          password: 'correct-horse-battery',
        });
        return jsonResponse({
          access_token: 'login-req-token',
          token_type: 'Bearer',
          expires_in: 900,
          user: {
            id: '01950000-0000-7000-8000-000000000030',
            display_name: 'Bob Requester',
            email: 'bob@kinet.local',
            role: 'requester',
          },
        });
      }
      if (url === '/api/v1/auth/logout') {
        expect(init?.method).toBe('POST');
        expect(init?.credentials).toBe('include');
        return new Response(null, { status: 204 });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/login']}>
        <App />
      </MemoryRouter>,
    );

    const emailInput = await screen.findByLabelText(/email/i);
    const passwordInput = screen.getByLabelText(/^password$/i);

    fireEvent.change(emailInput, { target: { value: 'bob@kinet.local' } });
    fireEvent.change(passwordInput, { target: { value: 'correct-horse-battery' } });
    fireEvent.change(screen.getByLabelText(/tenant/i), { target: { value: ' Acme ' } });
    fireEvent.click(screen.getByRole('button', { name: /sign in/i }));

    await screen.findByRole('heading', { name: /requester portal/i });
    expect(getAccessToken()).toBe('login-req-token');

    // Simulate leaving an ops workspace before logging out to /login
    document.documentElement.dataset.workspace = 'ops';
    fireEvent.keyDown(screen.getByTestId('user-menu-button'), { key: 'Enter' });
    fireEvent.click(await screen.findByRole('menuitem', { name: /sign out/i }));

    await waitFor(() => {
      expect(screen.getByRole('heading', { name: /sign in/i })).toBeTruthy();
    });
    expect(getAccessToken()).toBeNull();
    expect(document.documentElement.dataset.workspace).toBe('portal');
    // The tenant name is remembered for the next sign-in.
    expect((screen.getByLabelText(/tenant/i) as HTMLInputElement).value).toBe('acme');
  });

  it('drops the tenant field on a tenant subdomain', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) =>
      String(input) === '/api/v1/auth/login-options'
        ? jsonResponse({ tenant: 'acme' })
        : jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401),
    ) as typeof fetch;
    render(
      <MemoryRouter initialEntries={['/login']}>
        <App />
      </MemoryRouter>,
    );
    expect((await screen.findByText('acme')).tagName).toBe('STRONG');
    expect(screen.queryByLabelText(/tenant/i)).toBeNull();
    expect(screen.getByLabelText(/email/i)).toBeTruthy();
  });

  it('shows an error alert when login fails with 401', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      if (url === '/api/v1/auth/login') {
        return jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/login']}>
        <App />
      </MemoryRouter>,
    );

    const emailInput = await screen.findByLabelText(/email/i);
    const passwordInput = screen.getByLabelText(/^password$/i);

    fireEvent.change(emailInput, { target: { value: 'bob@kinet.local' } });
    fireEvent.change(passwordInput, { target: { value: 'wrong-password' } });
    fireEvent.click(screen.getByRole('button', { name: /sign in/i }));

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toMatch(/invalid tenant, email, or password/i);
  });

  it('keeps user logged out and waits for an in-flight refreshSession before posting /api/v1/auth/logout', async () => {
    let refreshCall = 0;
    let logoutCalled = false;
    let resolveInFlightRefresh!: (res: Response) => void;
    const inFlightDeferred = new Promise<Response>((resolve) => {
      resolveInFlightRefresh = resolve;
    });

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        refreshCall += 1;
        if (refreshCall === 1) {
          return jsonResponse({
            access_token: 'initial-token',
            token_type: 'Bearer',
            expires_in: 900,
            user: {
              id: '01950000-0000-7000-8000-000000000030',
              display_name: 'Bob Requester',
              email: 'bob@kinet.local',
              role: 'requester',
            },
          });
        }
        return inFlightDeferred;
      }
      if (url === '/api/v1/auth/logout') {
        logoutCalled = true;
        return new Response(null, { status: 204 });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/portal']}>
        <App />
      </MemoryRouter>,
    );

    await screen.findByRole('heading', { name: /requester portal/i });

    const staleRefreshPromise = refreshSession();
    fireEvent.keyDown(screen.getByTestId('user-menu-button'), { key: 'Enter' });
    fireEvent.click(await screen.findByRole('menuitem', { name: /sign out/i }));

    await waitFor(() => {
      expect(screen.getByRole('heading', { name: /sign in/i })).toBeTruthy();
    });
    // F25: logout must wait for the in-flight refresh to complete so the latest rotated cookie is revoked.
    expect(logoutCalled).toBe(false);

    resolveInFlightRefresh(
      jsonResponse({
        access_token: 'stale-refreshed-token',
        token_type: 'Bearer',
        expires_in: 900,
        user: {
          id: '01950000-0000-7000-8000-000000000030',
          display_name: 'Bob Requester',
          email: 'bob@kinet.local',
          role: 'requester',
        },
      }),
    );

    expect(await staleRefreshPromise).toBeNull();
    await waitFor(() => {
      expect(logoutCalled).toBe(true);
    });
    expect(hasPendingLogout()).toBe(false);
    expect(getAccessToken()).toBeNull();
    expect(screen.getByRole('heading', { name: /sign in/i })).toBeTruthy();
  });

  it('persists pendingLogout, surfaces a retryable warning on logout failure, and retries before refresh on reload', async () => {
    let failLogout = true;
    const requestedUrls: string[] = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      requestedUrls.push(url);
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({
          access_token: 'req-token',
          token_type: 'Bearer',
          expires_in: 900,
          user: {
            id: '01950000-0000-7000-8000-000000000030',
            display_name: 'Bob Requester',
            email: 'bob@kinet.local',
            role: 'requester',
          },
        });
      }
      if (url === '/api/v1/auth/logout') {
        if (failLogout) {
          throw new TypeError('Failed to fetch');
        }
        return new Response(null, { status: 204 });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    const { unmount } = render(
      <MemoryRouter initialEntries={['/portal']}>
        <App />
      </MemoryRouter>,
    );

    await screen.findByRole('heading', { name: /requester portal/i });

    fireEvent.keyDown(screen.getByTestId('user-menu-button'), { key: 'Enter' });
    fireEvent.click(await screen.findByRole('menuitem', { name: /sign out/i }));

    await screen.findByRole('heading', { name: /sign in/i });
    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toMatch(/sign-out could not reach the server/i);
    expect(hasPendingLogout()).toBe(true);
    expect(getAccessToken()).toBeNull();

    // Simulate page reload while still offline: AuthProvider must retry /logout and NEVER call /refresh.
    unmount();
    requestedUrls.length = 0;

    const secondRender = render(
      <MemoryRouter initialEntries={['/portal']}>
        <App />
      </MemoryRouter>,
    );

    await screen.findByRole('heading', { name: /sign in/i });
    await screen.findByRole('alert');
    expect(requestedUrls).toContain('/api/v1/auth/logout');
    expect(requestedUrls).not.toContain('/api/v1/auth/refresh');
    expect(hasPendingLogout()).toBe(true);

    // Network recovers: clicking Retry confirms logout and clears pendingLogout.
    failLogout = false;
    fireEvent.click(screen.getByRole('button', { name: /retry/i }));
    await waitFor(() => {
      expect(hasPendingLogout()).toBe(false);
    });
    expect(screen.queryByRole('alert')).toBeNull();

    // Simulate reload with pendingLogout set and server reachable: AuthProvider clears pendingLogout and stays signed out.
    secondRender.unmount();
    setPendingLogout(true);
    requestedUrls.length = 0;

    render(
      <MemoryRouter initialEntries={['/portal']}>
        <App />
      </MemoryRouter>,
    );

    await screen.findByRole('heading', { name: /sign in/i });
    expect(requestedUrls).toContain('/api/v1/auth/logout');
    expect(requestedUrls).not.toContain('/api/v1/auth/refresh');
    expect(hasPendingLogout()).toBe(false);
    expect(getAccessToken()).toBeNull();
  });

  it('renders the sign-in form without requesting /demo.json or showing a demo accounts panel', async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/login-options') {
        return jsonResponse({ tenant: null, signup: true });
      }
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/login']}>
        <App />
      </MemoryRouter>,
    );

    await screen.findByRole('heading', { name: /sign in/i });
    await screen.findByRole('link', { name: /create an account/i });

    const requestedUrls = fetchMock.mock.calls.map(([input]) =>
      typeof input === 'string' ? input : input.toString(),
    );
    expect(requestedUrls).not.toContain('/demo.json');
    expect(screen.queryByRole('complementary', { name: /demo accounts/i })).toBeNull();
  });
});
