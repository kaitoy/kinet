import { useState } from 'react';
import type { CommonPowerSyncDatabase } from '@powersync/web';
import { PowerSyncContext } from '@powersync/react';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import { DEFAULT_TICKET_SCHEMA } from '../../shared/ticketSchema';
import type { TicketRecord, UserGroupRecord, UserRecord } from '../../shared/types';
import { jsonResponse } from '@/test-utils/apiResponse';

vi.mock('../sync/mutations', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../sync/mutations')>();
  return { ...actual, updateTicketOptimistic: vi.fn(async () => undefined) };
});

import * as mutations from '../sync/mutations';
import { formatAuditDiffValue } from '../auditHistoryMeta';
import { TicketDetail } from '../components/TicketDetail';
import { TicketList } from '../components/TicketList';
import { UserGroupsView } from '../components/UserGroupsView';
import type { TicketListFilters } from '../sync/queries';
import { selectRadixOption } from '@/test-utils/radix';

const alice: UserRecord = {
  id: '01950000-0000-7000-8000-000000000010',
  display_name: 'Ops Alice',
  email: 'alice@kinet.local',
  role: 'operator',
  is_active: true,
  avatar_style: 'emblem',
  updated_at: '2026-12-05T08:00:00Z',
};
const bob: UserRecord = { ...alice, id: '01950000-0000-7000-8000-000000000011', display_name: 'Ops Bob' };

function makeGroup(overrides: Partial<UserGroupRecord>): UserGroupRecord {
  return {
    id: '01950000-0000-7000-8000-0000000000a1',
    name: 'Infrastructure',
    slug: 'infra',
    description: 'Servers',
    is_active: true,
    member_ids: [alice.id],
    created_at: '2026-12-01T00:00:00Z',
    updated_at: '2026-12-01T00:00:00Z',
    ...overrides,
  };
}

const infra = makeGroup({});
const network = makeGroup({ id: '01950000-0000-7000-8000-0000000000a2', name: 'Network', slug: 'network', member_ids: [] });
const retired = makeGroup({ id: '01950000-0000-7000-8000-0000000000a3', name: 'Retired', slug: 'retired', is_active: false, member_ids: [] });

const ticket: TicketRecord<'incident'> = {
  id: '01950000-0000-7000-8000-000000000101',
  ticket_key: 'INC-42',
  ticket_type: 'incident',
  title: 'Disk full',
  description: '',
  status: 'in_progress',
  priority: 'high',
  requester_id: null,
  requester_email: 'bob@example.com',
  requester_name: 'Bob',
  assignee_id: null,
  assignee_group_id: infra.id,
  details: { severity: 'sev2', affected_service: 'db', impact: 'none' },
  version: 1,
  is_archived: false,
  created_at: '2026-12-05T07:00:00Z',
  updated_at: '2026-12-05T08:30:00Z',
  closed_at: null,
};


describe('User groups UI', () => {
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

  it('UserGroupsView creates groups, manages members, toggles active state, and shows API errors', async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (init?.method === 'POST' && url.endsWith('/api/v1/user-groups')) {
        const body = JSON.parse(String(init.body)) as { slug: string };
        if (body.slug === 'dup') {
          return jsonResponse({ code: 'conflict', message: "a user group with slug 'dup' already exists" }, 409);
        }
      }
      return jsonResponse(infra);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    render(
      <UserGroupsView
        groups={[infra, retired]}
        operators={[alice, bob]}
        usersById={new Map([[alice.id, alice], [bob.id, bob]])}
      />,
    );

    const createForm = screen.getByRole('form', { name: 'New user group' });
    fireEvent.change(within(createForm).getByLabelText('Name'), { target: { value: 'Service Desk' } });
    fireEvent.change(within(createForm).getByLabelText('Slug'), { target: { value: 'service-desk' } });
    fireEvent.click(within(createForm).getByRole('button', { name: /new group/i }));
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
    const [createUrl, createInit] = fetchMock.mock.calls[0];
    expect(String(createUrl)).toContain('/api/v1/user-groups');
    expect(createInit?.method).toBe('POST');
    expect(JSON.parse(String(createInit?.body))).toEqual({
      name: 'Service Desk',
      slug: 'service-desk',
      description: '',
    });
    await waitFor(() =>
      expect((within(createForm).getByLabelText('Name') as HTMLInputElement).value).toBe(''),
    );

    // Only non-members are offered; adding uses PUT.
    selectRadixOption('Add member to Infrastructure', 'Ops Bob');
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(2));
    expect(String(fetchMock.mock.calls[1][0])).toContain(`/api/v1/user-groups/${infra.id}/members/${bob.id}`);
    expect(fetchMock.mock.calls[1][1]?.method).toBe('PUT');

    fireEvent.click(screen.getByRole('button', { name: 'Remove Ops Alice from Infrastructure' }));
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(3));
    expect(fetchMock.mock.calls[2][1]?.method).toBe('DELETE');

    const retiredCard = screen.getByLabelText('Group Retired');
    expect(within(retiredCard).getByText('Inactive')).toBeTruthy();
    fireEvent.click(within(retiredCard).getByRole('button', { name: /activate/i }));
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(4));
    expect(JSON.parse(String(fetchMock.mock.calls[3][1]?.body))).toEqual({ is_active: true });

    fireEvent.change(within(createForm).getByLabelText('Name'), { target: { value: 'Dup' } });
    fireEvent.change(within(createForm).getByLabelText('Slug'), { target: { value: 'dup' } });
    fireEvent.click(within(createForm).getByRole('button', { name: /new group/i }));
    expect(await screen.findByText(/already exists/)).toBeTruthy();
  });

  it('TicketDetail assigns a group and hides inactive groups unless currently assigned', async () => {
    const db = { execute: vi.fn() } as unknown as CommonPowerSyncDatabase;
    render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticket}
          comments={[]}
          links={[]}
          currentUserId={alice.id}
          operators={[alice]}
          usersById={new Map([[alice.id, alice]])}
          groups={[infra, network, retired]}
        />
      </PowerSyncContext.Provider>,
    );

    fireEvent.click(screen.getByRole('combobox', { name: /^group$/i }));
    const listbox = screen.getByRole('listbox');
    expect(within(listbox).queryByRole('option', { name: /retired/i })).toBeNull();
    fireEvent.click(within(listbox).getByRole('option', { name: 'Network' }));
    await waitFor(() => {
      expect(mutations.updateTicketOptimistic).toHaveBeenCalledWith(db, ticket.id, {
        assignee_group_id: network.id,
      });
    });

    selectRadixOption(/^group$/i, 'No group');
    await waitFor(() => {
      expect(mutations.updateTicketOptimistic).toHaveBeenCalledWith(db, ticket.id, {
        assignee_group_id: null,
      });
    });
  });

  it('TicketList shows the Group column only when groups exist and filters by group', () => {
    const onFiltersChange = vi.fn();
    function Harness({ groups }: { groups: UserGroupRecord[] }) {
      const [filters, setFilters] = useState<TicketListFilters>({});
      return (
        <TicketList
          tickets={[ticket]}
          selectedTicketId={null}
          onSelectTicket={vi.fn()}
          filters={filters}
          onFiltersChange={(next) => {
            onFiltersChange(next);
            setFilters(next);
          }}
          operators={[alice]}
          usersById={new Map([[alice.id, alice]])}
          groups={groups}
        />
      );
    }

    const { unmount } = render(<Harness groups={[]} />);
    expect(screen.queryByTestId('data-table-header-assignee_group')).toBeNull();
    unmount();

    render(<Harness groups={[infra, network]} />);
    expect(screen.getByRole('cell', { name: 'Infrastructure' })).toBeTruthy();
    fireEvent.click(screen.getByTestId('data-table-header-assignee_group'));
    selectRadixOption('Filter Group', 'No group');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ assigneeGroupId: 'unassigned' }),
    );
  });

  it('formats group assignment audit diffs with group names', () => {
    const ctx = {
      ticketType: 'incident' as const,
      schema: DEFAULT_TICKET_SCHEMA,
      userNames: new Map<string, string>(),
      ticketNames: new Map(),
      groupNames: new Map([[infra.id, 'Infrastructure']]),
    };
    expect(formatAuditDiffValue('assignee_group_id', infra.id, ctx)).toBe('Infrastructure');
    expect(formatAuditDiffValue('assignee_group_id', network.id, ctx)).toBe(network.id);
    expect(formatAuditDiffValue('assignee_group_id', null, ctx)).toBe('—');
  });
});
