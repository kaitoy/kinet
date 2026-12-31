import type { CommonPowerSyncDatabase } from '@powersync/web';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { jsonResponse, pageOf } from '@/test-utils/apiResponse';
import { selectRadixOption } from '@/test-utils/radix';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import { DEFAULT_TICKET_SCHEMA } from '../../shared/ticketSchema';
import type {
  ApprovalPolicyRecord,
  TicketApprovalRecord,
  TicketRecord,
  UserRecord,
} from '../../shared/types';
import { editVoidsApproval, findBlockingStep, isCurrentStep } from '../approvals';
import { formatAuditDiffValue } from '../auditHistoryMeta';
import { ApprovalPoliciesView } from '../components/ApprovalPoliciesView';
import { ApprovalsPanel } from '../components/ApprovalsPanel';
import { TicketDetail } from '../components/TicketDetail';
import { updateTicketOptimistic } from '../sync/mutations';
import { buildActiveTicketsQuery, mapApprovalRow } from '../sync/queries';

function makeUser(id: string, name: string, role: UserRecord['role']): UserRecord {
  return {
    id,
    display_name: name,
    email: `${id}@kinet.local`,
    role,
    is_active: true,
    avatar_style: 'emblem',
    updated_at: '2026-12-05T08:00:00Z',
  };
}
const ALICE = makeUser('alice', 'Ops Alice', 'operator');
const ADMIN = makeUser('admin', 'Admin Ann', 'admin');
const MANAGER = makeUser('manager', 'Manager Max', 'requester');
const USERS = [ALICE, ADMIN, MANAGER];
const USERS_BY_ID = new Map(USERS.map((user) => [user.id, user]));

const TICKET = {
  id: 'ticket-1',
  ticket_key: 'CHG-1',
  ticket_type: 'change_request',
  title: 'Upgrade database',
  description: '',
  status: 'submitted',
  priority: 'medium',
  requester_id: null,
  requester_email: 'carol@example.com',
  requester_name: 'Carol',
  assignee_id: null,
  assignee_group_id: null,
  details: { change_type: 'normal' },
  version: 1,
  is_archived: false,
  created_at: '2026-12-05T08:00:00Z',
  updated_at: '2026-12-05T08:00:00Z',
  closed_at: null,
} as TicketRecord;

function makeStep(overrides: Partial<TicketApprovalRecord> = {}): TicketApprovalRecord {
  return {
    id: 'step-1',
    ticket_id: TICKET.id,
    from_policy: true,
    step_order: 1,
    title: 'CAB',
    gated_statuses: ['scheduled', 'in_progress'],
    required_count: 1,
    status: 'pending',
    created_at: '2026-12-05T09:00:00Z',
    decisions: [
      { id: 'd-1', approver_id: ALICE.id, decision: 'pending', comment: null, decided_at: null },
    ],
    ...overrides,
  };
}

/** `step` as its local SQLite row. */
function toApprovalRow(step: TicketApprovalRecord) {
  return {
    ...step,
    from_policy: 1,
    gated_statuses: JSON.stringify(step.gated_statuses),
    decisions: JSON.stringify(step.decisions),
  };
}

/** Local database holding a change of type `changeType` and its approval `step`. */
function makeApprovalDb(step: TicketApprovalRecord, changeType = 'normal', closed = false) {
  const execute = vi.fn(async (_sql: string, _params: unknown[]) => ({}));
  const getAll = vi.fn(async (sql: string) => {
    if (sql.includes('FROM ticket_approvals')) {
      return [toApprovalRow(step)];
    }
    return sql.includes('details FROM tickets') && !(closed && sql.includes('closed_at IS NULL'))
      ? [{ ticket_type: TICKET.ticket_type, details: JSON.stringify({ change_type: changeType }) }]
      : [];
  });
  return { db: { execute, getAll } as unknown as CommonPowerSyncDatabase, execute };
}

const APPROVED_STEP = makeStep({
  status: 'approved',
  decisions: [
    { id: 'd-1', approver_id: ALICE.id, decision: 'approved', comment: null, decided_at: null },
  ],
});

describe('Approval rules', () => {
  it('orders steps, finds blocking ones, and detects edits that void an approval', () => {
    const first = makeStep();
    const second = makeStep({ id: 'step-2', step_order: 2 });
    expect(isCurrentStep(first, [first, second])).toBe(true);
    expect(isCurrentStep(second, [first, second])).toBe(false);
    expect(isCurrentStep(second, [makeStep({ status: 'approved' }), second])).toBe(true);

    expect(findBlockingStep([first], 'submitted', 'scheduled')).toBe(first);
    expect(findBlockingStep([first], 'submitted', 'draft')).toBeUndefined();
    expect(findBlockingStep([first], 'scheduled', 'in_progress')).toBeUndefined();
    for (const status of ['approved', 'overridden', 'cancelled'] as const) {
      expect(findBlockingStep([makeStep({ status })], 'submitted', 'scheduled')).toBeUndefined();
    }

    expect(editVoidsApproval([first], false)).toBe(false);
    expect(editVoidsApproval([APPROVED_STEP], false)).toBe(true);
    expect(editVoidsApproval([APPROVED_STEP], true)).toBe(true);
    expect(editVoidsApproval([{ ...APPROVED_STEP, status: 'cancelled' }], false)).toBe(false);
    // An override lasts as long as the change is an emergency.
    const overridden = [APPROVED_STEP, makeStep({ status: 'overridden' })];
    expect(editVoidsApproval(overridden, true)).toBe(false);
    expect(editVoidsApproval(overridden, false)).toBe(true);
  });

  it('filters tickets waiting for a user and maps synced rows', () => {
    const { sql, params } = buildActiveTicketsQuery({ approverId: ALICE.id });
    expect(sql).toContain('FROM ticket_approval_decisions d');
    expect(sql).toContain('t.closed_at IS NULL');
    expect(params).toEqual([ALICE.id]);

    const step = makeStep();
    expect(mapApprovalRow(toApprovalRow(step))).toEqual(step);
  });

  it('rejects a blocked status before writing it locally', async () => {
    const execute = vi.fn(async () => ({}));
    const getAll = vi.fn(async () => [
      {
        title: 'CAB',
        status: 'pending',
        gated_statuses: '["scheduled"]',
        current: 'submitted',
      },
    ]);
    const db = { execute, getAll } as unknown as CommonPowerSyncDatabase;
    await expect(updateTicketOptimistic(db, TICKET.id, { status: 'scheduled' })).rejects.toThrow(
      '"CAB" must be approved first',
    );
    expect(execute).not.toHaveBeenCalled();
    await updateTicketOptimistic(db, TICKET.id, { status: 'draft' });
    expect(execute).toHaveBeenCalledTimes(1);
  });

  it.each([
    { title: 'New title' },
    { description: 'New description' },
    { details: { change_type: 'standard' } },
  ])('refuses an edit that would void an approval unless allowed: %o', async (patch) => {
    const { db, execute } = makeApprovalDb(APPROVED_STEP);
    await expect(updateTicketOptimistic(db, TICKET.id, patch)).rejects.toThrow(
      'would void an approval',
    );
    expect(execute).not.toHaveBeenCalled();

    await updateTicketOptimistic(db, TICKET.id, patch, DEFAULT_TICKET_SCHEMA, {
      allowVoidingApproval: true,
    });
    expect(execute).toHaveBeenCalledTimes(1);
  });

  it('accepts edits that leave approvals alone', async () => {
    const approved = makeApprovalDb(APPROVED_STEP);
    await updateTicketOptimistic(approved.db, TICKET.id, { priority: 'high' });
    expect(approved.execute).toHaveBeenCalledTimes(1);

    const undecided = makeApprovalDb(makeStep());
    await updateTicketOptimistic(undecided.db, TICKET.id, { title: 'New title' });
    expect(undecided.execute).toHaveBeenCalledTimes(1);

    // A closed ticket keeps its approvals until it is reopened.
    const closed = makeApprovalDb(APPROVED_STEP, 'normal', true);
    await updateTicketOptimistic(closed.db, TICKET.id, { title: 'New title' });
    expect(closed.execute).toHaveBeenCalledTimes(1);
  });

  it('keeps an override as long as the edited ticket is an emergency change', async () => {
    const { db, execute } = makeApprovalDb(makeStep({ status: 'overridden' }), 'emergency');
    await updateTicketOptimistic(db, TICKET.id, { title: 'New title' });
    await updateTicketOptimistic(db, TICKET.id, {
      details: { change_type: 'emergency', risk_level: 'high' },
    });
    expect(execute).toHaveBeenCalledTimes(2);
    await expect(
      updateTicketOptimistic(db, TICKET.id, { details: { change_type: 'normal' } }),
    ).rejects.toThrow('would void an approval');
    expect(execute).toHaveBeenCalledTimes(2);
  });

  it('shows approver names in the audit history', () => {
    const ctx = {
      ticketType: 'change_request' as const,
      schema: DEFAULT_TICKET_SCHEMA,
      userNames: new Map([[ALICE.id, 'Ops Alice']]),
      ticketNames: new Map(),
    };
    expect(formatAuditDiffValue('approver_ids', [ALICE.id, 'gone'], ctx)).toBe('Ops Alice, gone');
  });
});

describe('Approval screens', () => {
  const originalFetch = globalThis.fetch;
  const fetchMock = vi.fn();
  const requests = () =>
    (fetchMock.mock.calls as [string, RequestInit][])
      .filter(([, init]) => init?.method && init.method !== 'GET')
      .map(([url, init]) => ({
        call: `${init.method} ${url}`,
        body: init.body ? (JSON.parse(String(init.body)) as unknown) : undefined,
      }));

  beforeEach(() => {
    clearAuthSession();
    setAccessToken('token');
    fetchMock.mockReset();
    fetchMock.mockImplementation(async () => jsonResponse({}));
    globalThis.fetch = fetchMock as unknown as typeof fetch;
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
  });

  function renderPanel(
    approvals: TicketApprovalRecord[],
    { user = ALICE, ticket = TICKET, readOnly = false } = {},
  ) {
    render(
      <ApprovalsPanel
        ticket={ticket}
        approvals={approvals}
        currentUserId={user.id}
        usersById={USERS_BY_ID}
        groups={[]}
        schema={DEFAULT_TICKET_SCHEMA}
        readOnly={readOnly}
      />,
    );
  }

  it('lets an approver vote, with a comment to reject', async () => {
    renderPanel([makeStep()]);
    const reject = screen.getByRole<HTMLButtonElement>('button', { name: 'Reject' });
    expect(reject.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText(/Comment/), { target: { value: 'Too risky' } });
    fireEvent.click(reject);
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Reject' })).toBeNull());
    expect(requests()).toEqual([
      {
        call: 'POST /api/v1/approvals/step-1/decide',
        body: { decision: 'reject', comment: 'Too risky' },
      },
    ]);
  });

  it('keeps the vote controls and shows the reason when the server refuses', async () => {
    fetchMock.mockImplementation(async () =>
      jsonResponse({ code: 'conflict', message: 'this approval is no longer pending' }, 409),
    );
    renderPanel([makeStep()]);
    fireEvent.click(screen.getByRole('button', { name: 'Approve' }));
    expect(await screen.findByText('this approval is no longer pending')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Approve' })).toBeTruthy();
  });

  it('offers no vote to others, for later steps, or while read-only', () => {
    renderPanel([makeStep()], { user: ADMIN });
    expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull();
    cleanup();
    const other = makeStep({ decisions: [] });
    renderPanel([other, makeStep({ id: 'step-2', step_order: 2 })]);
    expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull();
    cleanup();
    renderPanel([makeStep()], { readOnly: true });
    expect(screen.queryAllByRole('button')).toEqual([]);
  });

  it('leaves policy steps and overrides to admins', async () => {
    const emergency = { ...TICKET, details: { change_type: 'emergency' } } as TicketRecord;
    renderPanel([makeStep()], { ticket: emergency });
    expect(screen.queryByRole('button', { name: 'Cancel approval CAB' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Emergency Override' })).toBeNull();
    cleanup();

    renderPanel([makeStep()], { ticket: emergency, user: ADMIN });
    expect(screen.getByRole('button', { name: 'Cancel approval CAB' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Emergency Override' }));
    fireEvent.change(screen.getByLabelText(/Why can this change/), {
      target: { value: 'Outage' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Override Approvals' }));
    await waitFor(() =>
      expect(requests()).toEqual([
        {
          call: 'POST /api/v1/tickets/ticket-1/approvals/override',
          body: { reason: 'Outage' },
        },
      ]),
    );
  });

  it('offers another override while the change is an open emergency', () => {
    const emergency = { ...TICKET, details: { change_type: 'emergency' } } as TicketRecord;
    const steps = [makeStep({ status: 'overridden' }), makeStep({ id: 'step-2', title: 'Later' })];
    renderPanel(steps, { ticket: emergency, user: ADMIN });
    expect(screen.getByRole('button', { name: 'Emergency Override' })).toBeTruthy();
    cleanup();
    renderPanel(steps, { ticket: { ...emergency, status: 'closed' }, user: ADMIN });
    expect(screen.queryByRole('button', { name: 'Emergency Override' })).toBeNull();
  });

  it('adds a step by hand with a portal approver', async () => {
    renderPanel([]);
    fireEvent.click(screen.getByRole('button', { name: 'Add Approval' }));
    const form = screen.getByRole('form', { name: 'New approval' });
    const submit = within(form).getByRole<HTMLButtonElement>('button', {
      name: 'Request Approval',
    });
    fireEvent.change(within(form).getByLabelText('Title'), { target: { value: 'Owner' } });
    selectRadixOption('Approvers', /Manager Max/, form);
    expect(submit.disabled).toBe(true);
    fireEvent.click(within(form).getByLabelText('Completed'));
    fireEvent.click(submit);
    await waitFor(() =>
      expect(requests()).toEqual([
        {
          call: 'POST /api/v1/tickets/ticket-1/approvals',
          body: {
            title: 'Owner',
            approver_user_ids: [MANAGER.id],
            approver_group_ids: [],
            quorum_mode: 'any',
            required_count: 1,
            gated_statuses: ['completed'],
          },
        },
      ]),
    );
  });

  it('hides cancelled steps until asked', () => {
    renderPanel([makeStep({ status: 'cancelled', title: 'Old' })]);
    expect(screen.queryByText('Old')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Show 1 cancelled' }));
    expect(screen.getByText('Old')).toBeTruthy();
  });

  it('disables blocked statuses in the ticket view and warns before voiding an approval', () => {
    const renderDetail = (step: TicketApprovalRecord, changeType = 'normal') =>
      render(
        <TicketDetail
          ticket={{ ...TICKET, details: { change_type: changeType } } as TicketRecord}
          comments={[]}
          links={[]}
          approvals={[step]}
          currentUserId={ALICE.id}
          operators={[ALICE]}
          usersById={USERS_BY_ID}
          db={{ execute: vi.fn() } as unknown as CommonPowerSyncDatabase}
        />,
      );
    renderDetail(makeStep());
    expect(screen.queryByRole('note')).toBeNull();
    fireEvent.click(screen.getByRole('combobox', { name: 'Status' }));
    const option = (name: string) =>
      within(screen.getByRole('listbox')).getByRole('option', { name });
    expect(option('Scheduled').getAttribute('aria-disabled')).toBe('true');
    expect(option('Draft').getAttribute('aria-disabled')).toBeNull();
    cleanup();

    renderDetail(APPROVED_STEP);
    expect(screen.getByRole('note').textContent).toContain('voids the approval');
    cleanup();

    renderDetail(makeStep({ status: 'overridden' }), 'emergency');
    expect(screen.getByRole('note').textContent).toContain('voids the override');
  });

  it('saves edits of an approved ticket in the ticket view', async () => {
    const { db, execute } = makeApprovalDb(APPROVED_STEP);
    render(
      <TicketDetail
        ticket={TICKET}
        comments={[]}
        links={[]}
        approvals={[APPROVED_STEP]}
        currentUserId={ALICE.id}
        operators={[ALICE]}
        usersById={USERS_BY_ID}
        db={db}
      />,
    );
    const writes = () => execute.mock.calls.map(([sql]) => sql);

    fireEvent.change(screen.getByLabelText('Ticket title'), { target: { value: 'New title' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save Title' }));
    await waitFor(() => expect(writes().at(-1)).toContain('SET title = ?'));

    fireEvent.change(screen.getByLabelText('Description'), { target: { value: 'New text' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save Description' }));
    await waitFor(() => expect(writes().at(-1)).toContain('SET description = ?'));

    fireEvent.change(screen.getByLabelText(/rollback plan/i), { target: { value: 'Restore' } });
    fireEvent.click(screen.getByRole('button', { name: /save details/i }));
    await waitFor(() => expect(writes().at(-1)).toContain('SET details = ?'));
  });

  it('clears targets that equal the new request status', async () => {
    fetchMock.mockImplementation(async () => jsonResponse(pageOf([])));
    render(<ApprovalPoliciesView users={USERS} groups={[]} schema={DEFAULT_TICKET_SCHEMA} />);
    fireEvent.click(await screen.findByRole('button', { name: 'New Policy' }));
    const form = screen.getByRole('form', { name: 'New approval policy' });
    fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'CAB' } });
    selectRadixOption('Approvers', /Manager Max/, form);
    // `draft` is the default target of a rejected change.
    selectRadixOption('Request approval in', 'Draft', form);
    fireEvent.click(within(form).getByRole('button', { name: 'Save Policy' }));
    await waitFor(() => expect(requests()).toHaveLength(1));
    expect(requests()[0].body).toMatchObject({
      trigger_status: 'draft',
      on_approved_status: 'scheduled',
      on_rejected_status: null,
    });
  });

  it('creates and deactivates policies', async () => {
    const policy: ApprovalPolicyRecord = {
      id: 'policy-1',
      name: 'CAB',
      ticket_type: 'change_request',
      criteria: { change_type: 'normal' },
      trigger_status: 'submitted',
      gated_statuses: ['scheduled'],
      on_approved_status: 'scheduled',
      on_rejected_status: null,
      quorum_mode: 'min_count',
      required_count: 2,
      step_order: 1,
      is_active: true,
      approver_user_ids: [MANAGER.id],
      approver_group_ids: [],
      created_at: '2026-12-05T08:00:00Z',
      updated_at: '2026-12-05T08:00:00Z',
    };
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) =>
      jsonResponse((init?.method ?? 'GET') === 'GET' ? pageOf([policy]) : policy),
    );
    render(<ApprovalPoliciesView users={USERS} groups={[]} schema={DEFAULT_TICKET_SCHEMA} />);
    expect(await screen.findByText('Change Type: Normal')).toBeTruthy();
    expect(screen.getByText('At least 2: Manager Max')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Deactivate' }));
    await waitFor(() => expect(requests()).toHaveLength(1));
    expect(requests()[0]).toMatchObject({
      call: 'PUT /api/v1/approval-policies/policy-1',
      body: { is_active: false, criteria: { change_type: 'normal' }, required_count: 2 },
    });

    fireEvent.click(await screen.findByRole('button', { name: 'New Policy' }));
    const form = screen.getByRole('form', { name: 'New approval policy' });
    fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'Access' } });
    selectRadixOption('Ticket type', 'Request', form);
    fireEvent.click(within(form).getByRole('button', { name: 'Add Condition' }));
    selectRadixOption('Field', 'Request Category', form);
    fireEvent.change(within(form).getByLabelText('Value'), { target: { value: 'access' } });
    selectRadixOption('Approvers', /Manager Max/, form);
    fireEvent.click(within(form).getByRole('button', { name: 'Save Policy' }));
    await waitFor(() => expect(requests()).toHaveLength(2));
    expect(requests()[1]).toMatchObject({
      call: 'POST /api/v1/approval-policies',
      body: {
        name: 'Access',
        ticket_type: 'request',
        criteria: { request_category: 'access' },
        trigger_status: 'new',
        gated_statuses: ['in_progress', 'fulfilled'],
        on_approved_status: 'in_progress',
        on_rejected_status: 'rejected',
        approver_user_ids: [MANAGER.id],
      },
    });
  });
});
