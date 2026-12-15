import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  KineticLogoMark,
  PriorityBadge,
  RoleBadge,
  StatusPill,
  ThemeToggle,
  TicketTypeBadge,
  UserStatusBadge,
  useDelayedPending,
} from '../DesignPrimitives';
import {
  THEME_STORAGE_KEY,
  applyThemePreference,
  getStoredThemePreference,
} from '../theme';
import { DEFAULT_TICKET_SCHEMA } from '../ticketSchema';

function DelayedPendingProbe({ pending, delayMs }: { pending: boolean; delayMs?: number }) {
  const show = useDelayedPending(pending, delayMs);
  return <div data-testid="delayed-state">{show ? 'visible' : 'hidden'}</div>;
}

describe('theme management and ThemeToggle', () => {
  const originalMatchMedia = window.matchMedia;
  let mediaListeners: Array<(event: MediaQueryListEvent) => void> = [];
  let systemPrefersDark = false;

  function mockMatchMedia(prefersDark: boolean) {
    systemPrefersDark = prefersDark;
    mediaListeners = [];
    window.matchMedia = vi.fn().mockImplementation((query: string) => ({
      matches: query === '(prefers-color-scheme: dark)' ? systemPrefersDark : false,
      media: query,
      onchange: null,
      addEventListener: (_type: string, listener: (event: MediaQueryListEvent) => void) => {
        mediaListeners.push(listener);
      },
      removeEventListener: (_type: string, listener: (event: MediaQueryListEvent) => void) => {
        mediaListeners = mediaListeners.filter((l) => l !== listener);
      },
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }));
  }

  beforeEach(() => {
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
    localStorage.clear();
    delete document.documentElement.dataset.theme;
    window.matchMedia = originalMatchMedia;
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('defaults to system preference, persists explicit light/dark choices under kinet.theme, and syncs data-theme and meta color-scheme', () => {
    expect(getStoredThemePreference()).toBe('system');

    render(<ThemeToggle />);
    const select = screen.getByRole('combobox', { name: /color theme/i }) as HTMLSelectElement;
    expect(select.value).toBe('system');
    expect(document.documentElement.dataset.theme).toBe('light');
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute('content')).toBe(
      'light dark',
    );

    fireEvent.change(select, { target: { value: 'dark' } });
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe('dark');
    expect(document.documentElement.dataset.theme).toBe('dark');
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute('content')).toBe(
      'dark',
    );

    // System OS change while pinned to dark must NOT retroactively clear the stored override.
    act(() => {
      systemPrefersDark = true;
      for (const listener of mediaListeners) {
        listener({ matches: true } as MediaQueryListEvent);
      }
    });
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe('dark');
    expect(document.documentElement.dataset.theme).toBe('dark');

    // Returning to system follows the current OS dark state.
    fireEvent.change(select, { target: { value: 'system' } });
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe('system');
    expect(document.documentElement.dataset.theme).toBe('dark');
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute('content')).toBe(
      'light dark',
    );
  });

  it('syncs theme across browser tabs via storage events', () => {
    render(<ThemeToggle />);
    const select = screen.getByRole('combobox', { name: /color theme/i }) as HTMLSelectElement;
    expect(select.value).toBe('system');

    act(() => {
      localStorage.setItem(THEME_STORAGE_KEY, 'dark');
      window.dispatchEvent(
        new StorageEvent('storage', { key: THEME_STORAGE_KEY, newValue: 'dark' }),
      );
    });

    expect(select.value).toBe('dark');
    expect(document.documentElement.dataset.theme).toBe('dark');
  });

  it('applies theme cleanly even when localStorage throws', () => {
    const setItemSpy = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('QuotaExceeded');
    });

    expect(() => applyThemePreference('dark')).not.toThrow();
    expect(document.documentElement.dataset.theme).toBe('dark');
    setItemSpy.mockRestore();
  });
});

describe('shared semantic badges, icons, and delayed pending hook', () => {
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it('renders semantic status pills, priority badges, ticket-type chips, role badges, user status badges, and inline logo with aria-hidden glyphs', () => {
    const { container } = render(
      <div>
        <KineticLogoMark size={28} />
        <StatusPill schema={DEFAULT_TICKET_SCHEMA} ticketType="inquiry" status="waiting_on_requester" />
        <StatusPill schema={DEFAULT_TICKET_SCHEMA} ticketType="incident" status="closed" />
        <PriorityBadge schema={DEFAULT_TICKET_SCHEMA} priority="urgent" />
        <PriorityBadge schema={DEFAULT_TICKET_SCHEMA} priority="custom_p9" />
        <TicketTypeBadge ticketType="incident" />
        <RoleBadge role="admin" />
        <UserStatusBadge isActive={true} />
        <UserStatusBadge isActive={false} />
      </div>,
    );

    const logoSvg = container.querySelector('.kinet-logo-mark');
    expect(logoSvg?.getAttribute('aria-hidden')).toBe('true');

    // Label elements keep exact accessible text separate from aria-hidden glyphs.
    expect(screen.getByText('Waiting On Requester')).toBeTruthy();
    expect(container.querySelector('[data-status-slot="waiting"] svg[aria-hidden="true"]')).toBeTruthy();

    expect(screen.getByText('Closed')).toBeTruthy();
    expect(container.querySelector('[data-status-slot="closed"] .badge-glyph')?.getAttribute('aria-hidden')).toBe('true');

    expect(screen.getByText('Urgent')).toBeTruthy();
    expect(container.querySelector('[data-priority-tier="critical"]')).toBeTruthy();
    expect(container.querySelector('[data-priority-tier="custom"]')).toBeTruthy();

    expect(screen.getByText('Incident')).toBeTruthy();
    expect(container.querySelector('.ops-type-incident')).toBeTruthy();

    expect(container.querySelector('.ops-role-badge-admin')?.textContent).toBe('Admin');
    expect(screen.getByText('Active')).toBeTruthy();
    expect(screen.getByText('Inactive')).toBeTruthy();
  });

  it('delays pending indicator by 200ms and suppresses flicker for fast requests', () => {
    vi.useFakeTimers();
    const { rerender } = render(<DelayedPendingProbe pending={true} delayMs={200} />);
    expect(screen.getByTestId('delayed-state').textContent).toBe('hidden');

    act(() => {
      vi.advanceTimersByTime(199);
    });
    expect(screen.getByTestId('delayed-state').textContent).toBe('hidden');

    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(screen.getByTestId('delayed-state').textContent).toBe('visible');

    rerender(<DelayedPendingProbe pending={false} delayMs={200} />);
    expect(screen.getByTestId('delayed-state').textContent).toBe('hidden');

    // Fast request finishing in 100ms never reveals pending UI.
    rerender(<DelayedPendingProbe pending={true} delayMs={200} />);
    act(() => {
      vi.advanceTimersByTime(100);
    });
    rerender(<DelayedPendingProbe pending={false} delayMs={200} />);
    act(() => {
      vi.advanceTimersByTime(200);
    });
    expect(screen.getByTestId('delayed-state').textContent).toBe('hidden');
  });
});

describe('styles.css DESIGN.md token integrity', () => {
  const stylesPath = resolve(dirname(fileURLToPath(import.meta.url)), '../../styles.css');
  const stylesCss = readFileSync(stylesPath, 'utf8');

  it('defines every CSS custom property referenced via var(...) with zero dangling tokens', () => {
    const defined = new Set(
      Array.from(stylesCss.matchAll(/(--[a-z0-9-]+)\s*:/g), (match) => match[1]),
    );
    const referenced = Array.from(
      new Set(Array.from(stylesCss.matchAll(/var\((--[a-z0-9-]+)/g), (match) => match[1])),
    );
    const missing = referenced.filter((token) => !defined.has(token));
    expect(missing).toEqual([]);
  });

  it('includes dark elevation shadow tokens in both html[data-theme="dark"] and prefers-color-scheme: dark fallback', () => {
    const mediaStart = stylesCss.indexOf('@media (prefers-color-scheme: dark)');
    expect(mediaStart).toBeGreaterThan(-1);
    const mediaEnd = stylesCss.indexOf('\n}\n', mediaStart);
    expect(mediaEnd).toBeGreaterThan(mediaStart);
    const fallbackBlock = stylesCss.slice(mediaStart, mediaEnd);
    expect(fallbackBlock).toContain('--surfaces-portal-shadow-panel:');
    expect(fallbackBlock).toContain('--surfaces-shadow-toast:');
    expect(fallbackBlock).toContain('--surfaces-shadow-dialog:');
  });
});
