import type { CommonPowerSyncDatabase } from '@powersync/web';
import { PowerSyncContext } from '@powersync/react';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '@/shared/api';
import { DEFAULT_TICKET_SCHEMA } from '@/shared/ticketSchema';
import {
  isWorkbenchRole,
  type CurrentUser,
  type NotificationListResponse,
  type NotificationRecord,
  type TicketRecord,
  type TicketType,
  type UserRecord,
} from '@/shared/types';
import { emptyTicketList, jsonResponse } from '@/test-utils/apiResponse';
import type { TicketTabSummary } from '../sync/queries';

const OPERATOR_USER: CurrentUser = {
  id: '01950000-0000-7000-8000-000000000010',
  display_name: 'Ops Alice',
  email: 'ops-alice@kinet.local',
  role: 'operator',
  is_active: true,
  avatar_style: 'emblem',
};

const ACTIVE_TICKET: TicketRecord<'incident'> = {
  id: '01950000-0000-7000-8000-000000000101',
  ticket_key: 'INC-101',
  ticket_type: 'incident',
  title: 'Checkout API 502 spike',
  description: 'Elevated 502 responses from edge proxy',
  status: 'in_progress',
  priority: 'urgent',
  requester_id: '01950000-0000-7000-8000-000000000020',
  requester_email: 'bob@example.com',
  requester_name: 'Bob Requester',
  assignee_id: OPERATOR_USER.id,
  assignee_group_id: null,
  details: { severity: 'sev1' },
  version: 2,
  is_archived: false,
  created_at: '2026-12-05T07:00:00Z',
  updated_at: '2026-12-05T08:00:00Z',
  closed_at: null,
};

const ARCHIVED_TICKET: TicketRecord<'incident'> = {
  id: '01950000-0000-7000-8000-000000000999',
  ticket_key: 'INC-999',
  ticket_type: 'incident',
  title: 'Archived edge outage',
  description: 'Historical edge outage details',
  status: 'closed',
  priority: 'high',
  requester_id: '01950000-0000-7000-8000-000000000020',
  requester_email: 'bob@example.com',
  requester_name: 'Bob Requester',
  assignee_id: OPERATOR_USER.id,
  assignee_group_id: null,
  details: { severity: 'sev2' },
  version: 5,
  is_archived: true,
  created_at: '2026-01-01T00:00:00Z',
  updated_at: '2026-01-02T00:00:00Z',
  closed_at: '2026-01-02T00:00:00Z',
};

const DIRECTORY_USERS: UserRecord[] = [
  {
    id: OPERATOR_USER.id,
    display_name: OPERATOR_USER.display_name,
    email: OPERATOR_USER.email,
    role: 'operator',
    is_active: true,
    avatar_style: 'emblem',
    updated_at: '2026-12-05T08:00:00Z',
  },
];

let storeActiveTickets: TicketRecord[] = [ACTIVE_TICKET];

vi.mock('../../auth/AuthContext', () => ({
  useAuth: () => ({
    user: OPERATOR_USER,
    logout: vi.fn(async () => undefined),
    refreshProfile: vi.fn(async () => OPERATOR_USER),
    updateAvatarStyle: vi.fn(async (style) => ({ ...OPERATOR_USER, avatar_style: style })),
    ensureFreshToken: vi.fn(async () => 'ops-token'),
  }),
}));

vi.mock('@powersync/react', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@powersync/react')>();
  return {
    ...actual,
    useStatus: () => ({
      connected: true,
      connecting: false,
      downloading: false,
      uploading: false,
    }),
  };
});

vi.mock('../sync/queries', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../sync/queries')>();
  return {
    ...actual,
    useTicketSchema: () => ({
      schema: DEFAULT_TICKET_SCHEMA,
      isSynced: true,
      isLoading: false,
    }),
    useActiveTickets: () => ({
      tickets: storeActiveTickets,
      total: storeActiveTickets.length,
      loadMore: () => {},
      isLoading: false,
    }),
    useActiveTicketCountsByType: () => {
      const countsByType: Record<TicketType, number> = {
        incident: 0,
        change_request: 0,
        inquiry: 0,
        problem: 0,
        release: 0,
        request: 0,
      };
      for (const ticket of storeActiveTickets) {
        countsByType[ticket.ticket_type] += 1;
      }
      return { total: storeActiveTickets.length, countsByType, isLoading: false };
    },
    useTicketSummariesByIds: (ids: readonly string[]) => {
      const summariesById = new Map<string, TicketTabSummary>();
      const idSet = new Set(ids);
      for (const ticket of storeActiveTickets) {
        if (idSet.has(ticket.id)) {
          summariesById.set(ticket.id, {
            id: ticket.id,
            ticket_key: ticket.ticket_key,
            ticket_type: ticket.ticket_type,
            title: ticket.title,
            status: ticket.status,
            priority: ticket.priority,
          });
        }
      }
      return { summariesById, isLoading: false };
    },
    useTicketDetail: (id: string | null) => ({
      ticket: id ? (storeActiveTickets.find((item) => item.id === id) ?? null) : null,
      comments: [],
      links: [],
      attachments: [],
      watchers: [],
      isLoading: false,
    }),
    useUserGroups: () => ({ groups: [], isLoading: false }),
    useTicketQueues: () => ({ queues: [], isLoading: false }),
    useTicketCounts: (filterSets: readonly unknown[]) => filterSets.map(() => 0),
    useUsersDirectory: () => ({
      users: DIRECTORY_USERS,
      usersById: new Map(DIRECTORY_USERS.map((u) => [u.id, u])),
      operators: DIRECTORY_USERS.filter((u) => isWorkbenchRole(u.role) && u.is_active),
      isLoading: false,
    }),
  };
});

import { OpsWorkspaceShell } from '../OpsApp';

function makeNotification(overrides: Partial<NotificationRecord> = {}): NotificationRecord {
  return {
    id: '01950000-0000-7000-8000-000000001001',
    ticket_id: ACTIVE_TICKET.id,
    path: `/ops/tickets/${ACTIVE_TICKET.id}`,
    actor_id: '01950000-0000-7000-8000-000000000011',
    notification_type: 'ticket_assigned',
    title: 'Assigned to INC-101',
    body: 'Checkout API 502 spike',
    payload: {
      ticket_key: 'INC-101',
      ticket_type: 'incident',
      ticket_title: 'Checkout API 502 spike',
    },
    read: false,
    created_at: '2026-12-21T15:00:00Z',
    ...overrides,
  };
}

function makeMockDb(): CommonPowerSyncDatabase {
  return {
    execute: vi.fn(async () => ({
      rowsAffected: 1,
      insertId: undefined,
      rows: { _array: [], length: 0, item: () => undefined },
    })),
    getAll: vi.fn(async () =>
      storeActiveTickets.map((t) => ({
        ...t,
        details: JSON.stringify(t.details ?? {}),
      })),
    ),
    getOptional: vi.fn(async (_sql: string, params?: unknown[]) => {
      const targetId = params?.[0];
      const match = storeActiveTickets.find((t) => t.id === targetId);
      return match ? { id: match.id } : null;
    }),
  } as unknown as CommonPowerSyncDatabase;
}

describe('Operator Workbench notifications integration', () => {
  const originalFetch = globalThis.fetch;

  const activeNotif = makeNotification({
    id: '01950000-0000-7000-8000-000000001001',
    ticket_id: ACTIVE_TICKET.id,
    notification_type: 'ticket_assigned',
    title: 'Assigned to INC-101',
    body: 'Checkout API 502 spike',
    read: false,
  });

  const archivedNotif = makeNotification({
    id: '01950000-0000-7000-8000-000000001002',
    ticket_id: ARCHIVED_TICKET.id,
    notification_type: 'ticket_status_changed',
    title: 'INC-999 status changed to Closed',
    body: 'Archived edge outage',
    payload: {
      ticket_key: 'INC-999',
      ticket_type: 'incident',
      ticket_title: 'Archived edge outage',
    },
    read: false,
  });

  function installFetchMock(initialNotifications: NotificationRecord[]) {
    let records = initialNotifications.map((n) => ({ ...n }));
    const patchedIds: string[] = [];
    const fetchedArchiveDetailIds: string[] = [];

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      const method = (init?.method ?? 'GET').toUpperCase();

      if (url === '/api/v1/notifications/preferences' && method === 'GET') {
        return jsonResponse({ email_delivery_enabled: true, items: [] });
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

      if (url.startsWith('/api/v1/tickets/search') && method === 'GET') {
        return jsonResponse({
          items: [ARCHIVED_TICKET],
          total: 1,
          limit: 25,
          offset: 0,
        });
      }

      if (url === `/api/v1/tickets/${ARCHIVED_TICKET.id}` && method === 'GET') {
        fetchedArchiveDetailIds.push(ARCHIVED_TICKET.id);
        return jsonResponse({
          ticket: ARCHIVED_TICKET,
        });
      }

      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });

    globalThis.fetch = fetchMock as typeof fetch;
    return { fetchMock, patchedIds, fetchedArchiveDetailIds };
  }

  beforeEach(() => {
    vi.clearAllMocks();
    clearAuthSession();
    setAccessToken('ops-token');
    storeActiveTickets = [ACTIVE_TICKET];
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

  it('displays unread count in header bell and sidebar History section, and opens active ticket notification in a detail tab', async () => {
    const { patchedIds } = installFetchMock([activeNotif, archivedNotif]);

    render(
      <MemoryRouter>
        <PowerSyncContext.Provider value={makeMockDb()}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    // 1. Header bell shows unread badge (2) and sidebar History section shows NTF Notifications with count 2.
    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('2');
    });

    const sidebar = screen.getByRole('navigation', { name: /ticket types/i });
    const sidebarNotificationsBtn = within(sidebar).getByRole('button', {
      name: /NTF.*Notifications.*2/i,
    });
    expect(sidebarNotificationsBtn).toBeTruthy();

    // 2. Clicking an active ticket notification marks it read and opens the ticket in a Ticket Detail tab.
    fireEvent.click(screen.getByTestId('notification-bell'));
    const panel = screen.getByTestId('notification-panel');
    fireEvent.click(within(panel).getByRole('button', { name: /Assigned to INC-101/i }));

    await waitFor(() => {
      expect(patchedIds).toContain(activeNotif.id);
    });

    const tablist = screen.getByRole('tablist', { name: /open workspace views/i });
    expect(
      within(tablist)
        .getByRole('tab', { name: /INC-101.*Checkout API 502 spike/i })
        .getAttribute('aria-selected'),
    ).toBe('true');
    expect(screen.getByTestId('notification-bell-badge').textContent).toBe('1');
  });

  it('opens an archived ticket notification in Archive Search and fetches its read-only detail pane', async () => {
    const { patchedIds, fetchedArchiveDetailIds } = installFetchMock([activeNotif, archivedNotif]);

    render(
      <MemoryRouter>
        <PowerSyncContext.Provider value={makeMockDb()}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('2');
    });

    fireEvent.click(screen.getByTestId('notification-bell'));
    const panel = screen.getByTestId('notification-panel');
    fireEvent.click(
      within(panel).getByRole('button', { name: /INC-999 status changed to Closed/i }),
    );

    await waitFor(() => {
      expect(patchedIds).toContain(archivedNotif.id);
      expect(fetchedArchiveDetailIds).toContain(ARCHIVED_TICKET.id);
    });

    expect(
      await screen.findByRole('heading', { name: /archive & full history search/i }),
    ).toBeTruthy();
    expect(await screen.findByText('Historical edge outage details')).toBeTruthy();
    expect(screen.getByRole('button', { name: /reopen ticket/i })).toBeTruthy();
    expect(fetchedArchiveDetailIds).toEqual([ARCHIVED_TICKET.id]);

    // Clicking the same archived ticket notification a second time from NotificationHistoryView
    // re-triggers GET /api/v1/tickets/{archivedId} via the monotonic request counter.
    const sidebar = screen.getByRole('navigation', { name: /ticket types/i });
    fireEvent.click(within(sidebar).getByRole('button', { name: /NTF.*Notifications/i }));
    const historyRegion = await screen.findByRole('region', { name: /^notifications$/i });
    fireEvent.click(
      await within(historyRegion).findByRole('button', {
        name: /INC-999 status changed to Closed/i,
      }),
    );

    await waitFor(() => {
      expect(fetchedArchiveDetailIds).toEqual([ARCHIVED_TICKET.id, ARCHIVED_TICKET.id]);
    });
    expect(
      await screen.findByRole('heading', { name: /archive & full history search/i }),
    ).toBeTruthy();
  });

  it('resolves an active ticket via local SQLite db.getOptional when not in the current filtered list', async () => {
    const filteredOutTicket: TicketRecord<'problem'> = {
      id: '01950000-0000-7000-8000-000000000505',
      ticket_key: 'PRB-505',
      ticket_type: 'problem',
      title: 'Background worker memory leak',
      description: 'Memory grows steadily over 24h',
      status: 'investigating',
      priority: 'high',
      requester_id: '01950000-0000-7000-8000-000000000020',
      requester_email: 'bob@example.com',
      requester_name: 'Bob Requester',
      assignee_id: OPERATOR_USER.id,
      assignee_group_id: null,
      details: {},
      version: 1,
      is_archived: false,
      created_at: '2026-12-05T07:00:00Z',
      updated_at: '2026-12-05T08:00:00Z',
      closed_at: null,
    };

    const sqliteOnlyNotif = makeNotification({
      id: '01950000-0000-7000-8000-000000001005',
      ticket_id: filteredOutTicket.id,
      notification_type: 'ticket_group_assigned',
      title: 'PRB-505 assigned to SRE',
      body: 'Background worker memory leak',
      payload: {
        ticket_key: 'PRB-505',
        ticket_type: 'problem',
        ticket_title: 'Background worker memory leak',
      },
      read: false,
    });

    const { fetchedArchiveDetailIds } = installFetchMock([sqliteOnlyNotif]);
    const db = makeMockDb();
    const getOptional = vi.fn(async (_sql: string, params?: unknown[]) =>
      params?.[0] === filteredOutTicket.id ? { id: filteredOutTicket.id } : null,
    );
    (db as unknown as { getOptional: typeof getOptional }).getOptional = getOptional;

    render(
      <MemoryRouter>
        <PowerSyncContext.Provider value={db}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('1');
    });

    fireEvent.click(screen.getByTestId('notification-bell'));
    const panel = screen.getByTestId('notification-panel');
    fireEvent.click(within(panel).getByRole('button', { name: /PRB-505 assigned to SRE/i }));

    await waitFor(() => {
      expect(getOptional).toHaveBeenCalledWith('SELECT id FROM tickets WHERE id = ?', [
        filteredOutTicket.id,
      ]);
      const tablist = screen.getByRole('tablist', { name: /open workspace views/i });
      expect(within(tablist).getAllByRole('tab')).toHaveLength(2);
    });

    // Must NOT fall back to Archive Search when found in local SQLite.
    expect(screen.queryByRole('heading', { name: /archive & full history search/i })).toBeNull();
    expect(fetchedArchiveDetailIds).toEqual([]);
  });

  it('opens NotificationHistoryView from View all notifications and sidebar with all 3 operator types and returns to Active Queue', async () => {
    installFetchMock([activeNotif, archivedNotif]);

    render(
      <MemoryRouter>
        <PowerSyncContext.Provider value={makeMockDb()}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('2');
    });

    // Open via bell dropdown "View all notifications".
    fireEvent.click(screen.getByTestId('notification-bell'));
    fireEvent.click(screen.getByTestId('notification-view-all'));

    const historyRegion = await screen.findByRole('region', { name: /^notifications$/i });
    expect(within(historyRegion).getByRole('heading', { name: /^notifications$/i })).toBeTruthy();

    // Sidebar Notifications button is active.
    const sidebar = screen.getByRole('navigation', { name: /ticket types/i });
    expect(
      within(sidebar)
        .getByRole('button', { name: /NTF.*Notifications/i })
        .getAttribute('aria-current'),
    ).toBe('page');

    // Type column filter exposes all 7 operator notification types.
    fireEvent.click(screen.getByTestId('data-table-header-notification_type'));
    const typeFilterTrigger = screen.getByRole('combobox', { name: 'Filter Type' });
    fireEvent.click(typeFilterTrigger);
    const listbox = screen.getByRole('listbox');
    const optionLabels = within(listbox)
      .getAllByRole('option')
      .map((opt) => opt.textContent?.trim());
    expect(optionLabels).toContain('Ticket created');
    expect(optionLabels).toContain('Assigned to you');
    expect(optionLabels).toContain('Group assigned');
    expect(optionLabels).toContain('Status changed');
    expect(optionLabels).toContain('Public comment');
    expect(optionLabels).toContain('Internal note');
    expect(optionLabels).toContain('Priority escalated');
    fireEvent.keyDown(listbox, { key: 'Escape' });
    fireEvent.keyDown(window, { key: 'Escape' });

    // Clicking Email Preferences opens ProfileView.
    fireEvent.click(within(historyRegion).getByRole('button', { name: /email preferences/i }));
    expect(await screen.findByRole('heading', { name: /^profile$/i })).toBeTruthy();

    // Clicking Back to Active Queue returns to tickets.
    fireEvent.click(screen.getByRole('button', { name: /back to active queue/i }));
    expect(screen.queryByRole('region', { name: /^notifications$/i })).toBeNull();
    expect(screen.getByRole('tablist', { name: /open workspace views/i })).toBeTruthy();

    // Clicking sidebar Notifications opens NotificationHistoryView again.
    fireEvent.click(within(sidebar).getByRole('button', { name: /NTF.*Notifications/i }));
    expect(await screen.findByRole('region', { name: /^notifications$/i })).toBeTruthy();
  });

  it('suppresses single-key c shortcut while the notification bell dropdown dialog is open', async () => {
    installFetchMock([activeNotif]);

    render(
      <MemoryRouter>
        <PowerSyncContext.Provider value={makeMockDb()}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('1');
    });

    fireEvent.click(screen.getByTestId('notification-bell'));
    expect(screen.getByTestId('notification-panel').getAttribute('role')).toBe('dialog');

    fireEvent.keyDown(document.body, { key: 'c' });
    expect(screen.queryByRole('dialog', { name: /new ticket/i })).toBeNull();
    expect(screen.queryByRole('heading', { name: /create new ticket/i })).toBeNull();
  });

  it('ignores stale db.getOptional settlement when a newer notification click already navigated', async () => {
    const { fetchedArchiveDetailIds } = installFetchMock([archivedNotif, activeNotif]);

    let resolveArchivedLookup!: (row: { id: string } | null) => void;
    const archivedLookupPromise = new Promise<{ id: string } | null>((resolve) => {
      resolveArchivedLookup = resolve;
    });

    const db = makeMockDb();
    const getOptional = vi.fn((_sql: string, params?: unknown[]) => {
      if (params?.[0] === ARCHIVED_TICKET.id) {
        return archivedLookupPromise;
      }
      return Promise.resolve(null);
    });
    (db as unknown as { getOptional: typeof getOptional }).getOptional = getOptional;

    render(
      <MemoryRouter>
        <PowerSyncContext.Provider value={db}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('notification-bell-badge').textContent).toBe('2');
    });

    // Open NotificationHistoryView so both rows remain visible and clickable concurrently.
    const sidebar = screen.getByRole('navigation', { name: /ticket types/i });
    fireEvent.click(within(sidebar).getByRole('button', { name: /NTF.*Notifications/i }));
    const historyRegion = await screen.findByRole('region', { name: /^notifications$/i });

    const archivedRowBtn = await within(historyRegion).findByRole('button', {
      name: /INC-999 status changed to Closed/i,
    });
    const activeRowBtn = within(historyRegion).getByRole('button', {
      name: /Assigned to INC-101/i,
    });

    // Click archived Notification A (in-flight db.getOptional), then immediately click active Notification B.
    fireEvent.click(archivedRowBtn);
    expect(getOptional).toHaveBeenCalledWith('SELECT id FROM tickets WHERE id = ?', [
      ARCHIVED_TICKET.id,
    ]);

    fireEvent.click(activeRowBtn);

    const tablist = screen.getByRole('tablist', { name: /open workspace views/i });
    expect(
      within(tablist)
        .getByRole('tab', { name: /INC-101.*Checkout API 502 spike/i })
        .getAttribute('aria-selected'),
    ).toBe('true');

    // Now settle Notification A's delayed lookup as not-found (archived).
    await act(async () => {
      resolveArchivedLookup(null);
      await Promise.resolve();
    });

    // Notification A's stale settlement must NOT switch to Archive Search or clobber Notification B's tab.
    expect(screen.queryByRole('heading', { name: /archive & full history search/i })).toBeNull();
    expect(fetchedArchiveDetailIds).toEqual([]);
    expect(
      within(screen.getByRole('tablist', { name: /open workspace views/i }))
        .getByRole('tab', { name: /INC-101.*Checkout API 502 spike/i })
        .getAttribute('aria-selected'),
    ).toBe('true');
  });
});
