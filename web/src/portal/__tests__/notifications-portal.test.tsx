import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AuthProvider } from '@/auth/AuthContext';
import { clearAuthSession, setAccessToken } from '@/shared/api';
import { DEFAULT_TICKET_SCHEMA } from '@/shared/ticketSchema';
import type {
  NotificationListResponse,
  NotificationRecord,
  PortalTicketRecord,
} from '@/shared/types';
import { emptyTicketList, jsonResponse } from '@/test-utils/apiResponse';
import PortalApp from '../PortalApp';

const REQUESTER_ID = '01950000-0000-7000-8000-000000000020';

const INQUIRY_TICKET: PortalTicketRecord<'inquiry'> = {
  id: '01950000-0000-7000-8000-000000000201',
  ticket_key: 'INQ-12',
  ticket_type: 'inquiry',
  title: 'VPN certificate renewal steps',
  description: 'How do I renew my client VPN certificate before expiry?',
  status: 'in_progress',
  priority: 'medium',
  requester_id: REQUESTER_ID,
  requester_email: 'alice@kinet.local',
  requester_name: 'Alice Requester',
  details: { category: 'vpn', channel: 'portal' },
  version: 2,
  is_archived: false,
  created_at: '2026-12-05T08:00:00Z',
  updated_at: '2026-12-05T09:00:00Z',
  closed_at: null,
};

const PORTAL_NOTIFICATION: NotificationRecord = {
  id: '01950000-0000-7000-8000-000000002001',
  ticket_id: INQUIRY_TICKET.id,
  path: `/portal/tickets/${INQUIRY_TICKET.id}`,
  actor_id: '01950000-0000-7000-8000-000000000010',
  notification_type: 'ticket_status_changed',
  title: 'INQ-12 status changed to In Progress',
  body: 'VPN certificate renewal steps',
  payload: {
    ticket_key: 'INQ-12',
    ticket_type: 'inquiry',
    ticket_title: 'VPN certificate renewal steps',
    from_status: 'new',
    to_status: 'in_progress',
  },
  read: false,
  created_at: '2026-12-21T15:00:00Z',
};

describe('Requester Portal notifications integration', () => {
  const originalFetch = globalThis.fetch;

  function installFetchMock(initialNotifications: NotificationRecord[]) {
    let records = initialNotifications.map((n) => ({ ...n }));
    const patchedIds: string[] = [];

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      const method = (init?.method ?? 'GET').toUpperCase();

      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({
          access_token: 'portal-test-token',
          token_type: 'Bearer',
          expires_in: 900,
          attachments: {
            enabled: false,
            max_bytes: 0,
            part_bytes: 0,
            single_upload_max_bytes: 0,
          },
          user: {
            id: REQUESTER_ID,
            display_name: 'Alice Requester',
            email: 'alice@kinet.local',
            role: 'requester',
          },
        });
      }

      if (url === '/api/v1/portal/schema' && method === 'GET') {
        return jsonResponse(DEFAULT_TICKET_SCHEMA);
      }

      if (url.startsWith('/api/v1/portal/tickets?') && method === 'GET') {
        return jsonResponse({ items: [INQUIRY_TICKET], total: 1, limit: 25, offset: 0 });
      }

      if (url === `/api/v1/portal/tickets/${INQUIRY_TICKET.id}` && method === 'GET') {
        return jsonResponse({ ticket: INQUIRY_TICKET });
      }

      if (url === `/api/v1/portal/tickets/${INQUIRY_TICKET.id}/participants?limit=1000&offset=0` && method === 'GET') {
        return jsonResponse({ items: [] });
      }

      if (url === '/api/v1/notifications/preferences' && method === 'GET') {
        return jsonResponse({
          email_delivery_enabled: true,
          items: [
            { notification_type: 'ticket_created', email_enabled: true },
            { notification_type: 'ticket_status_changed', email_enabled: true },
            { notification_type: 'public_comment_added', email_enabled: true },
            { notification_type: 'approval_requested', email_enabled: true },
          ],
        });
      }

      if (url.startsWith('/api/v1/notifications') && method === 'GET') {
        const parsed = new URL(url, 'http://localhost');
        const filters = parsed.searchParams.getAll('q');
        const unreadOnly = filters.includes('read:eq:false');
        const items = unreadOnly ? records.filter((n) => !n.read) : records;
        const unreadCount = records.filter((n) => !n.read).length;
        const response: NotificationListResponse = {
          items,
          total: items.length,
          unread_count: unreadCount,
          limit: Number(parsed.searchParams.get('limit') ?? 50),
          offset: Number(parsed.searchParams.get('offset') ?? 0),
        };
        return jsonResponse(response);
      }

      const patchMatch = url.match(/^\/api\/v1\/notifications\/([^/?]+)$/);
      if (patchMatch && method === 'PATCH') {
        const id = decodeURIComponent(patchMatch[1]);
        patchedIds.push(id);
        records = records.map((n) => (n.id === id ? { ...n, read: true } : n));
        const updated = records.find((n) => n.id === id);
        return jsonResponse(updated ?? { id, read: true });
      }

      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });

    globalThis.fetch = fetchMock as typeof fetch;
    return { fetchMock, patchedIds };
  }

  beforeEach(() => {
    vi.clearAllMocks();
    clearAuthSession();
    setAccessToken('portal-test-token');
    window.localStorage.clear();
    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      value: 'visible',
    });
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    window.localStorage.clear();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('displays unread badge in header bell, marks clicked notification read, and navigates to portal ticket detail', async () => {
    const { patchedIds } = installFetchMock([PORTAL_NOTIFICATION]);

    render(
      <MemoryRouter initialEntries={['/portal']}>
        <AuthProvider>
          <Routes>
            <Route path="/portal/*" element={<PortalApp />} />
          </Routes>
        </AuthProvider>
      </MemoryRouter>,
    );

    // 1. Header bell displays unread badge (1).
    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('1');
    });

    // 2. Clicking notification marks it read and navigates to /portal/tickets/{ticketId}.
    fireEvent.click(screen.getByTestId('notification-bell'));
    const panel = screen.getByTestId('notification-panel');
    fireEvent.click(
      within(panel).getByRole('button', { name: /INQ-12 status changed to In Progress/i }),
    );

    await waitFor(() => {
      expect(patchedIds).toContain(PORTAL_NOTIFICATION.id);
    });

    expect(
      await screen.findByRole('heading', { name: INQUIRY_TICKET.title }),
    ).toBeTruthy();
    expect(screen.queryByTestId('notification-bell-badge')).toBeNull();
  });

  it('opens the page the API gives for a notification', async () => {
    installFetchMock([
      {
        ...PORTAL_NOTIFICATION,
        notification_type: 'approval_requested',
        title: 'Your approval is requested on CHG-7',
        path: '/portal/approvals',
      },
    ]);

    render(
      <MemoryRouter initialEntries={['/portal']}>
        <AuthProvider>
          <Routes>
            <Route path="/portal/*" element={<PortalApp />} />
          </Routes>
        </AuthProvider>
      </MemoryRouter>,
    );

    await screen.findByTestId('notification-bell-badge');
    fireEvent.click(screen.getByTestId('notification-bell'));
    fireEvent.click(
      within(screen.getByTestId('notification-panel')).getByRole('button', {
        name: /your approval is requested on CHG-7/i,
      }),
    );

    expect(await screen.findByRole('heading', { name: /^my approvals$/i })).toBeTruthy();
  });

  it('navigates to /portal/notifications with Status changed type filter and returns to /portal via Back to My Tickets', async () => {
    installFetchMock([PORTAL_NOTIFICATION]);

    render(
      <MemoryRouter initialEntries={['/portal']}>
        <AuthProvider>
          <Routes>
            <Route path="/portal/*" element={<PortalApp />} />
          </Routes>
        </AuthProvider>
      </MemoryRouter>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('1');
    });

    // 3. Clicking View all notifications navigates to /portal/notifications.
    fireEvent.click(screen.getByTestId('notification-bell'));
    fireEvent.click(screen.getByTestId('notification-view-all'));

    const historyRegion = await screen.findByRole('region', { name: /^notifications$/i });
    expect(within(historyRegion).getByRole('heading', { name: /^notifications$/i })).toBeTruthy();

    // Type filter is scoped to the types the preferences API returns for the requester.
    fireEvent.click(screen.getByTestId('data-table-header-notification_type'));
    const typeFilterTrigger = screen.getByRole('combobox', { name: 'Filter Type' });
    fireEvent.click(typeFilterTrigger);
    const listbox = screen.getByRole('listbox');
    const getOptionLabels = () =>
      within(listbox)
        .getAllByRole('option')
        .map((opt) => opt.textContent?.trim());
    await waitFor(() => expect(getOptionLabels()).not.toContain('Assigned to you'));
    const optionLabels = getOptionLabels();
    expect(optionLabels).toContain('Ticket created');
    expect(optionLabels).toContain('Status changed');
    expect(optionLabels).toContain('Public comment');
    expect(optionLabels).toContain('Approval requested');
    expect(optionLabels).not.toContain('Group assigned');
    expect(optionLabels).not.toContain('Internal note');
    expect(optionLabels).not.toContain('Priority escalated');
    fireEvent.keyDown(listbox, { key: 'Escape' });
    fireEvent.keyDown(window, { key: 'Escape' });

    // Email Preferences button navigates to /portal/profile.
    fireEvent.click(within(historyRegion).getByRole('button', { name: /email preferences/i }));
    expect(await screen.findByRole('heading', { name: /^profile$/i })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: /back to my tickets/i }));
    expect(await screen.findByText('INQ-12')).toBeTruthy();
    expect(screen.queryByRole('region', { name: /^notifications$/i })).toBeNull();
  });
});
