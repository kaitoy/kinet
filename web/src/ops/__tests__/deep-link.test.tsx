import type { CommonPowerSyncDatabase } from '@powersync/web';
import { PowerSyncContext } from '@powersync/react';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter, useLocation, useNavigate } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '@/shared/api';
import { DEFAULT_TICKET_SCHEMA } from '@/shared/ticketSchema';
import {
  isWorkbenchRole,
  type CurrentUser,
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

let mockHasSynced = false;
let storeActiveTickets: TicketRecord[] = [];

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
      hasSynced: mockHasSynced,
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

function LocationProbe() {
  const location = useLocation();
  return <span data-testid="ops-location">{`${location.pathname}${location.search}${location.hash}`}</span>;
}

function makeMockDb(sqliteIds: string[]): CommonPowerSyncDatabase {
  const idSet = new Set(sqliteIds);
  return {
    execute: vi.fn(async () => ({
      rowsAffected: 1,
      insertId: undefined,
      rows: { _array: [], length: 0, item: () => undefined },
    })),
    getAll: vi.fn(async () => []),
    getOptional: vi.fn(async (_sql: string, params?: unknown[]) => {
      const targetId = String(params?.[0] ?? '');
      return idSet.has(targetId) ? { id: targetId } : null;
    }),
  } as unknown as CommonPowerSyncDatabase;
}

function BackButton() {
  const navigate = useNavigate();
  return <button onClick={() => navigate(-1)}>Browser back</button>;
}

describe('OpsWorkspaceShell deep-link handling', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    clearAuthSession();
    setAccessToken('ops-token');
    mockHasSynced = false;
    storeActiveTickets = [];
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      const emptyList = emptyTicketList(url);
      if (emptyList) return emptyList;
      if (url.startsWith('/api/v1/notifications')) {
        return jsonResponse({ items: [], total: 0, unread_count: 0, limit: 50, offset: 0 });
      }
      if (url.startsWith('/api/v1/tickets/search')) {
        return jsonResponse({ items: [ARCHIVED_TICKET], total: 1, limit: 25, offset: 0 });
      }
      if (url === `/api/v1/tickets/${ARCHIVED_TICKET.id}`) {
        return jsonResponse({
          ticket: ARCHIVED_TICKET,
        });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('opens the profile at /ops/profile and keeps the URL in step with the view', async () => {
    render(
      <MemoryRouter initialEntries={['/ops/profile']}>
        <LocationProbe />
        <BackButton />
        <PowerSyncContext.Provider value={makeMockDb([])}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );
    const location = () => screen.getByTestId('ops-location').textContent;
    const profileHeading = () => screen.queryByRole('heading', { name: 'Profile' });

    expect(await screen.findByRole('heading', { name: 'Profile' })).toBeTruthy();
    expect(location()).toBe('/ops/profile');

    fireEvent.click(screen.getByRole('button', { name: 'Back to Active Queue' }));
    await waitFor(() => expect(location()).toBe('/ops'));
    expect(profileHeading()).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Browser back' }));
    await waitFor(() => expect(profileHeading()).toBeTruthy());
    expect(location()).toBe('/ops/profile');
  });

  it('opens the ticket tab immediately when found in local SQLite and replaces URL to /ops', async () => {
    storeActiveTickets = [ACTIVE_TICKET];
    mockHasSynced = false;

    render(
      <MemoryRouter initialEntries={[`/ops/tickets/${ACTIVE_TICKET.id}`]}>
        <LocationProbe />
        <PowerSyncContext.Provider value={makeMockDb([ACTIVE_TICKET.id])}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    await waitFor(() => {
      const tablist = screen.getByRole('tablist', { name: /open workspace views/i });
      expect(
        within(tablist)
          .getByRole('tab', { name: /INC-101.*Checkout API 502 spike/i })
          .getAttribute('aria-selected'),
      ).toBe('true');
    });

    expect(screen.getByTestId('ops-location').textContent).toBe('/ops');
  });

  it('opens ArchiveSearchView once hasSynced is true if the deep-linked ticket is missing locally', async () => {
    storeActiveTickets = [];
    mockHasSynced = true;

    render(
      <MemoryRouter initialEntries={[`/ops/tickets/${ARCHIVED_TICKET.id}`]}>
        <LocationProbe />
        <PowerSyncContext.Provider value={makeMockDb([])}>
          <OpsWorkspaceShell onSignOut={vi.fn(async () => undefined)} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    expect(
      await screen.findByRole('heading', { name: /archive & full history search/i }),
    ).toBeTruthy();
    expect(await screen.findByText('Historical edge outage details')).toBeTruthy();
    await waitFor(() => {
      expect(screen.getByTestId('ops-location').textContent).toBe('/ops');
    });
  });

  it('waits until hasSynced flips from false to true before opening ArchiveSearchView and replacing URL to /ops', async () => {
    storeActiveTickets = [];
    mockHasSynced = false;
    const mockDb = makeMockDb([]);
    const onSignOut = vi.fn(async () => undefined);

    const { rerender } = render(
      <MemoryRouter initialEntries={[`/ops/tickets/${ARCHIVED_TICKET.id}`]}>
        <LocationProbe />
        <PowerSyncContext.Provider value={mockDb}>
          <OpsWorkspaceShell onSignOut={onSignOut} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    await waitFor(() => {
      expect(mockDb.getOptional).toHaveBeenCalledWith('SELECT id FROM tickets WHERE id = ?', [
        ARCHIVED_TICKET.id,
      ]);
    });
    // Flush microtasks so resolveDeepLink finishes its false-branch check.
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(screen.queryByRole('heading', { name: /archive & full history search/i })).toBeNull();
    expect(screen.getByTestId('ops-location').textContent).toBe(
      `/ops/tickets/${ARCHIVED_TICKET.id}`,
    );
    expect(globalThis.fetch).not.toHaveBeenCalledWith(
      `/api/v1/tickets/${ARCHIVED_TICKET.id}`,
      expect.anything(),
    );

    mockHasSynced = true;
    rerender(
      <MemoryRouter initialEntries={[`/ops/tickets/${ARCHIVED_TICKET.id}`]}>
        <LocationProbe />
        <PowerSyncContext.Provider value={mockDb}>
          <OpsWorkspaceShell onSignOut={onSignOut} />
        </PowerSyncContext.Provider>
      </MemoryRouter>,
    );

    expect(
      await screen.findByRole('heading', { name: /archive & full history search/i }),
    ).toBeTruthy();
    expect(await screen.findByText('Historical edge outage details')).toBeTruthy();
    await waitFor(() => {
      expect(screen.getByTestId('ops-location').textContent).toBe('/ops');
    });
  });
});
