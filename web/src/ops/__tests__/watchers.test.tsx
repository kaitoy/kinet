import type { CommonPowerSyncDatabase } from '@powersync/web';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { TicketRecord, TicketWatcherRecord, UserRecord } from '../../shared/types';
import { TicketDetail } from '../components/TicketDetail';

const OPERATOR: UserRecord = {
  id: '01950000-0000-7000-8000-000000000010',
  display_name: 'Ops Alice',
  email: 'ops-alice@kinet.local',
  role: 'operator',
  is_active: true,
  avatar_style: 'emblem',
  updated_at: '2026-12-05T08:00:00Z',
};
const REQUESTER: UserRecord = {
  ...OPERATOR,
  id: '01950000-0000-7000-8000-000000000020',
  display_name: 'Bob Requester',
  role: 'requester',
};

const TICKET: TicketRecord = {
  id: '01950000-0000-7000-8000-000000000101',
  ticket_key: 'REQ-1',
  ticket_type: 'request',
  title: 'New laptop',
  description: '',
  status: 'new',
  priority: 'medium',
  requester_id: '01950000-0000-7000-8000-000000000030',
  requester_email: 'carol@example.com',
  requester_name: 'Carol',
  assignee_id: null,
  assignee_group_id: null,
  details: {},
  version: 1,
  is_archived: false,
  created_at: '2026-12-05T08:00:00Z',
  updated_at: '2026-12-05T08:00:00Z',
  closed_at: null,
} as TicketRecord;

function renderDetail(watchers: TicketWatcherRecord[]) {
  const execute = vi.fn(async () => ({ rows: { _array: [], length: 0 } }));
  render(
    <TicketDetail
      ticket={TICKET}
      comments={[]}
      links={[]}
      watchers={watchers}
      currentUserId={OPERATOR.id}
      operators={[OPERATOR]}
      usersById={new Map([OPERATOR, REQUESTER].map((u) => [u.id, u]))}
      db={{ execute } as unknown as CommonPowerSyncDatabase}
    />,
  );
  return execute;
}

describe('Ticket watchers', () => {
  afterEach(cleanup);

  it('watches a ticket and lists participants', async () => {
    const execute = renderDetail([
      {
        id: 'w-1',
        ticket_id: TICKET.id,
        user_id: null,
        email: 'bob@example.com',
        role: 'participant',
        created_at: '2026-12-05T08:00:00Z',
      },
    ]);
    expect(screen.getByText('bob@example.com')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Watch' }));
    await waitFor(() => expect(execute).toHaveBeenCalledTimes(1));
    const [sql, params] = execute.mock.calls[0] as unknown as [string, unknown[]];
    expect(sql).toContain('INSERT INTO ticket_watchers');
    expect(params.slice(1, 3)).toEqual([TICKET.id, OPERATOR.id]);
  });

  it('unwatches a watched ticket', async () => {
    const execute = renderDetail([
      {
        id: 'w-2',
        ticket_id: TICKET.id,
        user_id: OPERATOR.id,
        email: null,
        role: 'watcher',
        created_at: '2026-12-05T08:00:00Z',
      },
    ]);
    expect(screen.getByText('Ops Alice')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Unwatch' }));
    await waitFor(() =>
      expect(execute).toHaveBeenCalledWith('DELETE FROM ticket_watchers WHERE id = ?', ['w-2']),
    );
  });
});
