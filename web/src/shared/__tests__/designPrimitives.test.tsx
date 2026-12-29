import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  EmailVerificationBadge,
  InternalLockIcon,
  KineticLogoMark,
  PriorityBadge,
  RoleBadge,
  StatusPill,
  ThemeToggle,
  TicketTypeBadge,
  UserStatusBadge,
  WaitingPauseIcon,
  useDelayedPending,
} from '../DesignPrimitives';
import {
  THEME_STORAGE_KEY,
  applyThemePreference,
  getStoredThemePreference,
  useWorkspaceTheme,
  type WorkspaceId,
} from '../theme';
import { DEFAULT_TICKET_SCHEMA } from '../ticketSchema';

function WorkspaceThemeProbe({ workspace }: { workspace: WorkspaceId }) {
  useWorkspaceTheme(workspace);
  return <div data-testid="workspace-probe">{workspace}</div>;
}

function DelayedPendingProbe({ pending, delayMs }: { pending: boolean; delayMs?: number }) {
  const show = useDelayedPending(pending, delayMs);
  return <div data-testid="delayed-state">{show ? 'visible' : 'hidden'}</div>;
}

describe('workspace theme synchronization', () => {
  beforeEach(() => {
    delete document.documentElement.dataset.workspace;
  });

  afterEach(() => {
    cleanup();
    delete document.documentElement.dataset.workspace;
  });

  it('sets document.documentElement.dataset.workspace on mount and updates when switching workspaces', () => {
    const { rerender } = render(<WorkspaceThemeProbe workspace="ops" />);
    expect(document.documentElement.dataset.workspace).toBe('ops');

    rerender(<WorkspaceThemeProbe workspace="portal" />);
    expect(document.documentElement.dataset.workspace).toBe('portal');
  });
});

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

  it('defaults to system preference, switches via DropdownMenu radio items, persists under kinet.theme, and syncs data-theme and meta color-scheme', () => {
    expect(getStoredThemePreference()).toBe('system');

    render(<ThemeToggle />);
    const trigger = screen.getByRole('button', { name: /color theme/i });
    expect(trigger.textContent).toContain('System');
    expect(trigger.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
    expect(document.documentElement.dataset.theme).toBe('light');
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute('content')).toBe(
      'light dark',
    );

    // Open menu via keyboard and select Dark
    fireEvent.keyDown(trigger, { key: 'Enter' });
    const menu = screen.getByRole('menu');
    const systemRadio = within(menu).getByRole('menuitemradio', { name: /system \(light\)/i });
    const lightRadio = within(menu).getByRole('menuitemradio', { name: /^light$/i });
    const darkRadio = within(menu).getByRole('menuitemradio', { name: /^dark$/i });
    expect(systemRadio.getAttribute('aria-checked')).toBe('true');
    expect(lightRadio.getAttribute('aria-checked')).toBe('false');
    expect(darkRadio.getAttribute('aria-checked')).toBe('false');

    fireEvent.click(darkRadio);
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe('dark');
    expect(document.documentElement.dataset.theme).toBe('dark');
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute('content')).toBe(
      'dark',
    );
    expect(trigger.textContent).toContain('Dark');

    // System OS change while pinned to dark must NOT retroactively clear the stored override.
    act(() => {
      systemPrefersDark = true;
      for (const listener of mediaListeners) {
        listener({ matches: true } as MediaQueryListEvent);
      }
    });
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe('dark');
    expect(document.documentElement.dataset.theme).toBe('dark');

    // Reopen menu and select Light
    fireEvent.keyDown(trigger, { key: 'Enter' });
    fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitemradio', { name: /^light$/i }));
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe('light');
    expect(document.documentElement.dataset.theme).toBe('light');
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute('content')).toBe(
      'light',
    );
    expect(trigger.textContent).toContain('Light');

    // Returning to system follows the current OS dark state.
    fireEvent.keyDown(trigger, { key: 'Enter' });
    fireEvent.click(
      within(screen.getByRole('menu')).getByRole('menuitemradio', { name: /system \(dark\)/i }),
    );
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe('system');
    expect(document.documentElement.dataset.theme).toBe('dark');
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute('content')).toBe(
      'light dark',
    );
    expect(trigger.textContent).toContain('System');
  });

  it('syncs theme across browser tabs via storage events', () => {
    render(<ThemeToggle />);
    const trigger = screen.getByRole('button', { name: /color theme/i });
    expect(trigger.textContent).toContain('System');

    act(() => {
      localStorage.setItem(THEME_STORAGE_KEY, 'dark');
      window.dispatchEvent(
        new StorageEvent('storage', { key: THEME_STORAGE_KEY, newValue: 'dark' }),
      );
    });

    expect(trigger.textContent).toContain('Dark');
    expect(document.documentElement.dataset.theme).toBe('dark');

    fireEvent.keyDown(trigger, { key: 'Enter' });
    expect(
      within(screen.getByRole('menu')).getByRole('menuitemradio', { name: /^dark$/i }).getAttribute(
        'aria-checked',
      ),
    ).toBe('true');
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

  it('renders semantic status pills, priority badges (including custom fallback), ticket-type chips, role badges, user status badges, and monochrome icons with aria-hidden Lucide SVGs', () => {
    const { container } = render(
      <div>
        <KineticLogoMark size={28} />
        <span data-testid="lock-icon-wrap">
          <InternalLockIcon />
        </span>
        <span data-testid="pause-icon-wrap">
          <WaitingPauseIcon />
        </span>
        <StatusPill schema={DEFAULT_TICKET_SCHEMA} ticketType="incident" status="new" />
        <StatusPill schema={DEFAULT_TICKET_SCHEMA} ticketType="incident" status="in_progress" />
        <StatusPill schema={DEFAULT_TICKET_SCHEMA} ticketType="inquiry" status="waiting_on_requester" />
        <StatusPill schema={DEFAULT_TICKET_SCHEMA} ticketType="incident" status="resolved" />
        <StatusPill schema={DEFAULT_TICKET_SCHEMA} ticketType="incident" status="closed" />
        <StatusPill schema={DEFAULT_TICKET_SCHEMA} ticketType="incident" status="custom_triage" />
        <PriorityBadge schema={DEFAULT_TICKET_SCHEMA} priority="urgent" />
        <PriorityBadge schema={DEFAULT_TICKET_SCHEMA} priority="high" />
        <PriorityBadge schema={DEFAULT_TICKET_SCHEMA} priority="medium" />
        <PriorityBadge schema={DEFAULT_TICKET_SCHEMA} priority="low" />
        <PriorityBadge schema={DEFAULT_TICKET_SCHEMA} priority="custom_p9" />
        <TicketTypeBadge ticketType="incident" />
        <TicketTypeBadge ticketType="change_request" />
        <TicketTypeBadge ticketType="inquiry" />
        <TicketTypeBadge ticketType="problem" />
        <TicketTypeBadge ticketType="release" />
        <TicketTypeBadge ticketType="request" />
        <RoleBadge role="admin" />
        <RoleBadge role="operator" variant="header" />
        <RoleBadge role="requester" />
        <UserStatusBadge isActive={true} />
        <UserStatusBadge isActive={false} />
        <EmailVerificationBadge verified={true} />
        <EmailVerificationBadge verified={false} />
      </div>,
    );

    const logoSvg = container.querySelector('.kinet-logo-mark');
    expect(logoSvg?.getAttribute('aria-hidden')).toBe('true');

    // Retained monochrome Lucide icon wrappers (Ruling 1)
    expect(screen.getByTestId('lock-icon-wrap').querySelector('svg[aria-hidden="true"]')).toBeTruthy();
    expect(screen.getByTestId('pause-icon-wrap').querySelector('svg[aria-hidden="true"]')).toBeTruthy();

    // StatusPill slots keep exact accessible text separate from svg[aria-hidden="true"]
    for (const [slot, text] of [
      ['initial', 'New'],
      ['active', 'In Progress'],
      ['waiting', 'Waiting On Requester'],
      ['resolved', 'Resolved'],
      ['closed', 'Closed'],
    ] as const) {
      const pill = container.querySelector(`[data-status-slot="${slot}"]`);
      expect(pill).toBeTruthy();
      expect(pill?.getAttribute('title')).toBe(text);
      expect(pill?.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
      expect(pill?.querySelector('.badge-label')?.textContent).toBe(text);
      expect(screen.getByText(text)).toBeTruthy();
    }

    // Custom status key falls back cleanly to active slot with formatted label
    expect(screen.getByText('Custom Triage')).toBeTruthy();

    // PriorityBadge tiers including custom neutral fallback
    for (const [tier, text] of [
      ['critical', 'Urgent'],
      ['high', 'High'],
      ['medium', 'Medium'],
      ['low', 'Low'],
      ['custom', 'Custom P9'],
    ] as const) {
      const badge = container.querySelector(`[data-priority-tier="${tier}"]`);
      expect(badge).toBeTruthy();
      expect(badge?.getAttribute('title')).toBe(text);
      expect(badge?.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
      expect(badge?.querySelector('.badge-label')?.textContent).toBe(text);
      expect(screen.getByText(text)).toBeTruthy();
    }

    // TicketTypeBadge across all 6 ITSM ticket types
    for (const [ticketType, label] of [
      ['incident', 'Incident'],
      ['change_request', 'Change Request'],
      ['inquiry', 'Inquiry'],
      ['problem', 'Problem'],
      ['release', 'Release'],
      ['request', 'Request'],
    ] as const) {
      const typeBadge = container.querySelector(`[data-ticket-type="${ticketType}"]`);
      expect(typeBadge).toBeTruthy();
      expect(typeBadge?.getAttribute('title')).toBe(label);
      expect(typeBadge?.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
      expect(typeBadge?.querySelector('.badge-label')?.textContent).toBe(label);
      expect(screen.getByText(label)).toBeTruthy();
    }

    // RoleBadge table & header variants
    const adminBadge = container.querySelector('[data-role="admin"]');
    expect(adminBadge?.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
    expect(adminBadge?.querySelector('.badge-label')?.textContent).toBe('Admin');
    const operatorHeaderBadge = container.querySelector('[data-role="operator"]');
    expect(operatorHeaderBadge?.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
    expect(operatorHeaderBadge?.querySelector('.badge-label')?.textContent).toBe('operator');
    expect(screen.getByText('Requester')).toBeTruthy();

    // UserStatusBadge
    const activeBadge = container.querySelector('[data-user-status="active"]');
    expect(activeBadge?.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
    expect(activeBadge?.querySelector('.badge-label')?.textContent).toBe('Active');
    const inactiveBadge = container.querySelector('[data-user-status="inactive"]');
    expect(inactiveBadge?.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
    expect(inactiveBadge?.querySelector('.badge-label')?.textContent).toBe('Inactive');

    // EmailVerificationBadge
    const verifiedBadge = container.querySelector('[data-email-verification="verified"]');
    expect(verifiedBadge?.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
    expect(verifiedBadge?.querySelector('.badge-label')?.textContent).toBe('Verified');
    const unverifiedBadge = container.querySelector('[data-email-verification="unverified"]');
    expect(unverifiedBadge?.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
    expect(unverifiedBadge?.querySelector('.badge-label')?.textContent).toBe('Unverified');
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
