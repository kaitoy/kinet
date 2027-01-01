import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import { SecuritySettingsView } from '../components/SecuritySettingsView';
import { TicketSidebar } from '../components/TicketSidebar';
import { ReadOnlyProvider } from '../readOnly';
import { jsonResponse } from '@/test-utils/apiResponse';

describe('SecuritySettingsView and TicketSidebar Security navigation', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    clearAuthSession();
    setAccessToken('admin-token');
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('loads tenant settings, toggles require_mfa, saves via PATCH, and handles retry on load error', async () => {
    let failInitialLoad = true;
    const calls: Array<{ method: string; url: string; body?: unknown }> = [];
    let currentRequireMfa = false;

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      const body = init?.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : undefined;
      calls.push({ method, url, body });

      if (url === '/api/v1/tenant/settings' && method === 'GET') {
        if (failInitialLoad) {
          failInitialLoad = false;
          return jsonResponse({ code: 'internal_error', message: 'Settings unavailable' }, 500);
        }
        return jsonResponse({
          require_mfa: currentRequireMfa,
          updated_at: '2026-12-31T00:00:00Z',
        });
      }
      if (url === '/api/v1/tenant/settings' && method === 'PATCH') {
        currentRequireMfa = Boolean(body?.require_mfa);
        return jsonResponse({
          require_mfa: currentRequireMfa,
          updated_at: '2026-12-31T01:00:00Z',
        });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    const onBackToActive = vi.fn();
    render(<SecuritySettingsView onBackToActive={onBackToActive} />);

    // Initial load error with retry
    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('Settings unavailable');
    fireEvent.click(within(alert).getByRole('button', { name: /retry/i }));

    const mfaSwitch = (await screen.findByRole('switch', {
      name: /require multi-factor authentication/i,
    })) as HTMLButtonElement;
    expect(mfaSwitch.getAttribute('aria-checked')).toBe('false');
    expect(mfaSwitch.disabled).toBe(false);

    const saveButton = screen.getByRole('button', { name: /^save/i }) as HTMLButtonElement;
    expect(saveButton.disabled).toBe(true);

    // Enable MFA enforcement and save
    fireEvent.click(mfaSwitch);
    expect(mfaSwitch.getAttribute('aria-checked')).toBe('true');
    expect(saveButton.disabled).toBe(false);
    fireEvent.click(saveButton);

    const enabledBanner = await screen.findByRole('status');
    expect(enabledBanner.textContent).toContain(
      'Tenant MFA enforcement enabled. Members without an authenticator app will be prompted to enroll at their next sign-in.',
    );
    expect(calls.at(-1)).toEqual({
      method: 'PATCH',
      url: '/api/v1/tenant/settings',
      body: { require_mfa: true },
    });
    expect(saveButton.disabled).toBe(true);

    // Disable MFA enforcement and save
    fireEvent.click(mfaSwitch);
    fireEvent.click(saveButton);

    await waitFor(() => {
      expect(screen.getByRole('status').textContent).toContain('Tenant MFA enforcement disabled.');
    });
    expect(calls.at(-1)).toEqual({
      method: 'PATCH',
      url: '/api/v1/tenant/settings',
      body: { require_mfa: false },
    });

    fireEvent.click(screen.getByRole('button', { name: /back to tickets/i }));
    expect(onBackToActive).toHaveBeenCalledTimes(1);
  });

  it('surfaces save errors inline without losing the unsaved toggle state', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/tenant/settings' && (!init?.method || init.method === 'GET')) {
        return jsonResponse({ require_mfa: false, updated_at: '2026-12-31T00:00:00Z' });
      }
      if (url === '/api/v1/tenant/settings' && init?.method === 'PATCH') {
        return jsonResponse({ code: 'forbidden', message: 'Read-only session' }, 403);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(<SecuritySettingsView />);

    const mfaSwitch = await screen.findByRole('switch', {
      name: /require multi-factor authentication/i,
    });
    fireEvent.click(mfaSwitch);
    fireEvent.click(screen.getByRole('button', { name: /^save/i }));

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('Read-only session');
    expect(mfaSwitch.getAttribute('aria-checked')).toBe('true');
  });

  it('renders read-only with disabled switch and no Save button when browsing as super admin', async () => {
    globalThis.fetch = vi.fn(async () =>
      jsonResponse({ require_mfa: true, updated_at: '2026-12-31T00:00:00Z' }),
    ) as typeof fetch;

    render(
      <ReadOnlyProvider value={true}>
        <SecuritySettingsView onBackToActive={vi.fn()} />
      </ReadOnlyProvider>,
    );

    const mfaSwitch = (await screen.findByRole('switch', {
      name: /require multi-factor authentication/i,
    })) as HTMLButtonElement;
    expect(mfaSwitch.getAttribute('aria-checked')).toBe('true');
    expect(mfaSwitch.disabled).toBe(true);
    expect(screen.queryByRole('button', { name: /^save/i })).toBeNull();
    expect(screen.getByText(/read-only/i)).toBeTruthy();
  });

  it('delays loading Skeleton by 200ms without rendering progress element', async () => {
    vi.useFakeTimers();
    try {
      let resolveFetch!: (res: Response) => void;
      globalThis.fetch = vi.fn(
        () =>
          new Promise<Response>((resolve) => {
            resolveFetch = resolve;
          }),
      ) as typeof fetch;

      render(<SecuritySettingsView />);
      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();
      expect(document.querySelector('progress')).toBeNull();

      act(() => {
        vi.advanceTimersByTime(199);
      });
      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();

      act(() => {
        vi.advanceTimersByTime(1);
      });
      expect(screen.getByRole('status', { name: /loading security settings/i })).toBeTruthy();
      expect(document.querySelectorAll('[data-slot="skeleton"]').length).toBeGreaterThan(0);

      await act(async () => {
        resolveFetch(jsonResponse({ require_mfa: false, updated_at: '2026-12-31T00:00:00Z' }));
        await Promise.resolve();
      });
      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();
      expect(screen.getByRole('switch', { name: /require multi-factor authentication/i })).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it('shows SEC Security item in TicketSidebar only when showAdminNav is true', () => {
    const counts = {
      incident: 0,
      change_request: 0,
      inquiry: 0,
      problem: 0,
      release: 0,
      request: 0,
    };
    const onNavigate = vi.fn();

    const { rerender } = render(
      <TicketSidebar
        selectedView="all"
        activeView="tickets"
        showAdminNav={false}
        totalCount={0}
        countsByType={counts}
        onSelectView={vi.fn()}
        onNavigate={onNavigate}
      />,
    );
    const nav = screen.getByRole('navigation', { name: /ticket types/i });
    expect(within(nav).queryByRole('button', { name: /security/i })).toBeNull();

    rerender(
      <TicketSidebar
        selectedView="all"
        activeView="security"
        showAdminNav
        totalCount={0}
        countsByType={counts}
        onSelectView={vi.fn()}
        onNavigate={onNavigate}
      />,
    );
    const securityButton = within(nav).getByRole('button', { name: /SEC.*Security/i });
    expect(securityButton.getAttribute('aria-current')).toBe('page');
    fireEvent.click(securityButton);
    expect(onNavigate).toHaveBeenCalledWith('security');
  });
});
