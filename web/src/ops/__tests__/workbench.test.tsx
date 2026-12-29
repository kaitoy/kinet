import type { CommonPowerSyncDatabase } from '@powersync/web';
import { PowerSyncContext } from '@powersync/react';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { useEffect, useState } from 'react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { DEFAULT_TICKET_SCHEMA } from '../../shared/ticketSchema';
import type {
  CurrentUser,
  TicketQueueRecord,
  TicketRecord,
  TicketType,
  UserRecord,
} from '../../shared/types';
import { isWorkbenchRole } from '../../shared/types';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import type { TicketLinkWithPeer, TicketListFilters, TicketTabSummary } from '../sync/queries';

// Reactive in-memory store backing mocked query hooks so workbench integration tests
// verify real-time SQLite updates across sidebar counts, ticket list, tabs, and detail views.
const storeListeners = new Set<() => void>();
let storeTickets: TicketRecord[] = [];
let storeLinksByTicketId: Record<string, TicketLinkWithPeer[]> = {};
let storeUsers: UserRecord[] = [];
let storeQueues: TicketQueueRecord[] = [];
let storeWatchedTicketIds: string[] = [];
let mockAuthUser: CurrentUser = {
  id: '01950000-0000-7000-8000-000000000010',
  display_name: 'Ops Alice',
  email: 'ops-alice@kinet.local',
  role: 'operator',
  is_active: true,
  avatar_style: 'emblem',
};

function notifyStore() {
  for (const listener of storeListeners) {
    listener();
  }
}

function useStoreSnapshot() {
  const [, setTick] = useState(0);
  useEffect(() => {
    const listener = () => setTick((t) => t + 1);
    storeListeners.add(listener);
    return () => {
      storeListeners.delete(listener);
    };
  }, []);
}

vi.mock('../../auth/AuthContext', () => ({
  useAuth: () => ({
    user: mockAuthUser,
    logout: vi.fn(async () => undefined),
    refreshProfile: vi.fn(async () => mockAuthUser),
    updateAvatarStyle: vi.fn(async (style) => ({ ...mockAuthUser, avatar_style: style })),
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
    useActiveTickets: (filters: TicketListFilters = {}) => {
      useStoreSnapshot();
      const filtered = storeTickets.filter((ticket) => {
        if (filters.ticketType && filters.ticketType !== 'all' && ticket.ticket_type !== filters.ticketType) {
          return false;
        }
        if (filters.status && filters.status !== 'all' && ticket.status !== filters.status) {
          return false;
        }
        if (filters.priority && filters.priority !== 'all' && ticket.priority !== filters.priority) {
          return false;
        }
        if (filters.watcherId && !storeWatchedTicketIds.includes(ticket.id)) {
          return false;
        }
        if (filters.assigneeId === 'unassigned' && ticket.assignee_id !== null) {
          return false;
        }
        if (
          filters.assigneeId &&
          filters.assigneeId !== 'all' &&
          filters.assigneeId !== 'unassigned' &&
          ticket.assignee_id !== filters.assigneeId
        ) {
          return false;
        }
        const term = filters.search?.trim().toLowerCase();
        if (term) {
          const hay = `${ticket.ticket_key} ${ticket.title} ${ticket.description} ${ticket.requester_name ?? ''}`.toLowerCase();
          if (!hay.includes(term)) {
            return false;
          }
        }
        return true;
      });
      return { tickets: filtered, total: filtered.length, loadMore: () => {}, isLoading: false };
    },
    useActiveTicketCountsByType: () => {
      useStoreSnapshot();
      const countsByType: Record<TicketType, number> = {
        incident: 0,
        change_request: 0,
        inquiry: 0,
        problem: 0,
        release: 0,
        request: 0,
      };
      for (const ticket of storeTickets) {
        countsByType[ticket.ticket_type] += 1;
      }
      return {
        total: storeTickets.length,
        countsByType,
        isLoading: false,
      };
    },
    useTicketSummariesByIds: (ids: readonly string[]) => {
      useStoreSnapshot();
      const summariesById = new Map<string, TicketTabSummary>();
      const idSet = new Set(ids);
      for (const ticket of storeTickets) {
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
    useTicketDetail: (id: string | null) => {
      useStoreSnapshot();
      const ticket = id ? (storeTickets.find((item) => item.id === id) ?? null) : null;
      return {
        ticket,
        comments: [],
        links: id ? (storeLinksByTicketId[id] ?? []) : [],
        isLoading: false,
      };
    },
    useUserGroups: () => ({ groups: [], isLoading: false }),
    useTicketQueues: () => {
      useStoreSnapshot();
      return { queues: storeQueues, isLoading: false };
    },
    useTicketCounts: (filterSets: readonly unknown[]) => filterSets.map(() => 0),
    useUsersDirectory: () => {
      useStoreSnapshot();
      const usersById = new Map(storeUsers.map((u) => [u.id, u]));
      const operators = storeUsers.filter((u) => isWorkbenchRole(u.role) && u.is_active);
      return { users: storeUsers, usersById, operators, isLoading: false };
    },
  };
});

vi.mock('../sync/mutations', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../sync/mutations')>();
  return {
    ...actual,
    createTicketOptimistic: vi.fn(
      async (
        _db: Parameters<typeof actual.createTicketOptimistic>[0],
        input: Parameters<typeof actual.createTicketOptimistic>[1],
      ) => {
      const newId = '01950000-0000-7000-8000-000000000777';
      const prefixMap: Record<TicketType, string> = {
        incident: 'INC-',
        change_request: 'CHG-',
        inquiry: 'INQ-',
        problem: 'PRB-',
        release: 'REL-',
        request: 'REQ-',
      };
      const created: TicketRecord = {
        id: newId,
        ticket_key: `${prefixMap[input.ticket_type]}...`,
        ticket_type: input.ticket_type,
        title: input.title,
        description: input.description ?? '',
        status: (input.status ?? 'new') as TicketRecord['status'],
        priority: input.priority ?? 'medium',
        requester_id: input.requester_id ?? null,
        requester_email: input.requester_email ?? null,
        requester_name: input.requester_name ?? null,
        assignee_id: input.assignee_id ?? null,
        assignee_group_id: null,
        details: (input.details ?? {}) as TicketRecord['details'],
        version: 1,
        is_archived: false,
        created_at: '2026-12-06T01:00:00Z',
        updated_at: '2026-12-06T01:00:00Z',
        closed_at: null,
      };
      storeTickets = [created, ...storeTickets];
      notifyStore();
      return newId;
    }),
  };
});

import { OpsWorkspaceShell } from '../OpsApp';
import { emptyTicketList, jsonResponse } from '@/test-utils/apiResponse';
import { selectRadixOption } from '@/test-utils/radix';


function makeTicket<T extends TicketType>(
  ticketType: T,
  overrides: Partial<TicketRecord<T>> & { id: string; ticket_key: string; title: string; status: TicketRecord<T>['status'] },
): TicketRecord<T> {
  return {
    description: 'Detailed ticket body',
    priority: 'high',
    requester_id: '01950000-0000-7000-8000-000000000020',
    requester_email: 'bob@example.com',
    requester_name: 'Bob Requester',
    assignee_id: '01950000-0000-7000-8000-000000000010',
    details: {},
    version: 1,
    is_archived: false,
    created_at: '2026-12-05T07:00:00Z',
    updated_at: '2026-12-05T08:00:00Z',
    closed_at: null,
    ...overrides,
    ticket_type: ticketType,
  } as TicketRecord<T>;
}

describe('Operator Workbench redesigned layout & tabbed workflows', () => {
  const originalFetch = globalThis.fetch;

  const operatorUser: UserRecord = {
    id: '01950000-0000-7000-8000-000000000010',
    display_name: 'Ops Alice',
    email: 'ops-alice@kinet.local',
    role: 'operator',
    is_active: true,
    avatar_style: 'emblem',
    updated_at: '2026-12-05T08:00:00Z',
  };

  const inc1 = makeTicket('incident', {
    id: '01950000-0000-7000-8000-000000000101',
    ticket_key: 'INC-101',
    title: 'Database latency spike',
    status: 'mitigated',
    priority: 'urgent',
  });
  const prb1 = makeTicket('problem', {
    id: '01950000-0000-7000-8000-000000000102',
    ticket_key: 'PRB-202',
    title: 'Connection pool exhaustion',
    status: 'investigating',
    priority: 'high',
  });
  const chg1 = makeTicket('change_request', {
    id: '01950000-0000-7000-8000-000000000103',
    ticket_key: 'CHG-303',
    title: 'Upgrade PostgreSQL minor version',
    status: 'scheduled',
    priority: 'medium',
  });

  function makeMockDb(): CommonPowerSyncDatabase {
    return {
      execute: vi.fn(async () => ({
        rowsAffected: 1,
        insertId: undefined,
        rows: { _array: [], length: 0, item: () => undefined },
      })),
      getAll: vi.fn(async () =>
        storeTickets.map((t) => ({
          ...t,
          details: JSON.stringify(t.details ?? {}),
        })),
      ),
    } as unknown as CommonPowerSyncDatabase;
  }

  beforeEach(() => {
    vi.clearAllMocks();
    clearAuthSession();
    delete document.documentElement.dataset.workspace;
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/notifications/preferences') {
        return jsonResponse({ email_delivery_enabled: true, items: [] });
      }
      if (url.startsWith('/api/v1/notifications')) {
        return jsonResponse({ items: [], total: 0, unread_count: 0, limit: 50, offset: 0 });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;
    mockAuthUser = {
      id: operatorUser.id,
      display_name: operatorUser.display_name,
      email: operatorUser.email,
      role: 'operator',
      is_active: true,
      avatar_style: 'emblem',
    };
    storeUsers = [operatorUser];
    storeTickets = [inc1, prb1, chg1];
    storeQueues = [];
    storeWatchedTicketIds = [];
    storeLinksByTicketId = {
      [inc1.id]: [
        {
          id: '01950000-0000-7000-8000-000000000401',
          source_ticket_id: inc1.id,
          target_ticket_id: prb1.id,
          link_type: 'caused_by',
          created_by: operatorUser.id,
          is_archived: false,
          created_at: '2026-12-05T08:15:00Z',
          direction: 'outgoing',
          peer_ticket_id: prb1.id,
          peer_ticket_key: prb1.ticket_key,
          peer_title: prb1.title,
          peer_ticket_type: prb1.ticket_type,
          peer_status: prb1.status,
        },
      ],
    };
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    delete document.documentElement.dataset.workspace;
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('filters by sidebar ticket type, clears incompatible status, preserves open detail tabs, and stays live with SQLite updates', () => {
    const db = makeMockDb();
    render(
      <MemoryRouter>
        <PowerSyncContext.Provider value={db}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    const sidebar = screen.getByRole('navigation', { name: /ticket types/i });
    expect(within(sidebar).getByRole('button', { name: /all tickets.*3/i })).toBeTruthy();
    expect(within(sidebar).getByRole('button', { name: /INC-.*Incident.*1/i })).toBeTruthy();
    expect(within(sidebar).getByRole('button', { name: /PRB-.*Problem.*1/i })).toBeTruthy();
    expect(within(sidebar).getByRole('button', { name: /CHG-.*Change Request.*1/i })).toBeTruthy();

    // Select Incident in sidebar and filter to an Incident-only status ("mitigated") via Status column header menu.
    fireEvent.click(within(sidebar).getByRole('button', { name: /INC-.*Incident/i }));
    fireEvent.click(screen.getByTestId('data-table-header-status'));
    selectRadixOption('Filter Status', 'Mitigated');
    expect(screen.getByRole('combobox', { name: 'Filter Status' }).textContent).toContain('Mitigated');
    fireEvent.keyDown(window, { key: 'Escape' });

    // Open INC-101 detail tab from the list.
    fireEvent.click(screen.getByRole('button', { name: 'INC-101' }));
    const tablist = screen.getByRole('tablist', { name: /open workspace views/i });
    expect(
      within(tablist).getByRole('tab', { name: /INC-101.*Database latency spike/i }).getAttribute('aria-selected'),
    ).toBe('true');

    // Switch sidebar to Problem: activates Ticket List tab, clears incompatible "mitigated" status,
    // and keeps the open INC-101 detail tab intact.
    fireEvent.click(within(sidebar).getByRole('button', { name: /PRB-.*Problem/i }));
    expect(within(tablist).getByRole('tab', { name: /ticket list/i }).getAttribute('aria-selected')).toBe('true');
    expect(within(tablist).getByRole('tab', { name: /INC-101/i })).toBeTruthy();
    fireEvent.click(screen.getByTestId('data-table-header-status'));
    expect(screen.getByRole('combobox', { name: 'Filter Status' }).textContent).toContain(
      'All statuses',
    );
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.getByRole('button', { name: 'PRB-202' })).toBeTruthy();

    // Live SQLite update to INC-101 title reflects immediately in the open tab even while Problem queue is active.
    act(() => {
      storeTickets = storeTickets.map((t) =>
        t.id === inc1.id ? { ...t, title: 'Database latency resolved' } : t,
      );
      notifyStore();
    });
    expect(within(tablist).getByRole('tab', { name: /INC-101.*Database latency resolved/i })).toBeTruthy();
  });

  it('keeps queue views in step with live queue changes and leaves them on other filter edits', () => {
    const queue: TicketQueueRecord = {
      id: '01950000-0000-7000-8000-0000000000c1',
      name: 'Hot work',
      description: '',
      group_id: null,
      filter_definition: { priority: 'urgent' },
      display_order: 0,
      is_active: true,
      created_at: '2026-12-01T00:00:00Z',
      updated_at: '2026-12-01T00:00:00Z',
    };
    storeQueues = [queue];
    storeTickets = [inc1, { ...prb1, assignee_id: null }, { ...chg1, assignee_id: null }];
    render(
      <MemoryRouter>
        <PowerSyncContext.Provider value={makeMockDb()}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );
    const sidebar = screen.getByRole('navigation', { name: /ticket types/i });
    const isCurrent = (name: RegExp) =>
      within(sidebar).getByRole('button', { name }).getAttribute('aria-current') === 'page';
    const listedKeys = () =>
      ['INC-101', 'PRB-202', 'CHG-303'].filter((key) =>
        screen.queryByRole('button', { name: key }),
      );

    fireEvent.click(within(sidebar).getByRole('button', { name: /hot work/i }));
    expect(screen.getAllByRole('region', { name: 'Hot work tickets' }).length).toBeGreaterThan(0);
    expect(listedKeys()).toEqual(['INC-101']);

    // Editing the queue applies without reselecting it; searching keeps the queue selected.
    act(() => {
      storeQueues = [{ ...queue, filter_definition: { priority: 'high' } }];
      notifyStore();
    });
    expect(listedKeys()).toEqual(['PRB-202']);
    fireEvent.change(screen.getByPlaceholderText(/search key/i), { target: { value: 'pool' } });
    expect(isCurrent(/hot work/i)).toBe(true);
    expect(listedKeys()).toEqual(['PRB-202']);
    fireEvent.change(screen.getByPlaceholderText(/search key/i), { target: { value: '' } });

    // Removing the queue falls back to an unfiltered All Tickets list.
    act(() => {
      storeQueues = [];
      notifyStore();
    });
    expect(isCurrent(/all tickets/i)).toBe(true);
    expect(screen.getAllByRole('region', { name: 'All Tickets tickets' }).length).toBeGreaterThan(0);
    expect(listedKeys()).toEqual(['INC-101', 'PRB-202', 'CHG-303']);

    // Changing a column filter turns a built-in view into an ordinary filtered list.
    fireEvent.click(within(sidebar).getByRole('button', { name: /assigned to me/i }));
    expect(listedKeys()).toEqual(['INC-101']);
    fireEvent.click(screen.getByTestId('data-table-header-priority'));
    selectRadixOption('Filter Priority', 'High');
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(isCurrent(/assigned to me/i)).toBe(false);
    expect(listedKeys()).toEqual([]);

    // Leaving Watching through a column filter drops the watch filter the list cannot show.
    storeWatchedTicketIds = [chg1.id];
    fireEvent.click(within(sidebar).getByRole('button', { name: /watching/i }));
    expect(listedKeys()).toEqual(['CHG-303']);
    fireEvent.click(screen.getByTestId('data-table-header-priority'));
    selectRadixOption('Filter Priority', 'High');
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(isCurrent(/watching/i)).toBe(false);
    expect(listedKeys()).toEqual(['PRB-202']);
  });

  it('deduplicates open tabs, opens linked tickets and Ctrl+K selections, and closes tabs with adjacent focus via button, middle-click, and Alt+W', async () => {
    const db = makeMockDb();
    render(
      <MemoryRouter>
        <PowerSyncContext.Provider value={db}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    const tablist = screen.getByRole('tablist', { name: /open workspace views/i });

    // j highlights PRB-202 without leaving Ticket List tab; k highlights INC-101; Enter opens INC-101.
    fireEvent.keyDown(document.body, { key: 'j' });
    expect(within(tablist).getByRole('tab', { name: /ticket list/i }).getAttribute('aria-selected')).toBe('true');
    fireEvent.keyDown(document.body, { key: 'k' });
    fireEvent.keyDown(document.body, { key: 'Enter' });

    expect(within(tablist).getAllByRole('tab')).toHaveLength(2);
    expect(within(tablist).getByRole('tab', { name: /INC-101/i }).getAttribute('aria-selected')).toBe('true');

    // Click linked ticket PRB-202 inside TicketDetail -> opens PRB-202 detail tab.
    fireEvent.click(screen.getByRole('button', { name: 'PRB-202' }));
    expect(within(tablist).getAllByRole('tab')).toHaveLength(3);
    expect(within(tablist).getByRole('tab', { name: /PRB-202/i }).getAttribute('aria-selected')).toBe('true');

    // Open CHG-303 via Ctrl+K Command Palette and verify background shortcuts are suppressed while open.
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    const paletteInput = await screen.findByLabelText(/filter tickets and actions/i);
    fireEvent.keyDown(paletteInput, { key: 'c' });
    fireEvent.keyDown(document.body, { key: 'c' });
    fireEvent.keyDown(document.body, { key: '/' });
    expect(screen.queryByRole('dialog', { name: /new ticket/i })).toBeNull();

    const paletteTicketOption = await screen.findByRole('option', {
      name: /CHG-303 — Upgrade PostgreSQL/i,
    });
    fireEvent.click(paletteTicketOption);
    expect(within(tablist).getAllByRole('tab')).toHaveLength(4);
    expect(within(tablist).getByRole('tab', { name: /CHG-303/i }).getAttribute('aria-selected')).toBe('true');

    // Re-opening INC-101 via Command Palette focuses existing tab with no duplicates.
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    const paletteIncOption = await screen.findByRole('option', {
      name: /INC-101 — Database latency/i,
    });
    fireEvent.click(paletteIncOption);
    expect(within(tablist).getAllByRole('tab')).toHaveLength(4);
    expect(within(tablist).getByRole('tab', { name: /INC-101/i }).getAttribute('aria-selected')).toBe('true');

    // Close active first detail tab (INC-101) via Alt+W -> prefers next detail tab (PRB-202) and focuses it.
    fireEvent.keyDown(document.body, { key: 'w', altKey: true });
    expect(within(tablist).getAllByRole('tab')).toHaveLength(3);
    const prbTab = within(tablist).getByRole('tab', { name: /PRB-202/i });
    expect(prbTab.getAttribute('aria-selected')).toBe('true');
    expect(document.activeElement).toBe(prbTab);

    // Activate last detail tab (CHG-303) and close via Close button -> falls back to previous detail tab (PRB-202).
    fireEvent.click(within(tablist).getByRole('tab', { name: /CHG-303/i }));
    fireEvent.click(screen.getByRole('button', { name: 'Close CHG-303' }));
    expect(within(tablist).getAllByRole('tab')).toHaveLength(2);
    expect(within(tablist).getByRole('tab', { name: /PRB-202/i }).getAttribute('aria-selected')).toBe('true');
    expect(document.activeElement).toBe(within(tablist).getByRole('tab', { name: /PRB-202/i }));

    // Middle-click the last remaining detail tab (PRB-202) -> falls back to Ticket List tab.
    const prbTabWrapper = within(tablist).getByRole('tab', { name: /PRB-202/i }).parentElement!;
    fireEvent.mouseDown(prbTabWrapper, { button: 1 });
    fireEvent(
      prbTabWrapper,
      new MouseEvent('auxclick', { bubbles: true, cancelable: true, button: 1 }),
    );
    expect(within(tablist).getAllByRole('tab')).toHaveLength(1);
    const listTab = within(tablist).getByRole('tab', { name: /ticket list/i });
    expect(listTab.getAttribute('aria-selected')).toBe('true');
    expect(document.activeElement).toBe(listTab);
  });

  it('pre-selects sidebar ticket type on c shortcut, opens new ticket tab, supports / search jump, and reopens archived tickets into tabs', async () => {
    const db = makeMockDb();
    const archivedTicket = makeTicket('incident', {
      id: '01950000-0000-7000-8000-000000000999',
      ticket_key: 'INC-999',
      title: 'Archived edge outage',
      status: 'closed',
      is_archived: true,
      closed_at: '2026-01-01T00:00:00Z',
    });
    const reopenedTicket: TicketRecord<'incident'> = {
      ...archivedTicket,
      status: 'in_progress',
      is_archived: false,
      closed_at: null,
      version: 2,
    };

    setAccessToken('ops-token');
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      if (url.startsWith('/api/v1/tickets/search')) {
        return jsonResponse({ items: [archivedTicket], total: 1, limit: 25, offset: 0 });
      }
      if (url === `/api/v1/tickets/${archivedTicket.id}`) {
        return jsonResponse({ ticket: archivedTicket });
      }
      if (url === `/api/v1/tickets/${archivedTicket.id}/reopen` && init?.method === 'POST') {
        return jsonResponse(reopenedTicket);
      }
      if (url === '/api/v1/notifications/preferences') {
        return jsonResponse({ email_delivery_enabled: true, items: [] });
      }
      if (url.startsWith('/api/v1/notifications')) {
        return jsonResponse({ items: [], total: 0, unread_count: 0, limit: 50, offset: 0 });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter>
        <PowerSyncContext.Provider value={db}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    const sidebar = screen.getByRole('navigation', { name: /ticket types/i });

    // Select Release in sidebar, then press 'c' -> modal pre-selects 'release' in Radix Dialog & focuses Title.
    fireEvent.click(within(sidebar).getByRole('button', { name: /REL-.*Release/i }));
    fireEvent.keyDown(document.body, { key: 'c' });

    const createDialog = screen.getByRole('dialog', { name: /new ticket/i });
    expect(createDialog.className).toContain('z-50');
    const typeSelectTrigger = within(createDialog).getByRole('combobox', { name: /^ticket type$/i });
    expect(typeSelectTrigger.textContent).toContain('Release');
    const titleInput = within(createDialog).getByLabelText(/^title(\s*\*)?$/i);
    await waitFor(() => {
      expect(document.activeElement).toBe(titleInput);
    });

    fireEvent.change(titleInput, { target: { value: 'Deploy v2.5.0' } });
    fireEvent.click(within(createDialog).getByRole('button', { name: /create ticket/i }));

    // Created ticket opens in a detail tab.
    await waitFor(() => {
      const tablist = screen.getByRole('tablist', { name: /open workspace views/i });
      expect(within(tablist).getByRole('tab', { name: /REL-\.\.\..*Deploy v2\.5\.0/i }).getAttribute('aria-selected')).toBe('true');
    });

    // Pressing '/' from an open detail tab switches back to Ticket List tab and focuses search input.
    fireEvent.keyDown(document.body, { key: '/' });
    await waitFor(() => {
      expect(document.activeElement).toBe(screen.getByLabelText(/search tickets/i));
    });

    // Open Archive Search from sidebar and reopen archived ticket -> exits archive and opens detail tab.
    fireEvent.click(within(sidebar).getByRole('button', { name: /archive search/i }));
    const archivedRow = await screen.findByRole('button', { name: 'INC-999' });
    fireEvent.click(archivedRow);

    const reopenBtn = await screen.findByRole('button', { name: /reopen ticket/i });
    fireEvent.click(reopenBtn);

    await waitFor(() => {
      const tablist = screen.getByRole('tablist', { name: /open workspace views/i });
      expect(within(tablist).getByRole('tab', { name: /INC-999.*Archived edge outage/i }).getAttribute('aria-selected')).toBe('true');
    });

    // Clicking Archive Search then clicking a ticket type in sidebar exits Archive Search cleanly.
    fireEvent.click(within(sidebar).getByRole('button', { name: /archive search/i }));
    expect(await screen.findByRole('heading', { name: /archive & full history search/i })).toBeTruthy();
    fireEvent.click(within(sidebar).getByRole('button', { name: /all tickets/i }));
    expect(screen.queryByRole('heading', { name: /archive & full history search/i })).toBeNull();
    expect(
      within(screen.getByRole('tablist', { name: /open workspace views/i }))
        .getByRole('tab', { name: /ticket list/i })
        .getAttribute('aria-selected'),
    ).toBe('true');
  });

  it('shows Users sidebar navigation for admin, preserves open ticket tabs across User Management switches, hides Users for operator, and includes active admin in assignable operators', async () => {
    const adminUser: UserRecord = {
      id: '01950000-0000-7000-8000-000000000011',
      display_name: 'Sys Admin',
      email: 'admin@kinet.local',
      role: 'admin',
      is_active: true,
      avatar_style: 'emblem',
      updated_at: '2026-12-06T00:00:00Z',
    };
    storeUsers = [operatorUser, adminUser];

    // 1. Operator user does not see Users sidebar button or Open User Management command.
    const db = makeMockDb();
    const { unmount } = render(
      <MemoryRouter>
        <PowerSyncContext.Provider value={db}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    const opSidebar = screen.getByRole('navigation', { name: /ticket types/i });
    expect(within(opSidebar).queryByRole('button', { name: /users/i })).toBeNull();
    // Active admin is still included in assignable operators in TicketList Assignee column header filter.
    fireEvent.click(screen.getByTestId('data-table-header-assignee'));
    const assigneeTrigger = screen.getByRole('combobox', { name: 'Filter Assignee' });
    fireEvent.click(assigneeTrigger);
    const assigneeListbox = screen.getByRole('listbox');
    expect(within(assigneeListbox).getByRole('option', { name: 'Sys Admin' })).toBeTruthy();
    fireEvent.keyDown(assigneeListbox, { key: 'Escape' });
    fireEvent.keyDown(window, { key: 'Escape' });

    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    expect(screen.queryByRole('option', { name: /open user management/i })).toBeNull();
    unmount();

    // 2. Admin user sees Users sidebar button, keeps open tabs when switching to User Management,
    // and disables ticket shortcuts while User Management is active.
    mockAuthUser = {
      id: adminUser.id,
      display_name: adminUser.display_name,
      email: adminUser.email,
      role: 'admin',
      is_active: true,
      avatar_style: 'emblem',
    };

    setAccessToken('admin-token');
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url.startsWith('/api/v1/users')) {
        return jsonResponse({
          items: [
            { ...adminUser, created_at: '2026-12-01T00:00:00Z' },
            { ...operatorUser, created_at: '2026-12-01T00:00:00Z' },
          ],
          total: 2,
          limit: 25,
          offset: 0,
        });
      }
      if (url === '/api/v1/notifications/preferences') {
        return jsonResponse({ email_delivery_enabled: true, items: [] });
      }
      if (url.startsWith('/api/v1/notifications')) {
        return jsonResponse({ items: [], total: 0, unread_count: 0, limit: 50, offset: 0 });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter>
        <PowerSyncContext.Provider value={db}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    const adminSidebar = screen.getByRole('navigation', { name: /ticket types/i });
    const usersBtn = within(adminSidebar).getByRole('button', { name: /USR.*Users/i });
    expect(usersBtn).toBeTruthy();

    // Open INC-101 detail tab before switching to User Management.
    fireEvent.click(screen.getByRole('button', { name: 'INC-101' }));
    expect(
      within(screen.getByRole('tablist', { name: /open workspace views/i })).getByRole('tab', {
        name: /INC-101/i,
      }),
    ).toBeTruthy();

    // Click Users -> renders User Management section and marks Users active.
    fireEvent.click(usersBtn);
    const usersSection = await screen.findByRole('region', { name: /user management/i });
    expect(within(usersSection).getByRole('heading', { name: /user management/i })).toBeTruthy();
    expect(await within(usersSection).findByText('Sys Admin')).toBeTruthy();
    expect(usersBtn.getAttribute('aria-current')).toBe('page');

    // Single-key ticket shortcuts ('c', '/', 'Alt+W') must not fire while in User Management.
    fireEvent.keyDown(document.body, { key: 'c' });
    expect(screen.queryByRole('dialog', { name: /create ticket/i })).toBeNull();
    fireEvent.keyDown(document.body, { key: '/' });
    expect(screen.getByRole('region', { name: /user management/i })).toBeTruthy();
    fireEvent.keyDown(document.body, { key: 'w', altKey: true });

    // Switch back to All Tickets -> open INC-101 tab is still preserved!
    fireEvent.click(within(adminSidebar).getByRole('button', { name: /all tickets/i }));
    expect(screen.queryByRole('region', { name: /user management/i })).toBeNull();
    const tablistAfter = screen.getByRole('tablist', { name: /open workspace views/i });
    expect(within(tablistAfter).getByRole('tab', { name: /INC-101/i })).toBeTruthy();

    // CommandPalette exposes Open User Management for admin.
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    fireEvent.click(await screen.findByRole('option', { name: /open user management/i }));
    const usersSectionFromPalette = await screen.findByRole('region', { name: /user management/i });
    expect(await within(usersSectionFromPalette).findByText('Sys Admin')).toBeTruthy();
  });

  it('applies ops workspace sub-theme on document root, inline logo, sync glyph pill, avatar account menu, #ops-main skip link, and semantic row badges', async () => {
    const db = makeMockDb();
    const { container } = render(
      <MemoryRouter>
        <PowerSyncContext.Provider value={db}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    expect(document.documentElement.dataset.workspace).toBe('ops');
    expect(container.querySelector('[data-workspace="ops"]')).toBeTruthy();
    expect(container.querySelector('.skip-link')?.getAttribute('href')).toBe('#ops-main');
    expect(document.getElementById('ops-main')?.getAttribute('tabindex')).toBe('-1');
    expect(container.querySelector('header .kinet-logo-mark')).toBeTruthy();

    const header = screen.getByRole('banner');
    expect(header.querySelector('[data-role]')).toBeNull();
    const headerGrid = header.firstElementChild as HTMLElement;
    expect(headerGrid.className).toContain('grid-cols-1');
    expect(headerGrid.className).toContain('grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)]');
    expect(headerGrid.className).not.toContain('grid-cols-[auto_minmax(0,1fr)_auto]');
    const primaryNav = within(header).getByRole('navigation', { name: /operator workspace/i });
    expect(within(primaryNav).getByRole('button', { name: /commands/i })).toBeTruthy();
    expect(within(primaryNav).getByRole('button', { name: /new ticket/i })).toBeTruthy();
    expect(within(primaryNav).queryByTestId('user-menu-button')).toBeNull();
    expect(primaryNav.className).toContain('justify-self-center-safe');
    expect(primaryNav.className).toContain('col-start-2');

    const avatarTrigger = screen.getByTestId('user-menu-button');
    expect(avatarTrigger.querySelector('svg[data-avatar-variant="emblem"][width="32"]')).not.toBeNull();
    fireEvent.keyDown(avatarTrigger, { key: 'Enter' });
    const menu = await screen.findByRole('menu');
    const profileMenuItem = within(menu).getByRole('menuitem', { name: /Ops Alice/i });
    expect(profileMenuItem.querySelector('[data-role="operator"]')?.textContent).toBe('Operator');
    expect(within(menu).getByRole('menuitem', { name: /switch to (dark|light) mode/i })).toBeTruthy();
    expect(within(menu).getByRole('menuitem', { name: /Sign Out/i })).toBeTruthy();
    fireEvent.click(profileMenuItem);
    expect(await screen.findByRole('heading', { name: /^Profile$/i })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: /Back to Active Queue/i }));

    const syncBadge = container.querySelector('[data-sync-state]');
    expect(syncBadge?.getAttribute('data-sync-state')).toBe('connected');
    expect(syncBadge?.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
    expect(syncBadge?.textContent).toContain('Connected');

    expect(container.querySelector('[data-status-slot="resolved"]')).toBeTruthy();
    expect(container.querySelector('[data-priority-tier="critical"]')).toBeTruthy();
  });

  it('suppresses c, /, j, and Enter shortcuts when a [role="dialog"] overlay is open even if focus is on document.body', () => {
    const db = makeMockDb();
    render(
      <MemoryRouter>
        <PowerSyncContext.Provider value={db}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    expect(document.documentElement.dataset.workspace).toBe('ops');

    const incRow = screen.getByRole('button', { name: 'INC-101' }).closest('tr')!;
    const prbRow = screen.getByRole('button', { name: 'PRB-202' }).closest('tr')!;
    expect(incRow.getAttribute('data-state')).toBe('selected');
    expect(prbRow.getAttribute('data-state')).toBeNull();

    const modal = document.createElement('div');
    modal.setAttribute('role', 'dialog');
    modal.setAttribute('aria-modal', 'true');
    document.body.appendChild(modal);

    try {
      document.body.focus();
      fireEvent.keyDown(document.body, { key: 'c' });
      expect(screen.queryByRole('heading', { name: /create new ticket/i })).toBeNull();
      expect(screen.queryByLabelText(/^ticket type$/i)).toBeNull();

      fireEvent.keyDown(document.body, { key: '/' });
      expect(document.activeElement).not.toBe(screen.getByLabelText(/search tickets/i));

      fireEvent.keyDown(document.body, { key: 'j' });
      expect(incRow.getAttribute('data-state')).toBe('selected');
      expect(prbRow.getAttribute('data-state')).toBeNull();

      fireEvent.keyDown(document.body, { key: 'Enter' });
      const tablist = screen.getByRole('tablist', { name: /open workspace views/i });
      expect(within(tablist).getAllByRole('tab')).toHaveLength(1);
    } finally {
      modal.remove();
    }
  });
});
