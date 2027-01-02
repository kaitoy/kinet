import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AutomationExecutionItem, AutomationRuleResponse } from '@/generated/api/types.gen';
import { jsonResponse, pageOf } from '@/test-utils/apiResponse';
import { selectRadixOption } from '@/test-utils/radix';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import { DEFAULT_TICKET_SCHEMA } from '../../shared/ticketSchema';
import type { TicketAuditLogRecord, TicketRecord, UserRecord } from '../../shared/types';
import { AutomationRulesView } from '../components/AutomationRulesView';
import { TicketAuditHistory } from '../components/TicketAuditHistory';
import { resolveUsers } from '../hooks/useResolvedNames';
import { ReadOnlyProvider } from '../readOnly';

const PATH = '/api/v1/automation-rules';
const ALICE: UserRecord = {
  id: '01950000-0000-7000-8000-00000000a11c',
  display_name: 'Ops Alice',
  email: 'alice@kinet.local',
  role: 'operator',
  is_active: true,
  avatar_style: 'emblem',
  updated_at: '2026-12-05T08:00:00Z',
};

function makeRule(patch: Partial<AutomationRuleResponse> = {}): AutomationRuleResponse {
  return {
    id: 'rule-1',
    name: 'Route VPN',
    description: 'For the network team',
    enabled: true,
    execution_order: 0,
    trigger_type: 'ticket_created',
    conditions: [
      { field: 'ticket_type', op: 'is', values: ['incident'] },
      { field: 'title', op: 'contains', values: ['vpn', 'wifi'] },
    ],
    actions: [
      { type: 'set_field', field: 'assignee_id', value: ALICE.id },
      { type: 'add_comment', visibility: 'internal', body: 'Routed.' },
    ],
    created_by: 'admin',
    updated_by: 'admin',
    created_at: '2027-01-02T08:00:00Z',
    updated_at: '2027-01-02T08:00:00Z',
    ...patch,
  };
}
const SECOND = makeRule({ id: 'rule-2', name: 'Escalate', execution_order: 1, enabled: false });

const EXECUTION: AutomationExecutionItem = {
  id: 'execution-1',
  rule_id: 'rule-1',
  rule_name: 'Route VPN',
  ticket_id: 'ticket-1',
  ticket_key: 'INC-7',
  trigger_event: 'ticket_created',
  status: 'matched',
  actions_applied: [{ type: 'set_field', field: 'priority', before: 'low', after: 'high' }],
  error_message: null,
  executed_at: '2027-01-02T09:00:00Z',
};

const fetchMock = vi.fn();

/** Requests other than `GET`, with their JSON bodies. */
function requests(): { call: string; body: unknown }[] {
  return fetchMock.mock.calls
    .filter(([, init]) => (init?.method ?? 'GET') !== 'GET')
    .map(([url, init]) => ({
      call: `${init.method} ${url}`,
      body: init.body === undefined ? undefined : JSON.parse(init.body),
    }));
}

function renderView(readOnly = false) {
  return render(
    <ReadOnlyProvider value={readOnly}>
      <AutomationRulesView operators={[ALICE]} groups={[]} schema={DEFAULT_TICKET_SCHEMA} />
    </ReadOnlyProvider>,
  );
}

describe('automation rules', () => {
  beforeEach(() => {
    setAccessToken('token');
    fetchMock.mockReset();
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (url === `${PATH}/dry-run`) {
        return jsonResponse({
          ticket_id: 'ticket-1',
          ticket_key: 'INC-7',
          conditions: [true],
          status: 'matched',
          actions_applied: EXECUTION.actions_applied,
          error_message: null,
        });
      }
      if (url.startsWith(`${PATH}/executions`)) {
        return jsonResponse(pageOf([EXECUTION]));
      }
      return jsonResponse(
        (init?.method ?? 'GET') === 'GET' ? pageOf([makeRule(), SECOND]) : makeRule(),
      );
    });
    vi.stubGlobal('fetch', fetchMock);
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    vi.unstubAllGlobals();
  });

  it('describes rules and switches, moves, and deletes them', async () => {
    renderView();
    const first = await screen.findByLabelText('Rule Route VPN');
    expect(within(first).getByText('When a ticket is created')).toBeTruthy();
    expect(within(first).getByText('Ticket type is Incident')).toBeTruthy();
    expect(within(first).getByText('Title contains vpn or wifi')).toBeTruthy();
    expect(within(first).getByText('Set Assignee to Ops Alice')).toBeTruthy();
    expect(within(first).getByText('Add an internal comment: Routed.')).toBeTruthy();

    fireEvent.click(screen.getByRole('switch', { name: 'Enable Escalate' }));
    await waitFor(() => expect(requests()).toHaveLength(1));
    expect(requests()[0]).toMatchObject({
      call: `PUT ${PATH}/rule-2`,
      body: { name: 'Escalate', enabled: true, conditions: SECOND.conditions },
    });

    const up = screen.getByRole<HTMLButtonElement>('button', { name: 'Move Route VPN up' });
    expect(up.disabled).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'Move Escalate up' }));
    await waitFor(() => expect(requests()).toHaveLength(2));
    expect(requests()[1]).toEqual({
      call: `POST ${PATH}/reorder`,
      body: { ids: ['rule-2', 'rule-1'] },
    });

    fireEvent.click(screen.getByRole('button', { name: 'Delete Route VPN' }));
    await waitFor(() => expect(requests()).toHaveLength(3));
    expect(requests()[2].call).toBe(`DELETE ${PATH}/rule-1`);
  });

  it('builds a rule from conditions and actions', async () => {
    renderView();
    fireEvent.click(await screen.findByRole('button', { name: 'New Rule' }));
    const form = screen.getByRole('form', { name: 'New automation rule' });
    const save = within(form).getByRole<HTMLButtonElement>('button', { name: 'Save Rule' });
    fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'Urgent' } });
    expect(save.disabled).toBe(true);
    selectRadixOption('When', 'A comment is added', form);

    fireEvent.click(within(form).getByRole('button', { name: 'Add Condition' }));
    const first = within(form).getByRole('group', { name: 'Condition 1' });
    selectRadixOption('Field', 'Ticket type', first);
    fireEvent.click(within(first).getByRole('checkbox', { name: 'Incident' }));
    fireEvent.click(within(form).getByRole('button', { name: 'Add Condition' }));
    const second = within(form).getByRole('group', { name: 'Condition 2' });
    selectRadixOption('Field', 'Title', second);
    selectRadixOption('Comparison', 'contains', second);
    fireEvent.change(within(second).getByLabelText('Values, one per line'), {
      target: { value: 'vpn\n\n wifi ' },
    });
    fireEvent.click(within(form).getByRole('button', { name: 'Add Condition' }));
    const third = within(form).getByRole('group', { name: 'Condition 3' });
    selectRadixOption('Field', 'Comment author', third);
    fireEvent.click(within(third).getByRole('checkbox', { name: 'Requester' }));

    fireEvent.click(within(form).getByRole('button', { name: 'Add Field Change' }));
    const change = within(form).getByRole('group', { name: 'Action 1' });
    selectRadixOption('Field', 'Status', change);
    // Only statuses of the chosen ticket type are offered.
    fireEvent.click(within(change).getByRole('combobox', { name: 'New value' }));
    expect(screen.queryByRole('option', { name: 'Answered' })).toBeNull();
    fireEvent.click(screen.getByRole('option', { name: 'In Progress' }));
    fireEvent.click(within(form).getByRole('button', { name: 'Add Comment' }));
    const comment = within(form).getByRole('group', { name: 'Action 2' });
    expect(save.disabled).toBe(true);
    fireEvent.change(within(comment).getByLabelText('Comment'), { target: { value: 'On it' } });

    fireEvent.click(save);
    await waitFor(() => expect(requests()).toHaveLength(1));
    expect(requests()[0]).toEqual({
      call: `POST ${PATH}`,
      body: {
        name: 'Urgent',
        description: '',
        enabled: true,
        trigger_type: 'comment_added',
        idle_hours: null,
        conditions: [
          { field: 'ticket_type', op: 'is', values: ['incident'] },
          { field: 'title', op: 'contains', values: ['vpn', 'wifi'] },
          { field: 'comment_author', op: 'is', values: ['requester'] },
        ],
        actions: [
          { type: 'set_field', field: 'status', value: 'in_progress' },
          { type: 'add_comment', visibility: 'internal', body: 'On it' },
        ],
      },
    });
  });

  it('keeps a rule as it is when it is edited and saved', async () => {
    const rule = makeRule({
      conditions: [
        { field: 'assignee_group_id', op: 'is_empty', values: [] },
        { field: 'details.severity', op: 'is_not', values: ['sev4'] },
      ],
      actions: [
        { type: 'set_field', field: 'assignee_id', value: null },
        { type: 'set_field', field: 'details.severity', value: 'sev1' },
      ],
    });
    fetchMock.mockImplementation(async (url: string) =>
      jsonResponse(pageOf<unknown>(url.startsWith(`${PATH}/executions`) ? [] : [rule])),
    );
    renderView();
    fireEvent.click(await screen.findByRole('button', { name: 'Edit Route VPN' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save Rule' }));
    await waitFor(() => expect(requests()).toHaveLength(1));
    expect(requests()[0].body).toMatchObject({
      description: rule.description,
      conditions: rule.conditions,
      actions: rule.actions,
    });
  });

  it('keeps open forms when another rule is switched, moved, or deleted', async () => {
    renderView();
    fireEvent.click(await screen.findByRole('button', { name: 'New Rule' }));
    fireEvent.click(screen.getByRole('button', { name: 'Edit Route VPN' }));
    for (const form of ['New automation rule', 'Edit Route VPN']) {
      const name = within(screen.getByRole('form', { name: form })).getByLabelText('Name');
      fireEvent.change(name, { target: { value: 'Half-written' } });
    }
    const others: [string, string][] = [
      ['switch', 'Enable Escalate'],
      ['button', 'Move Escalate up'],
      ['button', 'Delete Escalate'],
    ];
    for (const [index, [role, name]] of others.entries()) {
      const control = screen.getByRole<HTMLButtonElement>(role, { name });
      await waitFor(() => expect(control.disabled).toBe(false));
      const loads = () => fetchMock.mock.calls.filter(([url]) => url.includes('limit=100')).length;
      const before = loads();
      fireEvent.click(control);
      await waitFor(() => expect(loads()).toBe(before + 1));
      expect(requests()).toHaveLength(index + 1);
      expect(screen.getAllByDisplayValue('Half-written')).toHaveLength(2);
    }

    // Saving closes only the form that was saved.
    const edit = screen.getByRole('form', { name: 'Edit Route VPN' });
    fireEvent.click(within(edit).getByRole('button', { name: 'Save Rule' }));
    await waitFor(() => expect(screen.queryByRole('form', { name: 'Edit Route VPN' })).toBeNull());
    expect(screen.getByRole('form', { name: 'New automation rule' })).toBeTruthy();
  });

  it('does not overwrite what another admin changed meanwhile', async () => {
    let rule = SECOND;
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (init?.method === 'PUT') {
        return jsonResponse({ code: 'conflict', message: 'the rule has changed meanwhile' }, 409);
      }
      return jsonResponse(pageOf<unknown>(url.startsWith(`${PATH}/executions`) ? [] : [rule]));
    });
    renderView();
    const toggle = await screen.findByRole('switch', { name: 'Enable Escalate' });
    rule = { ...SECOND, name: 'Escalate now', updated_at: '2027-01-02T10:00:00Z' };
    fireEvent.click(toggle);
    expect(await screen.findByText(/the rule has changed meanwhile/)).toBeTruthy();
    expect(requests()[0].body).toMatchObject({ updated_at: SECOND.updated_at });

    // The list shows the newer rule, and the next try is based on it.
    fireEvent.click(await screen.findByRole('button', { name: 'Edit Escalate now' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save Rule' }));
    await waitFor(() => expect(requests()).toHaveLength(2));
    expect(requests()[1].body).toMatchObject({ updated_at: rule.updated_at });
  });

  it('can set options of a multi-select field that a rule clears', async () => {
    const schema = {
      fields: DEFAULT_TICKET_SCHEMA.fields.map((field) =>
        field.field_key === 'severity' ? { ...field, field_kind: 'multi_select' as const } : field,
      ),
    };
    const rule = makeRule({
      actions: [{ type: 'set_field', field: 'details.severity', value: null }],
    });
    fetchMock.mockImplementation(async (url: string) =>
      jsonResponse(pageOf<unknown>(url.startsWith(`${PATH}/executions`) ? [] : [rule])),
    );
    render(<AutomationRulesView operators={[ALICE]} groups={[]} schema={schema} />);
    fireEvent.click(await screen.findByRole('button', { name: 'Edit Route VPN' }));
    const action = screen.getByRole('group', { name: 'Action 1' });
    fireEvent.click(within(action).getByRole('checkbox', { name: /sev1/i }));
    fireEvent.click(screen.getByRole('button', { name: 'Save Rule' }));
    await waitFor(() => expect(requests()).toHaveLength(1));
    expect(requests()[0].body).toMatchObject({
      actions: [{ type: 'set_field', field: 'details.severity', value: ['sev1'] }],
    });
  });

  it('updates linked tickets and notifies people', async () => {
    renderView();
    fireEvent.click(await screen.findByRole('button', { name: 'New Rule' }));
    const form = screen.getByRole('form', { name: 'New automation rule' });
    fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'Tell' } });

    fireEvent.click(within(form).getByRole('button', { name: 'Add Linked Ticket Update' }));
    const linked = within(form).getByRole('group', { name: 'Action 1' });
    fireEvent.click(within(linked).getByRole('checkbox', { name: 'Incident' }));
    fireEvent.click(within(linked).getByRole('checkbox', { name: 'Caused By' }));
    selectRadixOption('New status', 'Resolved', linked);
    fireEvent.click(within(form).getByRole('button', { name: 'Add Notification' }));
    const notify = within(form).getByRole('group', { name: 'Action 2' });
    fireEvent.click(within(notify).getByRole('checkbox', { name: 'Ops Alice' }));
    const save = within(form).getByRole<HTMLButtonElement>('button', { name: 'Save Rule' });
    expect(save.disabled).toBe(true);
    fireEvent.change(within(notify).getByLabelText('Message'), { target: { value: 'Look' } });
    fireEvent.click(save);
    await waitFor(() => expect(requests()).toHaveLength(1));
    expect(requests()[0].body).toMatchObject({
      actions: [
        {
          type: 'update_linked_tickets',
          ticket_types: ['incident'],
          link_types: ['caused_by'],
          status: 'resolved',
          comment: null,
        },
        { type: 'notify', user_ids: [ALICE.id], group_ids: [], message: 'Look' },
      ],
    });
  });

  it('asks before a rule runs on tickets that are overdue already', async () => {
    const idle = makeRule({
      name: 'Close stale',
      enabled: false,
      trigger_type: 'status_idle',
      idle_hours: 48,
      conditions: [{ field: 'status', op: 'is', values: ['answered'] }],
      actions: [
        { type: 'update_linked_tickets', status: null, comment: { visibility: 'internal', body: 'Hi' } },
        { type: 'notify', user_ids: [ALICE.id], group_ids: [], message: 'Look' },
      ],
    });
    let tickets = 12;
    fetchMock.mockImplementation(async (url: string) => {
      if (url === `${PATH}/count-idle`) {
        return jsonResponse({ tickets });
      }
      return jsonResponse(pageOf<unknown>(url.startsWith(`${PATH}/executions`) ? [] : [idle]));
    });
    renderView();
    expect(await screen.findByText('When a ticket stays in a status for 48 hours')).toBeTruthy();
    expect(screen.getByText('On linked tickets: add an internal comment: Hi')).toBeTruthy();
    expect(screen.getByText('Notify Ops Alice: Look')).toBeTruthy();

    fireEvent.click(screen.getByRole('switch', { name: 'Enable Close stale' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Run on 12 overdue tickets?' });
    expect(requests()).toEqual([
      {
        call: `POST ${PATH}/count-idle`,
        body: { rule_id: 'rule-1', rule: expect.objectContaining({ enabled: true, idle_hours: 48 }) },
      },
    ]);
    fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    expect(requests()).toHaveLength(1);

    fireEvent.click(screen.getByRole('switch', { name: 'Enable Close stale' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Enable Rule' }));
    await waitFor(() => expect(requests()).toHaveLength(3));
    expect(requests()[2]).toMatchObject({ call: `PUT ${PATH}/rule-1`, body: { enabled: true } });

    // Nothing to ask when no ticket is overdue.
    tickets = 0;
    fireEvent.click(screen.getByRole('switch', { name: 'Enable Close stale' }));
    await waitFor(() => expect(requests()).toHaveLength(5));
    expect(requests()[4].call).toBe(`PUT ${PATH}/rule-1`);
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  it('wants to know which status to watch', async () => {
    renderView();
    fireEvent.click(await screen.findByRole('button', { name: 'New Rule' }));
    const form = screen.getByRole('form', { name: 'New automation rule' });
    fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'Close' } });
    selectRadixOption('When', 'A ticket stays in a status', form);
    fireEvent.click(within(form).getByRole('button', { name: 'Add Comment' }));
    fireEvent.change(within(form).getByLabelText('Comment'), { target: { value: 'Bye' } });
    const save = within(form).getByRole<HTMLButtonElement>('button', { name: 'Save Rule' });
    expect(save.disabled).toBe(true);
    const status = within(form).getByRole('group', { name: 'Condition 1' });
    fireEvent.click(within(status).getByRole('checkbox', { name: 'Answered' }));
    expect(save.disabled).toBe(false);
  });

  it('tries a rule on a ticket without saving it', async () => {
    renderView();
    fireEvent.click(await screen.findByRole('button', { name: 'Edit Route VPN' }));
    const form = screen.getByRole('form', { name: 'Edit Route VPN' });
    fireEvent.change(within(form).getByLabelText('Ticket key'), { target: { value: 'INC-7' } });
    fireEvent.click(within(form).getByRole('button', { name: 'Test' }));
    const result = await within(form).findByRole('status');
    expect(result.textContent).toContain('The rule would run on INC-7');
    expect(result.textContent).toContain('Priority: Low → High');
    expect(requests()).toHaveLength(1);
    expect(requests()[0]).toMatchObject({
      call: `POST ${PATH}/dry-run`,
      body: { ticket_key: 'INC-7', rule: { name: 'Route VPN', trigger_type: 'ticket_created' } },
    });
  });

  it('shows what rules did', async () => {
    renderView();
    const table = await screen.findByRole('table', { name: 'Recent runs' });
    expect(await within(table).findByText('INC-7')).toBeTruthy();
    expect(within(table).getByText('Priority: Low → High')).toBeTruthy();
    expect(within(table).getByText('Applied')).toBeTruthy();
  });

  it('offers no changes while the workbench is read-only', async () => {
    renderView(true);
    await screen.findByLabelText('Rule Route VPN');
    for (const name of ['New Rule', 'Edit Route VPN', 'Delete Route VPN', 'Move Escalate up']) {
      expect(screen.queryByRole('button', { name })).toBeNull();
    }
    expect(screen.queryByRole('switch')).toBeNull();
    expect(screen.getByText('Disabled')).toBeTruthy();
  });

  it('marks changes by rules in the history of a ticket', async () => {
    const entry = (id: string, patch: Partial<TicketAuditLogRecord>): TicketAuditLogRecord => ({
      id,
      ticket_id: 'ticket-1',
      actor_id: ALICE.id,
      actor_display_name: 'Ops Alice',
      action: 'updated',
      diffs: {},
      request_id: null,
      created_at: '2027-01-02T08:00:00Z',
      ...patch,
    });
    fetchMock.mockImplementation(async () =>
      jsonResponse(
        pageOf([
          entry('1', { actor_display_name: 'Automation', automation_rule_name: 'Route VPN' }),
          entry('2', {}),
        ]),
      ),
    );
    render(
      <TicketAuditHistory
        ticket={{ id: 'ticket-1', ticket_type: 'incident' } as TicketRecord}
        active
        usersById={new Map()}
      />,
    );
    expect(await screen.findByText('Rule: Route VPN')).toBeTruthy();
    expect(screen.getAllByText(/^Rule: /)).toHaveLength(1);
  });

  it('knows which resolved user is the automation account', async () => {
    fetchMock.mockImplementation(async () =>
      jsonResponse([
        { id: 'auto', display_name: 'Automation', avatar_style: 'emblem', is_automation: true },
      ]),
    );
    expect((await resolveUsers(['auto'])).get('auto')?.is_automation).toBe(true);
  });
});
