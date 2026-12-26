import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import type { CommonPowerSyncDatabase } from '@powersync/web';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { DEFAULT_TICKET_SCHEMA } from '../../shared/ticketSchema';
import type { TicketFieldDefinition, TicketRecord, TicketSchemaBundle, UserRecord } from '../../shared/types';
import { TicketSchemaProvider } from '../TicketSchemaContext';
import { ArchiveSearchView } from '../components/ArchiveSearchView';
import { CreateTicketModal } from '../components/CreateTicketModal';
import { TicketDetail } from '../components/TicketDetail';
import { TicketList } from '../components/TicketList';
import { resetDecisionSuggestionsCacheForTests } from '../hooks/useTicketSuggestions';
import { jsonResponse, pageOf } from '@/test-utils/apiResponse';
import { selectRadixOption } from '@/test-utils/radix';


function makeDynamicOpsSchema(): TicketSchemaBundle {
  const fields: TicketFieldDefinition[] = [
    ...DEFAULT_TICKET_SCHEMA.fields.map((field) => {
      if (field.storage_kind === 'priority') {
        return {
          ...field,
          default_value: 'p0_blocker',
          options: [
            {
              id: 'opt-p0',
              field_definition_id: field.id,
              option_key: 'p0_blocker',
              label: 'P0 Blocker',
              description: null,
              display_order: 0,
              is_active: true,
              is_closed: false,
              is_initial: false,
              is_reopen_target: false,
            },
            ...field.options.map((opt, idx) => ({ ...opt, display_order: idx + 1 })),
            {
              id: 'opt-p9',
              field_definition_id: field.id,
              option_key: 'legacy_p9',
              label: 'Legacy P9',
              description: null,
              display_order: 99,
              is_active: false,
              is_closed: false,
              is_initial: false,
              is_reopen_target: false,
            },
          ],
        };
      }
      if (field.storage_kind === 'status' && field.scope === 'incident') {
        return {
          ...field,
          options: [
            {
              id: 'st-awaiting',
              field_definition_id: field.id,
              option_key: 'awaiting_vendor',
              label: 'Awaiting Vendor',
              description: null,
              display_order: 0,
              is_active: true,
              is_closed: false,
              is_initial: true,
              is_reopen_target: false,
            },
            ...field.options.map((opt, idx) => ({
              ...opt,
              is_initial: false,
              display_order: idx + 1,
            })),
            {
              id: 'st-old-open',
              field_definition_id: field.id,
              option_key: 'old_open',
              label: 'Old Open',
              description: null,
              display_order: 99,
              is_active: false,
              is_closed: false,
              is_initial: false,
              is_reopen_target: false,
            },
          ],
        };
      }
      return field;
    }),
    {
      id: 'fld-sla',
      field_key: 'sla_hours',
      label: 'SLA Hours',
      scope: 'global',
      field_kind: 'number',
      storage_kind: 'detail',
      is_system: false,
      is_required: false,
      default_value: 4,
      placeholder: '4',
      display_order: 1,
      requester_visible: false,
      is_active: true,
      options: [],
    },
    {
      id: 'fld-escalated',
      field_key: 'escalated',
      label: 'Escalated',
      scope: 'global',
      field_kind: 'boolean',
      storage_kind: 'detail',
      is_system: false,
      is_required: false,
      default_value: null,
      placeholder: null,
      display_order: 2,
      requester_visible: false,
      is_active: true,
      options: [],
    },
    {
      id: 'fld-tags',
      field_key: 'tags',
      label: 'Tags',
      scope: 'global',
      field_kind: 'multi_select',
      storage_kind: 'detail',
      is_system: false,
      is_required: false,
      default_value: null,
      placeholder: null,
      display_order: 3,
      requester_visible: false,
      is_active: true,
      options: [
        {
          id: 'tag-billing',
          field_definition_id: 'fld-tags',
          option_key: 'billing',
          label: 'Billing',
          description: null,
          display_order: 0,
          is_active: true,
          is_closed: false,
          is_initial: false,
          is_reopen_target: false,
        },
        {
          id: 'tag-security',
          field_definition_id: 'fld-tags',
          option_key: 'security',
          label: 'Security',
          description: null,
          display_order: 1,
          is_active: true,
          is_closed: false,
          is_initial: false,
          is_reopen_target: false,
        },
        {
          id: 'tag-legacy',
          field_definition_id: 'fld-tags',
          option_key: 'legacy_tag',
          label: 'Legacy Tag',
          description: null,
          display_order: 2,
          is_active: false,
          is_closed: false,
          is_initial: false,
          is_reopen_target: false,
        },
      ],
    },
    {
      id: 'fld-component',
      field_key: 'component',
      label: 'Component',
      scope: 'incident',
      field_kind: 'select',
      storage_kind: 'detail',
      is_system: false,
      is_required: false,
      default_value: null,
      placeholder: null,
      display_order: 20,
      requester_visible: false,
      is_active: true,
      options: [
        {
          id: 'comp-api',
          field_definition_id: 'fld-component',
          option_key: 'api',
          label: 'Backend API',
          description: null,
          display_order: 0,
          is_active: true,
          is_closed: false,
          is_initial: false,
          is_reopen_target: false,
        },
        {
          id: 'comp-web',
          field_definition_id: 'fld-component',
          option_key: 'web',
          label: 'Web Frontend',
          description: null,
          display_order: 1,
          is_active: true,
          is_closed: false,
          is_initial: false,
          is_reopen_target: false,
        },
      ],
    },
    {
      id: 'fld-cost-center',
      field_key: 'cost_center',
      label: 'Cost Center',
      scope: 'incident',
      field_kind: 'text',
      storage_kind: 'detail',
      is_system: false,
      is_required: true,
      default_value: null,
      placeholder: 'CC-100',
      display_order: 21,
      requester_visible: false,
      is_active: true,
      options: [],
    },
  ];
  return { fields };
}

const OP_USER: UserRecord = {
  id: '01950000-0000-7000-8000-000000000010',
  display_name: 'Ops Alice',
  email: 'alice@kinet.local',
  role: 'operator',
  is_active: true,
  avatar_style: 'emblem',
  updated_at: '2026-12-08T00:00:00Z',
};

describe('Operator Workbench dynamic schema rendering', () => {
  const originalFetch = globalThis.fetch;

  afterEach(() => {
    cleanup();
    globalThis.fetch = originalFetch;
    resetDecisionSuggestionsCacheForTests();
    vi.restoreAllMocks();
  });

  it('CreateTicketModal renders custom priority, status, and typed fields, validates required, and omits unset boolean', async () => {
    const schema = makeDynamicOpsSchema();
    const executeMock = vi.fn(async () => ({ rows: { _array: [], length: 0 } }));
    const mockDb = { execute: executeMock } as unknown as CommonPowerSyncDatabase;

    render(
      <TicketSchemaProvider schema={schema}>
        <CreateTicketModal
          open={true}
          onClose={vi.fn()}
          initialTicketType="incident"
          users={[OP_USER]}
          operators={[OP_USER]}
          currentUserId={OP_USER.id}
          db={mockDb}
        />
      </TicketSchemaProvider>,
    );

    const statusTrigger = screen.getByRole('combobox', { name: /^status$/i });
    expect(statusTrigger.textContent).toContain('Awaiting Vendor');

    const prioTrigger = screen.getByRole('combobox', { name: /^priority$/i });
    expect(prioTrigger.textContent).toContain('P0 Blocker');

    fireEvent.change(screen.getByLabelText(/^title(\s*\*)?$/i), { target: { value: 'Dynamic outage' } });

    // Submit missing required Cost Center -> validation alert
    fireEvent.click(screen.getByRole('button', { name: /create ticket/i }));
    expect(screen.getByRole('alert').textContent).toMatch(/cost center/i);
    expect(executeMock).not.toHaveBeenCalled();

    // Select Component then reset back to Not set (SELECT_EMPTY_VALUE sentinel round-trip)
    selectRadixOption(/^component$/i, 'Backend API');
    selectRadixOption(/^component$/i, 'Not set');

    // Fill Cost Center, select Billing tag, leave Escalated boolean unset (Not set)
    fireEvent.change(screen.getByLabelText(/cost center/i), { target: { value: 'CC-404' } });
    fireEvent.click(screen.getByLabelText('Billing'));
    fireEvent.click(screen.getByRole('button', { name: /create ticket/i }));

    await waitFor(() => expect(executeMock).toHaveBeenCalledTimes(1));
    const params = (executeMock.mock.calls[0] as unknown[])[1] as unknown[];
    expect(params[5]).toBe('awaiting_vendor');
    expect(params[6]).toBe('p0_blocker');
    expect(params[10]).toBeNull();
    expect(params[11]).toBeNull();
    const storedDetails = JSON.parse(String(params[12])) as Record<string, unknown>;
    expect(storedDetails).toEqual({
      sla_hours: 4,
      tags: ['billing'],
      cost_center: 'CC-404',
    });
    expect('escalated' in storedDetails).toBe(false);
    expect('component' in storedDetails).toBe(false);
    expect(JSON.stringify(params)).not.toContain('__empty__');
  });

  it('TicketDetail preserves deactivated status/priority/multi_select options and renders dynamic suggestion labels', async () => {
    const schema = makeDynamicOpsSchema();
    const executeMock = vi.fn(async () => ({ rows: { _array: [], length: 0 } }));
    const mockDb = { execute: executeMock } as unknown as CommonPowerSyncDatabase;

    globalThis.fetch = vi.fn(async () =>
      jsonResponse({
        enabled: true,
        priority: { value: 'p0_blocker', confidence: 0.92 },
        detail_fields: [{ field: 'component', value: 'api', confidence: 0.88 }],
        linked_tickets: [],
      }),
    ) as typeof fetch;

    const ticket: TicketRecord<'incident'> = {
      id: '01950000-0000-7000-8000-000000000777',
      ticket_key: 'INC-77',
      ticket_type: 'incident',
      title: 'Legacy outage',
      description: 'API down',
      status: 'old_open',
      priority: 'legacy_p9',
      requester_id: OP_USER.id,
      requester_email: OP_USER.email,
      requester_name: OP_USER.display_name,
      assignee_id: null,
      assignee_group_id: null,
      details: { tags: ['legacy_tag', 'billing'] },
      version: 1,
      is_archived: false,
      created_at: '2026-12-08T00:00:00Z',
      updated_at: '2026-12-08T00:00:00Z',
      closed_at: null,
    };

    render(
      <TicketSchemaProvider schema={schema}>
        <TicketDetail
          ticket={ticket}
          comments={[]}
          links={[]}
          currentUserId={OP_USER.id}
          operators={[OP_USER]}
          usersById={new Map([[OP_USER.id, OP_USER]])}
          db={mockDb}
        />
      </TicketSchemaProvider>,
    );

    // Deactivated options appear labeled with (Inactive) in Radix Select triggers/listboxes and Checkbox labels
    const detailStatusTrigger = screen.getByRole('combobox', { name: /^status$/i });
    expect(detailStatusTrigger.textContent).toContain('Old Open (Inactive)');
    fireEvent.click(detailStatusTrigger);
    expect(
      within(screen.getByRole('listbox')).getByRole('option', { name: 'Old Open (Inactive)' }),
    ).toBeTruthy();
    fireEvent.keyDown(screen.getByRole('listbox'), { key: 'Escape' });

    const detailPrioTrigger = screen.getByRole('combobox', { name: /^priority$/i });
    expect(detailPrioTrigger.textContent).toContain('Legacy P9 (Inactive)');
    fireEvent.click(detailPrioTrigger);
    expect(
      within(screen.getByRole('listbox')).getByRole('option', { name: 'Legacy P9 (Inactive)' }),
    ).toBeTruthy();
    fireEvent.keyDown(screen.getByRole('listbox'), { key: 'Escape' });

    expect(screen.getByLabelText('Legacy Tag (Inactive)')).toBeTruthy();

    // Dynamic Decision API suggestions display configured labels
    await waitFor(() => {
      expect(
        screen.getByRole('button', { name: 'Accept suggested Priority P0 Blocker' }),
      ).toBeTruthy();
      expect(
        screen.getByRole('button', { name: 'Accept suggested Component Backend API' }),
      ).toBeTruthy();
    });

    // Unchecking Billing keeps Legacy Tag and saves cleanly
    fireEvent.click(screen.getByLabelText('Billing'));
    fireEvent.click(screen.getByRole('button', { name: /save details/i }));
    await waitFor(() => expect(executeMock).toHaveBeenCalled());
  });

  it('renders deactivated field Inactive Badge and round-trips boolean Not set/Yes/No via Radix Select', async () => {
    const baseSchema = makeDynamicOpsSchema();
    const schemaWithInactiveField: TicketSchemaBundle = {
      fields: [
        ...baseSchema.fields,
        {
          id: 'fld-legacy-note',
          field_key: 'legacy_note',
          label: 'Legacy Note',
          scope: 'incident',
          field_kind: 'text',
          storage_kind: 'detail',
          is_system: false,
          is_required: false,
          default_value: null,
          placeholder: null,
          display_order: 30,
          requester_visible: false,
          is_active: false,
          options: [],
        },
      ],
    };
    const executeMock = vi.fn(async () => ({ rows: { _array: [], length: 0 } }));
    const mockDb = { execute: executeMock } as unknown as CommonPowerSyncDatabase;

    const ticket: TicketRecord<'incident'> = {
      id: '01950000-0000-7000-8000-000000000779',
      ticket_key: 'INC-79',
      ticket_type: 'incident',
      title: 'Boolean and inactive field check',
      description: '',
      status: 'awaiting_vendor',
      priority: 'p0_blocker',
      requester_id: OP_USER.id,
      requester_email: OP_USER.email,
      requester_name: OP_USER.display_name,
      assignee_id: OP_USER.id,
      assignee_group_id: null,
      details: { escalated: true, legacy_note: 'Old migrated note' },
      version: 1,
      is_archived: false,
      created_at: '2026-12-08T00:00:00Z',
      updated_at: '2026-12-08T00:00:00Z',
      closed_at: null,
    };

    render(
      <TicketSchemaProvider schema={schemaWithInactiveField}>
        <TicketDetail
          ticket={ticket}
          comments={[]}
          links={[]}
          currentUserId={OP_USER.id}
          operators={[OP_USER]}
          usersById={new Map([[OP_USER.id, OP_USER]])}
          db={mockDb}
        />
      </TicketSchemaProvider>,
    );

    const legacyInput = screen.getByLabelText(/legacy note/i) as HTMLInputElement;
    expect(legacyInput.disabled).toBe(true);
    expect(legacyInput.value).toBe('Old migrated note');
    const inactiveBadge = legacyInput.parentElement?.querySelector('[data-slot="badge"]');
    expect(inactiveBadge?.textContent).toBe('Inactive');

    // Boolean field round-trip: Yes -> No -> Not set (must serialize null, never '__empty__')
    const escalatedTrigger = screen.getByRole('combobox', { name: /^escalated$/i });
    expect(escalatedTrigger.textContent).toContain('Yes');
    selectRadixOption(/^escalated$/i, 'No');
    expect(escalatedTrigger.textContent).toContain('No');
    selectRadixOption(/^escalated$/i, 'Not set');
    expect(escalatedTrigger.textContent).toContain('Not set');

    fireEvent.click(screen.getByRole('button', { name: /save details/i }));
    await waitFor(() => expect(executeMock).toHaveBeenCalledTimes(1));
    const params = (executeMock.mock.calls[0] as unknown[])[1] as unknown[];
    const savedDetails = JSON.parse(String(params[0])) as Record<string, unknown>;
    expect(savedDetails.escalated).toBeNull();
    expect(JSON.stringify(params)).not.toContain('__empty__');
  });

  it('TicketList and ArchiveSearchView populate column header filters, custom field columns, and badges from dynamic schema', async () => {
    const schema = makeDynamicOpsSchema();
    globalThis.fetch = vi.fn(async () =>
      jsonResponse({ items: [], total: 0, limit: 25, offset: 0 }),
    ) as typeof fetch;

    const ticket: TicketRecord<'incident'> = {
      id: '01950000-0000-7000-8000-000000000778',
      ticket_key: 'INC-78',
      ticket_type: 'incident',
      title: 'Custom labels test',
      description: '',
      status: 'awaiting_vendor',
      priority: 'p0_blocker',
      requester_id: OP_USER.id,
      requester_email: OP_USER.email,
      requester_name: OP_USER.display_name,
      assignee_id: null,
      assignee_group_id: null,
      details: {
        escalated: true,
        customer_tier: 'enterprise',
      },
      version: 1,
      is_archived: false,
      created_at: '2026-12-08T00:00:00Z',
      updated_at: '2026-12-08T00:00:00Z',
      closed_at: null,
    };

    const { unmount } = render(
      <TicketSchemaProvider schema={schema}>
        <TicketList
          tickets={[ticket]}
          selectedTicketId={ticket.id}
          onSelectTicket={vi.fn()}
          filters={{ ticketType: 'incident' }}
          onFiltersChange={vi.fn()}
          operators={[OP_USER]}
          usersById={new Map([[OP_USER.id, OP_USER]])}
        />
      </TicketSchemaProvider>,
    );

    // Status column header menu populates active custom status options
    fireEvent.click(screen.getByTestId('data-table-header-status'));
    fireEvent.click(screen.getByRole('combobox', { name: 'Filter Status' }));
    const statusListbox = screen.getByRole('listbox');
    expect(within(statusListbox).getByRole('option', { name: 'Awaiting Vendor' })).toBeTruthy();
    fireEvent.keyDown(statusListbox, { key: 'Escape' });
    fireEvent.keyDown(window, { key: 'Escape' });

    // Priority column header menu populates active custom priority options
    fireEvent.click(screen.getByTestId('data-table-header-priority'));
    fireEvent.click(screen.getByRole('combobox', { name: 'Filter Priority' }));
    const priorityListbox = screen.getByRole('listbox');
    expect(within(priorityListbox).getByRole('option', { name: 'P0 Blocker' })).toBeTruthy();
    fireEvent.keyDown(priorityListbox, { key: 'Escape' });
    fireEvent.keyDown(window, { key: 'Escape' });

    // Custom detail fields are available in ColumnPicker and render formatted cell values when enabled
    fireEvent.click(screen.getByRole('button', { name: 'Columns' }));
    const picker = screen.getByRole('dialog', { name: 'Column visibility' });
    fireEvent.click(within(picker).getByLabelText('Escalated'));
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.getByTestId('data-table-header-detail:escalated')).toBeTruthy();
    expect(screen.getByText('✓')).toBeTruthy();
    unmount();

    window.localStorage.clear();

    render(
      <TicketSchemaProvider schema={schema}>
        <ArchiveSearchView
          operators={[OP_USER]}
          usersById={new Map([[OP_USER.id, OP_USER]])}
          onTicketReopened={vi.fn()}
        />
      </TicketSchemaProvider>,
    );

    // ArchiveSearchView includes inactive options too so historical records remain searchable
    fireEvent.click(screen.getByTestId('data-table-header-priority'));
    fireEvent.click(screen.getByRole('combobox', { name: 'Filter Priority' }));
    const archivePrioListbox = screen.getByRole('listbox');
    expect(within(archivePrioListbox).getByRole('option', { name: 'Legacy P9 (Inactive)' })).toBeTruthy();
    fireEvent.keyDown(archivePrioListbox, { key: 'Escape' });
    fireEvent.keyDown(window, { key: 'Escape' });

    fireEvent.click(screen.getByTestId('data-table-header-status'));
    fireEvent.click(screen.getByRole('combobox', { name: 'Filter Status' }));
    const archiveStatusListbox = screen.getByRole('listbox');
    expect(within(archiveStatusListbox).getByRole('option', { name: 'Old Open (Inactive)' })).toBeTruthy();
    fireEvent.keyDown(archiveStatusListbox, { key: 'Escape' });
    fireEvent.keyDown(window, { key: 'Escape' });
  });

  it('ArchiveSearchView filters and sorts custom fields as details.<key>', async () => {
    const urls: string[] = [];
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      urls.push(String(input));
      return jsonResponse(pageOf([]));
    }) as typeof fetch;
    window.localStorage.clear();
    render(
      <TicketSchemaProvider schema={makeDynamicOpsSchema()}>
        <ArchiveSearchView
          operators={[OP_USER]}
          usersById={new Map([[OP_USER.id, OP_USER]])}
          onTicketReopened={vi.fn()}
        />
      </TicketSchemaProvider>,
    );
    fireEvent.click(screen.getByRole('button', { name: 'Columns' }));
    const picker = screen.getByRole('dialog', { name: 'Column visibility' });
    fireEvent.click(within(picker).getByLabelText('Escalated'));
    fireEvent.click(within(picker).getByLabelText('SLA Hours'));
    fireEvent.keyDown(window, { key: 'Escape' });

    fireEvent.click(screen.getByTestId('data-table-header-detail:escalated'));
    selectRadixOption('Filter Escalated', 'Yes');
    fireEvent.keyDown(window, { key: 'Escape' });
    fireEvent.click(screen.getByTestId('data-table-header-detail:sla_hours'));
    fireEvent.change(screen.getByLabelText('Filter SLA Hours'), { target: { value: '4' } });
    fireEvent.click(screen.getByRole('button', { name: 'Sort descending' }));

    await waitFor(() => {
      const query = new URL(urls.at(-1)!, 'http://localhost').searchParams;
      expect(query.getAll('q')).toEqual([
        'details.escalated:eq:true',
        'details.sla_hours:like:4',
      ]);
      expect(query.get('s')).toBe('-details.sla_hours');
    });
  });
});
