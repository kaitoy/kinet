import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { applyAuthSession, clearAuthSession } from '@/shared/api';
import type { NotificationListResponse, NotificationRecord } from '@/shared/types';
import { jsonResponse } from '@/test-utils/apiResponse';
import { NotificationBell } from '../NotificationBell';
import { NotificationHistoryView } from '../NotificationHistoryView';
import { NotificationsProvider } from '../NotificationsContext';

function makeNotification(overrides: Partial<NotificationRecord> = {}): NotificationRecord {
  return {
    id: '01950000-0000-7000-8000-000000000001',
    ticket_id: '01950000-0000-7000-8000-000000000101',
    path: '/ops/tickets/01950000-0000-7000-8000-000000000101',
    actor_id: '01950000-0000-7000-8000-000000000010',
    notification_type: 'ticket_assigned',
    title: 'Assigned to INC-000001',
    body: 'Database connection pool exhausted',
    payload: {
      ticket_key: 'INC-000001',
      ticket_type: 'incident',
      ticket_title: 'Database connection pool exhausted',
    },
    read: false,
    created_at: '2026-12-21T15:00:00Z',
    ...overrides,
  };
}

function makeListResponse(
  items: NotificationRecord[],
  overrides: Partial<NotificationListResponse> = {},
): NotificationListResponse {
  return {
    items,
    total: overrides.total ?? items.length,
    unread_count: overrides.unread_count ?? items.filter((item) => !item.read).length,
    limit: overrides.limit ?? 20,
    offset: overrides.offset ?? 0,
  };
}

beforeEach(() => {
  window.localStorage.clear();
  applyAuthSession({
    access_token: 'test-token',
    token_type: 'Bearer',
    expires_in: 900,
    user: {
      id: 'user-a',
      display_name: 'Alice',
      email: 'alice@example.com',
      role: 'operator',
      avatar_style: 'emblem',
    },
    attachments: {
      enabled: true,
      max_bytes: 1024,
      part_bytes: 512,
      single_upload_max_bytes: 1024,
    },
  });
  Object.defineProperty(document, 'visibilityState', {
    configurable: true,
    value: 'visible',
  });
});

afterEach(() => {
  cleanup();
  clearAuthSession();
  window.localStorage.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe('NotificationBell and NotificationPanel', () => {
  it('renders no badge at 0 unread, numeric badge at 3, and 99+ at 120 with matching aria-label', async () => {
    const n1 = makeNotification({ id: 'n-1' });
    const n2 = makeNotification({ id: 'n-2' });
    const n3 = makeNotification({ id: 'n-3' });

    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(jsonResponse(makeListResponse([], { unread_count: 0, limit: 50 })))
      .mockResolvedValueOnce(
        jsonResponse(makeListResponse([n1, n2, n3], { unread_count: 3, limit: 50 })),
      )
      .mockResolvedValueOnce(
        jsonResponse(makeListResponse([n1, n2, n3], { unread_count: 120, limit: 50 })),
      );
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    const { rerender } = render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <NotificationBell onOpenTicket={vi.fn()} onOpenHistory={vi.fn()} />
      </NotificationsProvider>,
    );

    await waitFor(() => {
      expect(fetchMock).toHaveBeenCalledTimes(1);
    });
    let bell = screen.getByTestId('notification-bell');
    expect(bell.getAttribute('aria-label')).toBe('Notifications');
    expect(screen.queryByTestId('notification-bell-badge')).toBeNull();

    // Switch userId to trigger a fresh unread fetch returning 3 unread.
    rerender(
      <NotificationsProvider userId="user-b" pollRandom={() => 0}>
        <NotificationBell onOpenTicket={vi.fn()} onOpenHistory={vi.fn()} />
      </NotificationsProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('3');
    });
    bell = screen.getByTestId('notification-bell');
    expect(bell.getAttribute('aria-label')).toBe('Notifications (3 unread)');
    expect(screen.getByTestId('notification-bell-badge').getAttribute('aria-hidden')).toBe('true');

    // Switch userId to trigger a fresh unread fetch returning 120 unread.
    rerender(
      <NotificationsProvider userId="user-c" pollRandom={() => 0}>
        <NotificationBell onOpenTicket={vi.fn()} onOpenHistory={vi.fn()} />
      </NotificationsProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('99+');
    });
    bell = screen.getByTestId('notification-bell');
    expect(bell.getAttribute('aria-label')).toBe('Notifications (120 unread)');
  });

  it('opens a portaled z-50 dialog panel with unread items, Mark all read, View all notifications, and zero delete buttons', async () => {
    const n1 = makeNotification({ id: 'n-1', title: 'Assigned to INC-000001' });
    const n2 = makeNotification({
      id: 'n-2',
      title: 'Assigned to Group: Core Ops',
      body: 'Payment timeout spike',
      notification_type: 'ticket_group_assigned',
    });

    const fetchMock = vi.fn(async () =>
      jsonResponse(makeListResponse([n1, n2], { unread_count: 2, limit: 50 })),
    );
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <NotificationBell onOpenTicket={vi.fn()} onOpenHistory={vi.fn()} />
      </NotificationsProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('2');
    });

    const bell = screen.getByTestId('notification-bell');
    expect(bell.getAttribute('aria-haspopup')).toBe('dialog');
    expect(bell.getAttribute('aria-expanded')).toBe('false');

    fireEvent.click(bell);

    const panel = screen.getByTestId('notification-panel');
    expect(bell.getAttribute('aria-expanded')).toBe('true');
    expect(panel.getAttribute('role')).toBe('dialog');
    expect(panel.getAttribute('aria-label')).toBe('Notifications');
    expect(panel.className).toContain('z-50');
    expect(panel.parentElement).toBe(document.body);

    const items = within(panel).getAllByTestId('notification-item');
    expect(items).toHaveLength(2);
    expect(within(panel).getByText('Assigned to INC-000001')).toBeTruthy();
    expect(within(panel).getByText('Assigned to Group: Core Ops')).toBeTruthy();
    expect(within(panel).getByTestId('notification-mark-all-read')).toBeTruthy();
    expect(within(panel).getByTestId('notification-view-all')).toBeTruthy();

    // No delete button anywhere inside the dropdown panel.
    expect(within(panel).queryByRole('button', { name: /delete/i })).toBeNull();
    expect(within(panel).queryByTestId('history-delete')).toBeNull();
  });

  it('marks read, closes panel, and calls onOpenTicket when clicking a notification row', async () => {
    const n1 = makeNotification({ id: 'n-1', title: 'Assigned to INC-000001' });
    const onOpenTicket = vi.fn();

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      if (method === 'GET') {
        return jsonResponse(makeListResponse([n1], { unread_count: 1, limit: 50 }));
      }
      if (method === 'PATCH' && url === '/api/v1/notifications/n-1') {
        return jsonResponse({ ...n1, read: true });
      }
      throw new Error(`Unexpected fetch: ${method} ${url}`);
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <NotificationBell onOpenTicket={onOpenTicket} onOpenHistory={vi.fn()} />
      </NotificationsProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('1');
    });

    fireEvent.click(screen.getByTestId('notification-bell'));
    const panel = screen.getByTestId('notification-panel');
    const rowButton = within(panel).getByRole('button', { name: /Assigned to INC-000001/i });
    fireEvent.click(rowButton);

    expect(screen.queryByTestId('notification-panel')).toBeNull();
    expect(onOpenTicket).toHaveBeenCalledTimes(1);
    expect(onOpenTicket).toHaveBeenCalledWith(n1);

    await waitFor(() => {
      const patchCall = fetchMock.mock.calls.find(
        ([url, init]) => url === '/api/v1/notifications/n-1' && init?.method === 'PATCH',
      );
      expect(patchCall).toBeTruthy();
      expect(JSON.parse(String(patchCall?.[1]?.body))).toEqual({ read: true });
    });
    expect(screen.queryByTestId('notification-bell-badge')).toBeNull();
  });

  it('removes row and keeps panel open without calling onOpenTicket when clicking per-row Mark as read', async () => {
    const n1 = makeNotification({ id: 'n-1', title: 'First unread' });
    const n2 = makeNotification({ id: 'n-2', title: 'Second unread' });
    const onOpenTicket = vi.fn();

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      if (method === 'GET') {
        return jsonResponse(makeListResponse([n1, n2], { unread_count: 2, limit: 50 }));
      }
      if (method === 'PATCH' && url === '/api/v1/notifications/n-1') {
        return jsonResponse({ ...n1, read: true });
      }
      if (method === 'POST' && url === '/api/v1/notifications/read-all') {
        return jsonResponse({ updated_count: 1 });
      }
      throw new Error(`Unexpected fetch: ${method} ${url}`);
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <NotificationBell onOpenTicket={onOpenTicket} onOpenHistory={vi.fn()} />
      </NotificationsProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('2');
    });

    fireEvent.click(screen.getByTestId('notification-bell'));
    const panel = screen.getByTestId('notification-panel');
    const markButtons = within(panel).getAllByTestId('notification-mark-read');
    fireEvent.click(markButtons[0]);

    // Panel stays open, row disappears immediately, onOpenTicket is not called.
    expect(screen.getByTestId('notification-panel')).toBeTruthy();
    expect(within(panel).queryByText('First unread')).toBeNull();
    expect(within(panel).getByText('Second unread')).toBeTruthy();
    expect(onOpenTicket).not.toHaveBeenCalled();

    await waitFor(() => {
      const patchCall = fetchMock.mock.calls.find(
        ([url, init]) => url === '/api/v1/notifications/n-1' && init?.method === 'PATCH',
      );
      expect(patchCall).toBeTruthy();
    });

    // Clicking Mark all read clears remaining unread items and shows empty state.
    fireEvent.click(within(panel).getByTestId('notification-mark-all-read'));
    expect(within(panel).getByText('No unread notifications')).toBeTruthy();
    expect(within(panel).queryByTestId('notification-mark-all-read')).toBeNull();
  });

  it('closes on Escape (restoring focus to bell), outside click, and View all notifications', async () => {
    const onOpenHistory = vi.fn();
    const fetchMock = vi.fn(async () =>
      jsonResponse(makeListResponse([], { unread_count: 0, limit: 50 })),
    );
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    render(
      <div>
        <button type="button" data-testid="outside-el">
          Outside
        </button>
        <NotificationsProvider userId="user-a" pollRandom={() => 0}>
          <NotificationBell onOpenTicket={vi.fn()} onOpenHistory={onOpenHistory} />
        </NotificationsProvider>
      </div>,
    );

    await waitFor(() => {
      expect(fetchMock).toHaveBeenCalledTimes(1);
    });

    const bell = screen.getByTestId('notification-bell');

    // Open -> Escape closes and restores focus to bell button.
    fireEvent.click(bell);
    expect(screen.getByTestId('notification-panel')).toBeTruthy();
    expect(screen.getByText('No unread notifications')).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByTestId('notification-panel')).toBeNull();
    expect(document.activeElement).toBe(bell);

    // Open -> outside pointerdown closes panel.
    fireEvent.click(bell);
    expect(screen.getByTestId('notification-panel')).toBeTruthy();
    fireEvent.pointerDown(screen.getByTestId('outside-el'));
    expect(screen.queryByTestId('notification-panel')).toBeNull();

    // Open -> clicking View all notifications closes panel and calls onOpenHistory.
    fireEvent.click(bell);
    fireEvent.click(screen.getByTestId('notification-view-all'));
    expect(screen.queryByTestId('notification-panel')).toBeNull();
    expect(onOpenHistory).toHaveBeenCalledTimes(1);
  });

  it('keeps Tab and Shift+Tab focus trapped inside the panel after marking a focused item read', async () => {
    const n1 = makeNotification({ id: 'n-1', title: 'First unread' });
    const n2 = makeNotification({ id: 'n-2', title: 'Second unread' });

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      if (method === 'GET') {
        return jsonResponse(makeListResponse([n1, n2], { unread_count: 2, limit: 50 }));
      }
      if (method === 'PATCH' && url === '/api/v1/notifications/n-1') {
        return jsonResponse({ ...n1, read: true });
      }
      throw new Error(`Unexpected fetch: ${method} ${url}`);
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    render(
      <div>
        <button type="button" data-testid="outside-btn">
          Outside control
        </button>
        <NotificationsProvider userId="user-a" pollRandom={() => 0}>
          <NotificationBell onOpenTicket={vi.fn()} onOpenHistory={vi.fn()} />
        </NotificationsProvider>
      </div>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('2');
    });

    fireEvent.click(screen.getByTestId('notification-bell'));
    const panel = screen.getByTestId('notification-panel');
    const markReadBtns = within(panel).getAllByTestId('notification-mark-read');

    // Focus the first row's Mark as read button and activate it, removing that button from the DOM.
    markReadBtns[0].focus();
    expect(document.activeElement).toBe(markReadBtns[0]);
    fireEvent.click(markReadBtns[0]);

    // Focus remains contained inside the dialog (not escaped to outside page).
    expect(panel.contains(document.activeElement)).toBe(true);

    // Tab moves to the first focusable control inside the panel.
    fireEvent.keyDown(window, { key: 'Tab' });
    expect(panel.contains(document.activeElement)).toBe(true);
    expect(document.activeElement).toBe(within(panel).getByTestId('notification-mark-all-read'));

    // Even if focus somehow drops to document.body while open, Tab / Shift+Tab still traps inside.
    (document.activeElement as HTMLElement).blur();
    expect(panel.contains(document.activeElement)).toBe(false);

    fireEvent.keyDown(window, { key: 'Shift', shiftKey: true });
    fireEvent.keyDown(window, { key: 'Tab', shiftKey: true });
    expect(panel.contains(document.activeElement)).toBe(true);
    expect(document.activeElement).toBe(within(panel).getByTestId('notification-view-all'));

    (document.activeElement as HTMLElement).blur();
    fireEvent.keyDown(window, { key: 'Tab' });
    expect(panel.contains(document.activeElement)).toBe(true);
    expect(document.activeElement).toBe(within(panel).getByTestId('notification-mark-all-read'));
  });
});

describe('NotificationHistoryView', () => {
  const OPS_TYPES = ['ticket_assigned', 'ticket_group_assigned', 'ticket_status_changed'] as const;

  it('loads default history query, renders columns, and re-queries with s=/q= resetting offset to 0', async () => {
    const n1 = makeNotification({
      id: 'n-1',
      title: 'Assigned to INC-000001',
      notification_type: 'ticket_assigned',
      read: false,
    });
    const n2 = makeNotification({
      id: 'n-2',
      title: 'Status changed on REQ-000002',
      body: 'Moved to in_progress',
      notification_type: 'ticket_status_changed',
      read: true,
    });

    const requestedUrls: string[] = [];
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      requestedUrls.push(url);
      if (url.includes('limit=50')) {
        return jsonResponse(makeListResponse([n1], { unread_count: 1, limit: 50 }));
      }
      const parsed = new URL(url, 'http://localhost');
      const offset = Number(parsed.searchParams.get('offset') ?? '0');
      return jsonResponse(
        makeListResponse([n1, n2], {
          total: 25,
          unread_count: 1,
          limit: 20,
          offset,
        }),
      );
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <NotificationHistoryView
          workspaceKey="ops"
          allowedTypes={OPS_TYPES}
          backLabel="Back to Tickets"
          onBack={vi.fn()}
          onOpenTicket={vi.fn()}
        />
      </NotificationsProvider>,
    );

    await waitFor(() => {
      expect(requestedUrls).toContain('/api/v1/notifications?limit=20&offset=0&s=-created_at');
    });

    // Verify all 5 column headers and rendered cell values (including ✓ and —).
    const table = screen.getByRole('table', { name: 'Notification history' });
    expect(within(table).getByText('Title')).toBeTruthy();
    expect(within(table).getByText('Type')).toBeTruthy();
    expect(within(table).getByText('Read')).toBeTruthy();
    expect(within(table).getByText('Created')).toBeTruthy();
    expect(within(table).getByText('Actions')).toBeTruthy();

    expect(within(table).getByText('Assigned to INC-000001')).toBeTruthy();
    expect(within(table).getByText('Assigned to you')).toBeTruthy();
    expect(within(table).getByText('Status changed')).toBeTruthy();
    expect(within(table).getByText('✓')).toBeTruthy();
    expect(within(table).getByText('—')).toBeTruthy();

    // Navigate to page 2 so we can verify sort & filter reset offset to 0.
    fireEvent.click(screen.getByRole('button', { name: 'Next' }));
    await waitFor(() => {
      expect(requestedUrls).toContain('/api/v1/notifications?limit=20&offset=20&s=-created_at');
    });

    // Sort by Title ascending -> resets offset to 0 and sends s=title.
    fireEvent.click(screen.getByTestId('data-table-header-title'));
    fireEvent.click(screen.getByRole('button', { name: 'Sort ascending' }));
    await waitFor(() => {
      expect(requestedUrls).toContain('/api/v1/notifications?limit=20&offset=0&s=title');
    });

    // Filter by Title text (debounced 250ms in TableHeaderMenu) -> q=title:like:INC.
    fireEvent.click(screen.getByTestId('data-table-header-title'));
    const titleFilter = screen.getByTestId('data-table-header-title-filter');
    fireEvent.change(titleFilter, { target: { value: 'INC' } });
    await waitFor(() => {
      expect(
        requestedUrls.some(
          (u) =>
            u.includes('offset=0') &&
            u.includes('s=title') &&
            u.includes('q=title%3Alike%3AINC'),
        ),
      ).toBe(true);
    });
    fireEvent.keyDown(window, { key: 'Escape' });

    // Filter by Type select -> q=notification_type:eq:ticket_assigned.
    fireEvent.click(screen.getByTestId('data-table-header-notification_type'));
    const typeDialog = screen.getByRole('dialog', { name: 'Type column menu' });
    fireEvent.click(within(typeDialog).getByRole('combobox', { name: 'Filter Type' }));
    const typeListbox = screen.getByRole('listbox');
    const assignedOption = within(typeListbox).getByRole('option', { name: 'Assigned to you' });
    fireEvent.pointerDown(assignedOption);
    fireEvent.click(assignedOption);
    await waitFor(() => {
      expect(
        requestedUrls.some((u) => u.includes('q=notification_type%3Aeq%3Aticket_assigned')),
      ).toBe(true);
    });
    fireEvent.keyDown(window, { key: 'Escape' });

    // Filter by Read select -> q=read:eq:false.
    fireEvent.click(screen.getByTestId('data-table-header-read'));
    const readDialog = screen.getByRole('dialog', { name: 'Read column menu' });
    fireEvent.click(within(readDialog).getByRole('combobox', { name: 'Filter Read' }));
    const readListbox = screen.getByRole('listbox');
    const noOption = within(readListbox).getByRole('option', { name: 'No' });
    fireEvent.pointerDown(noOption);
    fireEvent.click(noOption);
    await waitFor(() => {
      expect(requestedUrls.some((u) => u.includes('q=read%3Aeq%3Afalse'))).toBe(true);
    });
  });

  it('marks read on title click, syncs unreadCount with NotificationBell on per-row mark read, and deletes via AlertDialog', async () => {
    const n1 = makeNotification({ id: 'n-1', title: 'First unread', read: false });
    const n2 = makeNotification({ id: 'n-2', title: 'Second unread', read: false });
    const onOpenTicket = vi.fn();

    let serverRows = [n1, n2];
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (method === 'GET') {
        const unread = serverRows.filter((r) => !r.read);
        if (url.includes('limit=50')) {
          return jsonResponse(
            makeListResponse(unread, { unread_count: unread.length, limit: 50 }),
          );
        }
        return jsonResponse(
          makeListResponse(serverRows, {
            total: serverRows.length,
            unread_count: unread.length,
            limit: 20,
            offset: 0,
          }),
        );
      }

      if (method === 'PATCH' && url.startsWith('/api/v1/notifications/')) {
        const id = url.split('/').pop()!;
        serverRows = serverRows.map((r) => (r.id === id ? { ...r, read: true } : r));
        return jsonResponse(serverRows.find((r) => r.id === id)!);
      }

      if (method === 'DELETE' && url.startsWith('/api/v1/notifications/')) {
        const id = url.split('/').pop()!;
        serverRows = serverRows.filter((r) => r.id !== id);
        return jsonResponse(null, 204);
      }

      throw new Error(`Unexpected fetch: ${method} ${url}`);
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <NotificationBell onOpenTicket={onOpenTicket} onOpenHistory={vi.fn()} />
        <NotificationHistoryView
          workspaceKey="ops"
          allowedTypes={OPS_TYPES}
          backLabel="Back to Tickets"
          onBack={vi.fn()}
          onOpenTicket={onOpenTicket}
        />
      </NotificationsProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('2');
      expect(screen.getByText('First unread')).toBeTruthy();
    });

    // Clicking per-row Mark as read syncs unreadCount down to 1 on NotificationBell.
    const markReadBtns = screen.getAllByTestId('history-mark-read');
    fireEvent.click(markReadBtns[0]);
    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('1');
    });

    // Clicking second row's Title marks it read and calls onOpenTicket.
    fireEvent.click(screen.getByRole('button', { name: /Second unread/i }));
    expect(onOpenTicket).toHaveBeenCalledWith(expect.objectContaining({ id: 'n-2' }));
    await waitFor(() => {
      expect(screen.queryByTestId('notification-bell-badge')).toBeNull();
    });

    // Clicking Delete opens AlertDialog with title + irreversible warning; confirming sends DELETE.
    const deleteBtns = screen.getAllByTestId('history-delete');
    fireEvent.click(deleteBtns[0]);

    const alertDialog = screen.getByRole('alertdialog');
    expect(within(alertDialog).getByText('Delete notification?')).toBeTruthy();
    expect(within(alertDialog).getByText(/First unread/)).toBeTruthy();
    expect(within(alertDialog).getByText(/This action cannot be undone\./)).toBeTruthy();

    fireEvent.click(within(alertDialog).getByRole('button', { name: 'Delete' }));

    await waitFor(() => {
      expect(
        fetchMock.mock.calls.some(
          ([url, init]) => url === '/api/v1/notifications/n-1' && init?.method === 'DELETE',
        ),
      ).toBe(true);
    });
    await waitFor(() => {
      expect(screen.queryByRole('alertdialog')).toBeNull();
      expect(screen.queryByText('First unread')).toBeNull();
    });
  });

  it('steps back to page 1 (offset=0) when deleting the sole remaining row on page 2 (Review Focus #5)', async () => {
    const page1Items = Array.from({ length: 20 }, (_, idx) =>
      makeNotification({
        id: `n-${idx + 1}`,
        title: `Notification ${idx + 1}`,
        read: true,
      }),
    );
    const page2SoleRow = makeNotification({
      id: 'n-21',
      title: 'Sole page 2 notification',
      read: false,
    });

    let allRows = [...page1Items, page2SoleRow];
    const historyRequests: string[] = [];

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (method === 'GET') {
        const unread = allRows.filter((r) => !r.read);
        if (url.includes('limit=50')) {
          return jsonResponse(
            makeListResponse(unread, { unread_count: unread.length, limit: 50 }),
          );
        }
        historyRequests.push(url);
        const parsed = new URL(url, 'http://localhost');
        const offset = Number(parsed.searchParams.get('offset') ?? '0');
        const limit = Number(parsed.searchParams.get('limit') ?? '20');
        const slice = allRows.slice(offset, offset + limit);
        return jsonResponse(
          makeListResponse(slice, {
            total: allRows.length,
            unread_count: unread.length,
            limit,
            offset,
          }),
        );
      }

      if (method === 'DELETE' && url === '/api/v1/notifications/n-21') {
        allRows = allRows.filter((r) => r.id !== 'n-21');
        return jsonResponse(null, 204);
      }

      throw new Error(`Unexpected fetch: ${method} ${url}`);
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <NotificationBell onOpenTicket={vi.fn()} onOpenHistory={vi.fn()} />
        <NotificationHistoryView
          workspaceKey="ops"
          allowedTypes={OPS_TYPES}
          backLabel="Back to Tickets"
          onBack={vi.fn()}
          onOpenTicket={vi.fn()}
        />
      </NotificationsProvider>,
    );

    // Wait for page 1 to load (Showing 1–20 of 21).
    await waitFor(() => {
      expect(screen.getByText('Showing 1–20 of 21')).toBeTruthy();
    });

    // Navigate to page 2 (offset=20, 1 row returned, total=21).
    fireEvent.click(screen.getByRole('button', { name: 'Next' }));
    await waitFor(() => {
      expect(screen.getByText('Sole page 2 notification')).toBeTruthy();
      expect(screen.getByText('Showing 21–21 of 21')).toBeTruthy();
    });

    const requestsBeforeDelete = historyRequests.length;

    // Delete the sole row on page 2.
    fireEvent.click(screen.getByTestId('history-delete'));
    const alertDialog = screen.getByRole('alertdialog');
    fireEvent.click(within(alertDialog).getByRole('button', { name: 'Delete' }));

    // Must step back to offset=0 (page 1) and show 1–20 of 20 rather than an empty offset=20 page.
    await waitFor(() => {
      expect(screen.getByText('Showing 1–20 of 20')).toBeTruthy();
    });

    const postDeleteHistoryRequests = historyRequests.slice(requestsBeforeDelete);
    expect(postDeleteHistoryRequests).toEqual([
      '/api/v1/notifications?limit=20&offset=0&s=-created_at',
    ]);
    expect(screen.queryByTestId('notification-bell-badge')).toBeNull();
  });

  it('reloads history on external bell mutation, handles Refresh, and surfaces delete errors in an Alert', async () => {
    const n1 = makeNotification({ id: 'n-1', title: 'External sync test', read: false });
    let serverRows = [n1];
    let historyFetches = 0;

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (method === 'GET') {
        const unread = serverRows.filter((r) => !r.read);
        if (url.includes('limit=50')) {
          return jsonResponse(
            makeListResponse(unread, { unread_count: unread.length, limit: 50 }),
          );
        }
        historyFetches += 1;
        return jsonResponse(
          makeListResponse(serverRows, {
            total: serverRows.length,
            unread_count: unread.length,
            limit: 20,
            offset: 0,
          }),
        );
      }

      if (method === 'PATCH' && url === '/api/v1/notifications/n-1') {
        serverRows = serverRows.map((r) => (r.id === 'n-1' ? { ...r, read: true } : r));
        return jsonResponse(serverRows[0]);
      }

      if (method === 'DELETE' && url === '/api/v1/notifications/n-1') {
        return jsonResponse({ code: 'internal_error', message: 'Cannot delete right now' }, 500);
      }

      throw new Error(`Unexpected fetch: ${method} ${url}`);
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <NotificationBell onOpenTicket={vi.fn()} onOpenHistory={vi.fn()} />
        <NotificationHistoryView
          workspaceKey="portal"
          allowedTypes={['ticket_status_changed']}
          backLabel="Back to My Tickets"
          onBack={vi.fn()}
          onOpenTicket={vi.fn()}
        />
      </NotificationsProvider>,
    );

    await waitFor(() => {
      expect(screen.getByText('External sync test')).toBeTruthy();
      expect(historyFetches).toBe(1);
    });

    // Mark read from the bell panel -> history view reloads automatically.
    fireEvent.click(screen.getByTestId('notification-bell'));
    fireEvent.click(screen.getByTestId('notification-mark-read'));
    await waitFor(() => {
      expect(historyFetches).toBeGreaterThanOrEqual(2);
    });

    // Clicking Refresh re-fetches history.
    const countBeforeRefresh = historyFetches;
    fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
    await waitFor(() => {
      expect(historyFetches).toBeGreaterThan(countBeforeRefresh);
    });

    // Failed delete displays destructive Alert.
    fireEvent.click(screen.getByTestId('history-delete'));
    const alertDialog = screen.getByRole('alertdialog');
    fireEvent.click(within(alertDialog).getByRole('button', { name: 'Delete' }));
    await waitFor(() => {
      expect(screen.getByRole('alert').textContent).toContain('Cannot delete right now');
    });
  });

  it('resets offset to 0 and disables Previous when Mark all read empties filtered page 2 with total=0', async () => {
    const unreadRows = Array.from({ length: 21 }, (_, idx) =>
      makeNotification({
        id: `unread-${idx + 1}`,
        title: `Unread ${idx + 1}`,
        read: false,
      }),
    );

    let allRows = [...unreadRows];
    const historyRequests: string[] = [];

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (method === 'GET') {
        const unread = allRows.filter((r) => !r.read);
        if (url.includes('limit=50')) {
          return jsonResponse(
            makeListResponse(unread, { unread_count: unread.length, limit: 50 }),
          );
        }
        historyRequests.push(url);
        const parsed = new URL(url, 'http://localhost');
        const offset = Number(parsed.searchParams.get('offset') ?? '0');
        const limit = Number(parsed.searchParams.get('limit') ?? '20');
        const filters = parsed.searchParams.getAll('q');
        const filtered = filters.includes('read:eq:false') ? unread : allRows;
        const slice = filtered.slice(offset, offset + limit);
        return jsonResponse(
          makeListResponse(slice, {
            total: filtered.length,
            unread_count: unread.length,
            limit,
            offset,
          }),
        );
      }

      if (method === 'POST' && url === '/api/v1/notifications/read-all') {
        const updatedCount = allRows.filter((r) => !r.read).length;
        allRows = allRows.map((r) => ({ ...r, read: true }));
        return jsonResponse({ updated_count: updatedCount });
      }

      throw new Error(`Unexpected fetch: ${method} ${url}`);
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <NotificationHistoryView
          workspaceKey="ops"
          allowedTypes={OPS_TYPES}
          backLabel="Back to Tickets"
          onBack={vi.fn()}
          onOpenTicket={vi.fn()}
        />
      </NotificationsProvider>,
    );

    await waitFor(() => {
      expect(screen.getByText('Showing 1–20 of 21')).toBeTruthy();
    });

    // Filter Read = No.
    fireEvent.click(screen.getByTestId('data-table-header-read'));
    const readDialog = screen.getByRole('dialog', { name: 'Read column menu' });
    fireEvent.click(within(readDialog).getByRole('combobox', { name: 'Filter Read' }));
    const readListbox = screen.getByRole('listbox');
    const noOption = within(readListbox).getByRole('option', { name: 'No' });
    fireEvent.pointerDown(noOption);
    fireEvent.click(noOption);
    fireEvent.keyDown(window, { key: 'Escape' });

    await waitFor(() => {
      expect(
        historyRequests.some((u) => u.includes('offset=0') && u.includes('q=read%3Aeq%3Afalse')),
      ).toBe(true);
    });

    // Navigate to page 2 (offset=20).
    fireEvent.click(screen.getByRole('button', { name: 'Next' }));
    await waitFor(() => {
      expect(screen.getByText('Showing 21–21 of 21')).toBeTruthy();
    });
    expect(screen.getByRole('button', { name: 'Previous' }).hasAttribute('disabled')).toBe(false);

    const requestsBeforeMarkAll = historyRequests.length;

    // Clicking Mark all read empties the filtered list (total === 0).
    fireEvent.click(screen.getByRole('button', { name: 'Mark all read' }));

    await waitFor(() => {
      expect(screen.getByText('Showing 0–0 of 0')).toBeTruthy();
    });

    const postMarkAllRequests = historyRequests.slice(requestsBeforeMarkAll);
    expect(postMarkAllRequests.some((u) => u.includes('offset=0'))).toBe(true);
    expect(screen.getByRole('button', { name: 'Previous' }).hasAttribute('disabled')).toBe(true);
  });

  it('renders badges for all 7 notification types and invokes onOpenPreferences from header action', async () => {
    const allSevenTypes = [
      'ticket_created',
      'ticket_assigned',
      'ticket_group_assigned',
      'ticket_status_changed',
      'public_comment_added',
      'internal_comment_added',
      'priority_escalated',
    ] as const;

    const rows = allSevenTypes.map((notificationType, index) =>
      makeNotification({
        id: `n-7-${index}`,
        title: `Event ${notificationType}`,
        notification_type: notificationType,
        read: true,
      }),
    );

    const onOpenPreferences = vi.fn();
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('limit=50')) {
        return jsonResponse(makeListResponse([], { unread_count: 0, limit: 50 }));
      }
      return jsonResponse(makeListResponse(rows, { total: rows.length, unread_count: 0 }));
    }) as typeof fetch;

    render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <NotificationHistoryView
          workspaceKey="ops"
          allowedTypes={allSevenTypes}
          backLabel="Back to Tickets"
          onBack={vi.fn()}
          onOpenTicket={vi.fn()}
          onOpenPreferences={onOpenPreferences}
        />
      </NotificationsProvider>,
    );

    await waitFor(() => {
      expect(screen.getByText('Ticket created')).toBeTruthy();
    });
    expect(screen.getByText('Assigned to you')).toBeTruthy();
    expect(screen.getByText('Group assigned')).toBeTruthy();
    expect(screen.getByText('Status changed')).toBeTruthy();
    expect(screen.getByText('Public comment')).toBeTruthy();
    expect(screen.getByText('Internal note')).toBeTruthy();
    expect(screen.getByText('Priority escalated')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: /email preferences/i }));
    expect(onOpenPreferences).toHaveBeenCalledTimes(1);
  });
});
