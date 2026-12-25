import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { applyAuthSession, clearAuthSession } from '@/shared/api';
import type { NotificationPreferencesResponse } from '@/shared/types';
import { jsonResponse } from '@/test-utils/apiResponse';
import { NotificationPreferencesCard } from '../NotificationPreferencesCard';

const REQUESTER_PREFS: NotificationPreferencesResponse = {
  email_delivery_enabled: true,
  items: [
    { notification_type: 'ticket_created', email_enabled: true },
    { notification_type: 'ticket_status_changed', email_enabled: true },
    { notification_type: 'public_comment_added', email_enabled: false },
  ],
};

const OPERATOR_PREFS: NotificationPreferencesResponse = {
  email_delivery_enabled: true,
  items: [
    { notification_type: 'ticket_created', email_enabled: true },
    { notification_type: 'ticket_assigned', email_enabled: true },
    { notification_type: 'ticket_group_assigned', email_enabled: true },
    { notification_type: 'ticket_status_changed', email_enabled: true },
    { notification_type: 'public_comment_added', email_enabled: true },
    { notification_type: 'internal_comment_added', email_enabled: false },
    { notification_type: 'priority_escalated', email_enabled: true },
  ],
};

describe('NotificationPreferencesCard', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    clearAuthSession();
    applyAuthSession({
      access_token: 'test-token',
      token_type: 'Bearer',
      expires_in: 900,
      user: {
        id: '01950000-0000-7000-8000-000000000010',
        display_name: 'Alice',
        email: 'alice@kinet.local',
        role: 'operator',
        avatar_style: 'emblem',
      },
      attachments: {
        enabled: false,
        max_bytes: 0,
        part_bytes: 0,
        single_upload_max_bytes: 0,
      },
    });
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('renders 3 switches for a requester response', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url === '/api/v1/notifications/preferences') {
        return jsonResponse(REQUESTER_PREFS);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(<NotificationPreferencesCard />);

    const switches = await screen.findAllByRole('switch');
    expect(switches).toHaveLength(3);
    expect(screen.getByRole('switch', { name: /ticket created/i }).getAttribute('aria-checked')).toBe('true');
    expect(screen.getByRole('switch', { name: /status changed/i }).getAttribute('aria-checked')).toBe('true');
    expect(screen.getByRole('switch', { name: /public comment/i }).getAttribute('aria-checked')).toBe('false');
    expect(screen.queryByText(/disabled by an administrator/i)).toBeNull();
  });

  it('renders 7 switches for an operator response', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url === '/api/v1/notifications/preferences') {
        return jsonResponse(OPERATOR_PREFS);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(<NotificationPreferencesCard />);

    const switches = await screen.findAllByRole('switch');
    expect(switches).toHaveLength(7);
    expect(screen.getByRole('switch', { name: /assigned to you/i })).toBeTruthy();
    expect(screen.getByRole('switch', { name: /group assigned/i })).toBeTruthy();
    expect(screen.getByRole('switch', { name: /internal note/i }).getAttribute('aria-checked')).toBe('false');
    expect(screen.getByRole('switch', { name: /priority escalated/i })).toBeTruthy();
  });

  it('shows an administrator-disabled info notice when email_delivery_enabled is false', async () => {
    globalThis.fetch = vi.fn(async () =>
      jsonResponse({
        ...REQUESTER_PREFS,
        email_delivery_enabled: false,
      }),
    ) as typeof fetch;

    render(<NotificationPreferencesCard />);

    await screen.findAllByRole('switch');
    const notice = screen.getByRole('status');
    expect(notice.textContent).toMatch(/disabled by an administrator/i);
  });

  it('sends PATCH /api/v1/notifications/preferences when toggling a switch and updates state', async () => {
    const patchBodies: unknown[] = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = (init?.method ?? 'GET').toUpperCase();
      if (url === '/api/v1/notifications/preferences' && method === 'GET') {
        return jsonResponse(REQUESTER_PREFS);
      }
      if (url === '/api/v1/notifications/preferences' && method === 'PATCH') {
        const body = JSON.parse(String(init?.body));
        patchBodies.push(body);
        return jsonResponse({
          email_delivery_enabled: true,
          items: REQUESTER_PREFS.items.map((item) =>
            item.notification_type === 'public_comment_added'
              ? { ...item, email_enabled: true }
              : item,
          ),
        });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(<NotificationPreferencesCard />);

    const publicCommentSwitch = await screen.findByRole('switch', { name: /public comment/i });
    expect(publicCommentSwitch.getAttribute('aria-checked')).toBe('false');

    fireEvent.click(publicCommentSwitch);

    await waitFor(() => {
      expect(patchBodies).toEqual([
        {
          items: [{ notification_type: 'public_comment_added', email_enabled: true }],
        },
      ]);
    });
    await waitFor(() => {
      expect(publicCommentSwitch.getAttribute('aria-checked')).toBe('true');
      expect(publicCommentSwitch.hasAttribute('disabled')).toBe(false);
    });
  });

  it('reverts the switch state and displays an error alert on PATCH failure', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = (init?.method ?? 'GET').toUpperCase();
      if (url === '/api/v1/notifications/preferences' && method === 'GET') {
        return jsonResponse(REQUESTER_PREFS);
      }
      if (url === '/api/v1/notifications/preferences' && method === 'PATCH') {
        return jsonResponse({ code: 'internal_error', message: 'Unable to save preference' }, 500);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(<NotificationPreferencesCard />);

    const statusSwitch = await screen.findByRole('switch', { name: /status changed/i });
    expect(statusSwitch.getAttribute('aria-checked')).toBe('true');

    fireEvent.click(statusSwitch);

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('Unable to save preference');
    expect(statusSwitch.getAttribute('aria-checked')).toBe('true');
  });

  it('renders a load error alert with retry when GET /api/v1/notifications/preferences fails', async () => {
    let attempts = 0;
    globalThis.fetch = vi.fn(async () => {
      attempts += 1;
      if (attempts === 1) {
        return jsonResponse({ code: 'service_unavailable', message: 'Preferences unavailable' }, 503);
      }
      return jsonResponse(REQUESTER_PREFS);
    }) as typeof fetch;

    render(<NotificationPreferencesCard />);

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('Preferences unavailable');

    fireEvent.click(screen.getByRole('button', { name: /retry/i }));

    expect(await screen.findAllByRole('switch')).toHaveLength(3);
    expect(screen.queryByRole('alert')).toBeNull();
  });
});
