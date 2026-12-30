import { cleanup, fireEvent, render, renderHook, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import { DEFAULT_TICKET_SCHEMA } from '../../shared/ticketSchema';
import type { TicketQueueRecord, UserGroupRecord, UserRecord } from '../../shared/types';
import { jsonResponse } from '@/test-utils/apiResponse';
import { selectRadixOption } from '@/test-utils/radix';

vi.mock('../sync/queries', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../sync/queries')>();
  return {
    ...actual,
    useTicketCounts: (filterSets: readonly unknown[]) => filterSets.map((_, i) => i + 1),
  };
});

import { QueuesView } from '../components/QueuesView';
import { TicketSidebar } from '../components/TicketSidebar';
import { useSidebarQueues } from '../sidebarQueues';
import { buildActiveTicketsQuery, buildTicketCountsQuery } from '../sync/queries';

const alice: UserRecord = {
  id: '01950000-0000-7000-8000-000000000010',
  display_name: 'Ops Alice',
  email: 'alice@kinet.local',
  role: 'operator',
  is_active: true,
  avatar_style: 'emblem',
  updated_at: '2026-12-05T08:00:00Z',
};

function makeGroup(overrides: Partial<UserGroupRecord>): UserGroupRecord {
  return {
    id: '01950000-0000-7000-8000-0000000000a1',
    name: 'Infrastructure',
    slug: 'infra',
    description: '',
    is_active: true,
    member_ids: [alice.id],
    created_at: '2026-12-01T00:00:00Z',
    updated_at: '2026-12-01T00:00:00Z',
    ...overrides,
  };
}

const infra = makeGroup({});
const network = makeGroup({
  id: '01950000-0000-7000-8000-0000000000a2',
  name: 'Network',
  slug: 'network',
  member_ids: [],
});

function makeQueue(overrides: Partial<TicketQueueRecord>): TicketQueueRecord {
  return {
    id: '01950000-0000-7000-8000-0000000000c1',
    name: 'High incidents',
    description: '',
    group_id: null,
    filter_definition: { ticketType: 'incident', priority: 'high' },
    display_order: 0,
    is_active: true,
    created_at: '2026-12-01T00:00:00Z',
    updated_at: '2026-12-01T00:00:00Z',
    ...overrides,
  };
}

describe('Ticket queues', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.clearAllMocks();
    clearAuthSession();
    setAccessToken('admin-token');
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
  });

  it('filters by a set of groups and matches nothing for an empty set', () => {
    const { sql, params } = buildActiveTicketsQuery({ assigneeGroupId: [infra.id, network.id] });
    expect(sql).toContain('t.assignee_group_id IN (?, ?)');
    expect(params).toEqual([infra.id, network.id]);
    expect(buildActiveTicketsQuery({ assigneeGroupId: [] }).sql).toContain('0 = 1');
  });

  it('filters by watched tickets', () => {
    const { sql, params } = buildActiveTicketsQuery({ watcherId: alice.id });
    expect(sql).toContain(
      "t.id IN (SELECT ticket_id FROM ticket_watchers WHERE user_id = ? AND role = 'watcher')",
    );
    expect(params).toEqual([alice.id]);
  });

  it('counts several filter sets in one query with params in placeholder order', () => {
    const { sql, params } = buildTicketCountsQuery(
      [{ assigneeId: alice.id }, { ticketType: 'incident', priority: 'high' }],
      DEFAULT_TICKET_SCHEMA,
    );
    expect(sql.split(' UNION ALL ')).toHaveLength(2);
    expect(sql).toContain('(SELECT COUNT(*) FROM tickets t WHERE');
    expect(sql).not.toContain('ORDER BY');
    expect(params).toEqual([alice.id, 'incident', 'high']);
  });

  it('shows built-in views and only the custom queues visible to the user', () => {
    const queues = [
      makeQueue({}),
      makeQueue({ id: 'q-infra', name: 'Infra queue', group_id: infra.id }),
      makeQueue({ id: 'q-net', name: 'Network queue', group_id: network.id }),
      makeQueue({ id: 'q-off', name: 'Retired queue', is_active: false }),
    ];
    const { result } = renderHook(() =>
      useSidebarQueues(alice.id, [infra, network], queues, DEFAULT_TICKET_SCHEMA),
    );
    expect(result.current.map((q) => q.label)).toEqual([
      'Assigned to Me',
      'My Groups',
      'Unassigned',
      'Watching',
      'Pending My Approval',
      'High incidents',
      'Infra queue',
    ]);
    const byView = Object.fromEntries(result.current.map((q) => [q.view, q]));
    expect(byView.mine.filters).toEqual({ assigneeId: alice.id });
    expect(byView.my_groups.filters).toEqual({ assigneeGroupId: [infra.id] });
    expect(byView.unassigned.filters).toEqual({
      assigneeId: 'unassigned',
      assigneeGroupId: 'unassigned',
    });
    expect(byView.watching.filters).toEqual({ watcherId: alice.id });
    expect(byView.my_approvals.filters).toEqual({ approverId: alice.id });
    expect(byView[`queue:${makeQueue({}).id}`].filters).toEqual({
      ticketType: 'incident',
      priority: 'high',
    });
    expect(result.current.map((q) => q.count)).toEqual([1, 2, 3, 4, 5, 6, 7]);
  });

  it('TicketSidebar lists views with counts and selects them', () => {
    const onSelectView = vi.fn();
    const onOpenQueues = vi.fn();
    render(
      <TicketSidebar
        selectedView="mine"
        archiveOpen={false}
        showUsersNav
        totalCount={3}
        countsByType={{
          incident: 0,
          change_request: 0,
          inquiry: 0,
          problem: 0,
          release: 0,
          request: 0,
        }}
        queues={[
          { view: 'mine', label: 'Assigned to Me', prefix: 'ME', filters: {}, count: 2 },
          { view: 'queue:q1', label: 'High incidents', prefix: 'Q', filters: {}, count: 7 },
        ]}
        onSelectView={onSelectView}
        onOpenArchive={vi.fn()}
        onOpenQueues={onOpenQueues}
      />,
    );
    const mine = screen.getByRole('button', { name: /assigned to me/i });
    expect(mine.getAttribute('aria-current')).toBe('page');
    expect(mine.textContent).toContain('2');
    fireEvent.click(screen.getByRole('button', { name: /high incidents/i }));
    expect(onSelectView).toHaveBeenCalledWith('queue:q1');
    fireEvent.click(screen.getByRole('button', { name: /^que\s*queues$/i }));
    expect(onOpenQueues).toHaveBeenCalled();
  });

  it('QueuesView creates group queues, toggles, deletes, and shows API errors', async () => {
    const existing = makeQueue({});
    const fetchMock = vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => {
      if (init?.method === 'POST') {
        return jsonResponse({ code: 'validation_error', message: 'name must be 1..=200 characters' }, 400);
      }
      return init?.method === 'DELETE' ? new Response(null, { status: 204 }) : jsonResponse(existing);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    render(
      <QueuesView
        queues={[existing]}
        groups={[infra]}
        operators={[alice]}
        schema={DEFAULT_TICKET_SCHEMA}
      />,
    );

    const card = screen.getByLabelText('Queue High incidents');
    expect(within(card).getByText('Type: Incident')).toBeTruthy();
    expect(within(card).getByText('Visible to everyone')).toBeTruthy();

    const createForm = screen.getByRole('form', { name: 'New queue' });
    fireEvent.change(within(createForm).getByLabelText('Name'), { target: { value: 'Infra open' } });
    selectRadixOption('Visible to', 'Infrastructure', createForm);
    selectRadixOption('Type', 'Incident', createForm);
    selectRadixOption('Assignee', 'Unassigned', createForm);
    fireEvent.click(within(createForm).getByRole('button', { name: /new queue/i }));
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
    expect(JSON.parse(String(fetchMock.mock.calls[0][1]?.body))).toEqual({
      name: 'Infra open',
      description: '',
      group_id: infra.id,
      filter_definition: { ticketType: 'incident', assigneeId: 'unassigned' },
      display_order: 0,
    });
    expect(await screen.findByText(/name must be/)).toBeTruthy();

    fireEvent.click(within(card).getByRole('button', { name: /deactivate/i }));
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(2));
    expect(JSON.parse(String(fetchMock.mock.calls[1][1]?.body))).toEqual({ is_active: false });

    fireEvent.click(within(card).getByRole('button', { name: 'Delete High incidents' }));
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(3));
    expect(String(fetchMock.mock.calls[2][0])).toContain(`/api/v1/ticket-queues/${existing.id}`);
    expect(fetchMock.mock.calls[2][1]?.method).toBe('DELETE');
  });
});
