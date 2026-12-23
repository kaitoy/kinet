import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AuthProvider } from '@/auth/AuthContext';
import { TooltipProvider } from '@/components/ui/tooltip';
import { applyAuthSession, clearAuthSession } from '@/shared/api';
import { THEME_STORAGE_KEY } from '@/shared/theme';
import { jsonResponse } from '@/test-utils/apiResponse';
import { UserProfileMenu } from '../UserProfileMenu';

const ATTACHMENTS = {
  enabled: false,
  max_bytes: 0,
  part_bytes: 0,
  single_upload_max_bytes: 0,
};

function openRadixDropdown(trigger: HTMLElement) {
  fireEvent.keyDown(trigger, { key: 'Enter' });
}

describe('UserProfileMenu', () => {
  const originalFetch = globalThis.fetch;
  const originalMatchMedia = window.matchMedia;
  let systemPrefersDark = false;

  function mockMatchMedia(prefersDark: boolean) {
    systemPrefersDark = prefersDark;
    window.matchMedia = vi.fn().mockImplementation((query: string) => ({
      matches: query === '(prefers-color-scheme: dark)' ? systemPrefersDark : false,
      media: query,
      onchange: null,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }));
  }

  beforeEach(() => {
    clearAuthSession();
    localStorage.clear();
    delete document.documentElement.dataset.theme;
    document.head.querySelector('meta[name="color-scheme"]')?.remove();
    const meta = document.createElement('meta');
    meta.name = 'color-scheme';
    meta.content = 'light dark';
    document.head.appendChild(meta);
    mockMatchMedia(false);
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    localStorage.clear();
    delete document.documentElement.dataset.theme;
    globalThis.fetch = originalFetch;
    window.matchMedia = originalMatchMedia;
    vi.restoreAllMocks();
  });

  function seedSession(role: 'admin' | 'operator' | 'requester' = 'operator') {
    applyAuthSession({
      access_token: 'token-a',
      token_type: 'Bearer',
      expires_in: 900,
      attachments: ATTACHMENTS,
      user: {
        id: '01950000-0000-7000-8000-000000000010',
        display_name: 'Aoi Sato',
        email: 'aoi@kinet.local',
        role,
        is_active: true,
        avatar_style: 'emblem',
        avatar_updated_at: null,
      },
    });

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({
          access_token: 'token-a',
          token_type: 'Bearer',
          expires_in: 900,
          attachments: ATTACHMENTS,
          user: {
            id: '01950000-0000-7000-8000-000000000010',
            display_name: 'Aoi Sato',
            email: 'aoi@kinet.local',
            role,
            is_active: true,
            avatar_style: 'emblem',
            avatar_updated_at: null,
          },
        });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;
  }

  it('renders an avatar-only app-bar button whose menu offers user name (Profile), centered LIGHT/DARK pill toggle, and Sign Out', async () => {
    seedSession();
    const onOpenProfile = vi.fn();
    const onSignOut = vi.fn(async () => undefined);

    render(
      <AuthProvider>
        <TooltipProvider>
          <UserProfileMenu onOpenProfile={onOpenProfile} onSignOut={onSignOut} />
        </TooltipProvider>
      </AuthProvider>,
    );

    const trigger = await screen.findByTestId('user-menu-button');
    expect(trigger.getAttribute('aria-label')).toBe('Aoi Sato — Account menu');
    expect(trigger.textContent).toBe('');
    expect(trigger.querySelector('svg[data-avatar-variant="emblem"]')).not.toBeNull();

    openRadixDropdown(trigger);
    const menu = await screen.findByRole('menu');

    // 1. User name item displays email and role badge, and opens Profile page
    const profileItem = within(menu).getByRole('menuitem', { name: /Aoi Sato/i });
    expect(profileItem.textContent).toContain('aoi@kinet.local');
    const roleBadge = profileItem.querySelector('[data-role="operator"]');
    expect(roleBadge).not.toBeNull();
    expect(roleBadge?.textContent).toBe('Operator');

    // 2. Centered LIGHT/DARK pill toggle
    const lightPill = within(menu).getByRole('menuitem', {
      name: /Light mode — switch to dark mode/i,
    });
    expect(lightPill.getAttribute('data-display-mode')).toBe('light');
    expect(lightPill.textContent).toBe('LIGHT');
    expect(lightPill.querySelector('svg.lucide-sun')).not.toBeNull();

    // Clicking switches to DARK + Moon, stores literal override, and keeps menu open
    fireEvent.click(lightPill);
    expect(document.documentElement.dataset.theme).toBe('dark');
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe('dark');
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute('content')).toBe(
      'dark',
    );
    expect(screen.getByRole('menu')).toBeTruthy();
    const darkPill = within(menu).getByRole('menuitem', {
      name: /Dark mode — switch to light mode/i,
    });
    expect(darkPill.getAttribute('data-display-mode')).toBe('dark');
    expect(darkPill.textContent).toBe('DARK');
    expect(darkPill.querySelector('svg.lucide-moon')).not.toBeNull();

    // Clicking again returns to LIGHT (matching OS preference) and removes stored override
    fireEvent.click(darkPill);
    expect(document.documentElement.dataset.theme).toBe('light');
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBeNull();
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute('content')).toBe(
      'light dark',
    );
    expect(
      within(menu).getByRole('menuitem', { name: /Light mode — switch to dark mode/i }),
    ).toBeTruthy();

    // Clicking the user name item calls onOpenProfile
    fireEvent.click(profileItem);
    expect(onOpenProfile).toHaveBeenCalledTimes(1);

    // Reopen and click Sign Out
    openRadixDropdown(trigger);
    const signOutItem = await screen.findByRole('menuitem', { name: /sign out/i });
    fireEvent.click(signOutItem);

    await waitFor(() => {
      expect(onSignOut).toHaveBeenCalledTimes(1);
    });
  });

  it('stores explicit light override when toggling from DARK under OS dark mode', async () => {
    mockMatchMedia(true);
    seedSession();

    render(
      <AuthProvider>
        <TooltipProvider>
          <UserProfileMenu onOpenProfile={vi.fn()} onSignOut={vi.fn()} />
        </TooltipProvider>
      </AuthProvider>,
    );

    const trigger = await screen.findByTestId('user-menu-button');
    expect(document.documentElement.dataset.theme).toBe('dark');

    openRadixDropdown(trigger);
    const menu = await screen.findByRole('menu');
    const darkPill = within(menu).getByRole('menuitem', {
      name: /Dark mode — switch to light mode/i,
    });
    expect(darkPill.querySelector('svg.lucide-moon')).not.toBeNull();

    act(() => {
      fireEvent.click(darkPill);
    });
    expect(document.documentElement.dataset.theme).toBe('light');
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe('light');
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute('content')).toBe(
      'light',
    );
    expect(
      within(menu).getByRole('menuitem', { name: /Light mode — switch to dark mode/i }),
    ).toBeTruthy();
  });

  it('displays Admin role badge inside the account menu for admin users', async () => {
    seedSession('admin');

    render(
      <AuthProvider>
        <TooltipProvider>
          <UserProfileMenu onOpenProfile={vi.fn()} onSignOut={vi.fn()} />
        </TooltipProvider>
      </AuthProvider>,
    );

    const trigger = await screen.findByTestId('user-menu-button');
    openRadixDropdown(trigger);
    const menu = await screen.findByRole('menu');
    const profileItem = within(menu).getByRole('menuitem', { name: /Aoi Sato/i });
    const roleBadge = profileItem.querySelector('[data-role="admin"]');
    expect(roleBadge).not.toBeNull();
    expect(roleBadge?.textContent).toBe('Admin');
  });
});
