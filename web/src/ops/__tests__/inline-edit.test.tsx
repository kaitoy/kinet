import type { CommonPowerSyncDatabase } from '@powersync/web';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { TicketRecord, UserRecord } from '../../shared/types';
import { TicketList } from '../components/TicketList';
import type { TicketListFilters } from '../sync/queries';

const operator: UserRecord = {
  id: '01950000-0000-7000-8000-000000000010',
  display_name: 'Ops Alice',
  email: 'ops-alice@kinet.local',
  role: 'operator',
  is_active: true,
  avatar_style: 'emblem',
  updated_at: '2026-12-05T08:00:00Z',
};

const ticket: TicketRecord<'incident'> = {
  id: '01950000-0000-7000-8000-000000000101',
  ticket_key: 'INC-42',
  ticket_type: 'incident',
  title: 'Checkout API 502 spike',
  description: '',
  status: 'in_progress',
  priority: 'urgent',
  requester_id: null,
  requester_email: 'bob@example.com',
  requester_name: 'Bob',
  assignee_id: operator.id,
  assignee_group_id: null,
  details: { severity: 'sev1', impact: 'Checkout failures' },
  version: 3,
  is_archived: false,
  created_at: '2026-12-05T07:00:00Z',
  updated_at: '2026-12-05T08:30:00Z',
  closed_at: null,
};

function renderList(opts: { withDb?: boolean; filters?: TicketListFilters } = {}) {
  const execute = vi.fn(async () => ({ rowsAffected: 1 }));
  const onOpenTicket = vi.fn();
  render(
    <TicketList
      tickets={[ticket]}
      selectedTicketId={null}
      onSelectTicket={vi.fn()}
      onOpenTicket={onOpenTicket}
      filters={opts.filters ?? {}}
      onFiltersChange={vi.fn()}
      operators={[operator]}
      usersById={new Map([[operator.id, operator]])}
      db={
        opts.withDb === false ? undefined : ({ execute } as unknown as CommonPowerSyncDatabase)
      }
    />,
  );
  return { execute, onOpenTicket };
}

function lastWrite(execute: ReturnType<typeof vi.fn>): { sql: string; params: unknown[] } {
  const call = execute.mock.calls.at(-1) as unknown as [string, unknown[]];
  return { sql: call[0], params: call[1] };
}

function pickOption(cellLabel: string, option: string) {
  fireEvent.click(screen.getByRole('combobox', { name: cellLabel }));
  fireEvent.click(within(screen.getByRole('listbox')).getByRole('option', { name: option }));
}

describe('TicketList inline cell editing', () => {
  afterEach(() => {
    cleanup();
    window.localStorage.clear();
  });

  it('offers only the row type statuses and saves a closing status without opening the ticket', async () => {
    const { execute, onOpenTicket } = renderList();

    fireEvent.keyDown(screen.getByRole('combobox', { name: 'Edit status of INC-42' }), {
      key: 'F2',
    });
    const listbox = screen.getByRole('listbox');
    expect(within(listbox).getByRole('option', { name: 'Mitigated' })).toBeTruthy();
    // `draft` belongs to change requests only.
    expect(within(listbox).queryByRole('option', { name: 'Draft' })).toBeNull();
    fireEvent.click(within(listbox).getByRole('option', { name: 'Closed' }));

    await waitFor(() => expect(execute).toHaveBeenCalledTimes(1));
    const { sql, params } = lastWrite(execute);
    expect(sql).toContain('status = ?');
    expect(sql).toContain('closed_at = ?');
    expect(params[0]).toBe('closed');
    expect(params[1]).toEqual(expect.any(String));
    expect(params.at(-1)).toBe(ticket.id);
    expect(onOpenTicket).not.toHaveBeenCalled();
  });

  it('saves priority and clears the assignee from select cells', async () => {
    const { execute } = renderList();

    pickOption('Edit priority of INC-42', 'Low');
    await waitFor(() => expect(execute).toHaveBeenCalledTimes(1));
    expect(lastWrite(execute).sql).toContain('priority = ?');
    expect(lastWrite(execute).params[0]).toBe('low');

    pickOption('Edit assignee of INC-42', 'Unassigned');
    await waitFor(() => expect(execute).toHaveBeenCalledTimes(2));
    expect(lastWrite(execute).sql).toContain('assignee_id = ?');
    expect(lastWrite(execute).params[0]).toBeNull();
  });

  it('edits the title with Enter, cancels with Escape, and rejects an empty title', async () => {
    const { execute, onOpenTicket } = renderList();

    // Escape discards the draft.
    fireEvent.click(screen.getByRole('button', { name: 'Edit title of INC-42' }));
    let input = screen.getByRole('textbox', { name: 'Edit title of INC-42' });
    fireEvent.change(input, { target: { value: 'Discarded' } });
    fireEvent.keyDown(input, { key: 'Escape' });
    expect(screen.queryByRole('textbox', { name: 'Edit title of INC-42' })).toBeNull();
    expect(screen.getByText(ticket.title)).toBeTruthy();
    expect(execute).not.toHaveBeenCalled();

    // An empty title stays in the editor with an error.
    fireEvent.keyDown(screen.getByRole('button', { name: 'Edit title of INC-42' }), {
      key: 'F2',
    });
    input = screen.getByRole('textbox', { name: 'Edit title of INC-42' });
    fireEvent.change(input, { target: { value: '   ' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect((await screen.findByRole('alert')).textContent).toContain('must not be empty');
    expect(input.getAttribute('aria-invalid')).toBe('true');
    expect(execute).not.toHaveBeenCalled();

    // Enter saves a valid title.
    fireEvent.change(input, { target: { value: 'Checkout API recovered' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    await waitFor(() => expect(execute).toHaveBeenCalledTimes(1));
    expect(lastWrite(execute).sql).toContain('title = ?');
    expect(lastWrite(execute).params[0]).toBe('Checkout API recovered');
    await waitFor(() =>
      expect(screen.queryByRole('textbox', { name: 'Edit title of INC-42' })).toBeNull(),
    );
    expect(onOpenTicket).not.toHaveBeenCalled();

    // The title text itself still opens the ticket; only the pencil button edits.
    fireEvent.click(screen.getByText(ticket.title));
    expect(onOpenTicket).toHaveBeenCalledWith(ticket.id);
  });

  it('edits custom detail fields, keeping other details and validating formats', async () => {
    window.localStorage.setItem(
      'kinet.columns.ops-tickets.incident',
      JSON.stringify({ 'detail:impact': true, 'detail:detected_at': true }),
    );
    const { execute } = renderList({ filters: { ticketType: 'incident' } });

    fireEvent.click(screen.getByRole('button', { name: 'Edit Detected At of INC-42' }));
    const dateInput = screen.getByRole('textbox', { name: 'Edit Detected At of INC-42' });
    fireEvent.change(dateInput, { target: { value: 'yesterday' } });
    fireEvent.keyDown(dateInput, { key: 'Enter' });
    expect((await screen.findByRole('alert')).textContent).toContain('ISO-8601');
    fireEvent.keyDown(dateInput, { key: 'Escape' });
    expect(execute).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: 'Edit Impact of INC-42' }));
    const impactInput = screen.getByRole('textbox', { name: 'Edit Impact of INC-42' });
    fireEvent.change(impactInput, { target: { value: 'EU checkout only' } });
    fireEvent.keyDown(impactInput, { key: 'Enter' });
    await waitFor(() => expect(execute).toHaveBeenCalledTimes(1));
    const { sql, params } = lastWrite(execute);
    expect(sql).toContain('details = ?');
    expect(JSON.parse(params[0] as string)).toEqual({
      severity: 'sev1',
      impact: 'EU checkout only',
    });
  });

  it('still opens the ticket from non-editable cells and stays read-only without a database', () => {
    const { onOpenTicket } = renderList({ withDb: false });

    expect(screen.queryByRole('combobox', { name: 'Edit status of INC-42' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Edit title of INC-42' })).toBeNull();
    fireEvent.click(screen.getByText(ticket.title));
    expect(onOpenTicket).toHaveBeenCalledWith(ticket.id);
  });
});
