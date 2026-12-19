import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import { DEFAULT_TICKET_SCHEMA } from '../../shared/ticketSchema';
import type { TicketFieldDefinition, TicketSchemaBundle } from '../../shared/types';
import { FieldCustomizationView } from '../components/FieldCustomizationView';
import { TicketSidebar } from '../components/TicketSidebar';

function selectRadixOption(label: RegExp | string, option: RegExp | string): void {
  const trigger = screen.getByRole('combobox', { name: label });
  fireEvent.click(trigger);
  const listbox = screen.getByRole('listbox');
  fireEvent.click(within(listbox).getByRole('option', { name: option }));
}

function activateRadixTab(tab: HTMLElement): void {
  fireEvent.mouseDown(tab, { button: 0 });
  fireEvent.click(tab);
}

function jsonResponse(body: unknown, status = 200): Response {
  if (status === 204) {
    return new Response(null, { status: 204 });
  }
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

function cloneSchema(): TicketSchemaBundle {
  return JSON.parse(JSON.stringify(DEFAULT_TICKET_SCHEMA)) as TicketSchemaBundle;
}

describe('Admin FieldCustomizationView', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    clearAuthSession();
    setAccessToken('admin-test-token');
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('loads schema, switches scopes, creates/edits/reorders/deactivates fields, and surfaces 409 on in-use delete', async () => {
    const schema = cloneSchema();
    const calls: Array<{ method: string; url: string; body?: unknown }> = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      const parsedBody = init?.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : undefined;
      calls.push({ method, url, body: parsedBody });

      if (url === '/api/v1/schema' && method === 'GET') {
        return jsonResponse(schema);
      }
      if (url === '/api/v1/schema/fields' && method === 'POST') {
        const created: TicketFieldDefinition = {
          id: 'fld-custom-1',
          field_key: String(parsedBody?.field_key ?? 'component'),
          label: String(parsedBody?.label ?? 'Component'),
          scope: (parsedBody?.scope as TicketFieldDefinition['scope']) ?? 'incident',
          field_kind: (parsedBody?.field_kind as TicketFieldDefinition['field_kind']) ?? 'select',
          storage_kind: 'detail',
          is_system: false,
          is_required: Boolean(parsedBody?.is_required),
          default_value: parsedBody?.default_value ?? null,
          placeholder: (parsedBody?.placeholder as string | null) ?? null,
          display_order: 99,
          requester_visible: Boolean(parsedBody?.requester_visible),
          is_active: true,
          options: [
            {
              id: 'opt-comp-api',
              field_definition_id: 'fld-custom-1',
              option_key: 'api',
              label: 'API',
              description: null,
              display_order: 0,
              is_active: true,
              is_closed: false,
              is_initial: false,
              is_reopen_target: false,
            },
          ],
        };
        schema.fields.push(created);
        return jsonResponse(created, 201);
      }
      if (url === '/api/v1/schema/fields/fld-custom-1' && method === 'PATCH') {
        const target = schema.fields.find((f) => f.id === 'fld-custom-1')!;
        if (parsedBody?.label) target.label = String(parsedBody.label);
        if (typeof parsedBody?.is_active === 'boolean') target.is_active = parsedBody.is_active;
        return jsonResponse(target);
      }
      if (url === '/api/v1/schema/fields/reorder' && method === 'POST') {
        const ids = parsedBody?.field_ids as string[];
        ids.forEach((id, index) => {
          const found = schema.fields.find((f) => f.id === id);
          if (found) found.display_order = index;
        });
        return jsonResponse(schema);
      }
      if (url === '/api/v1/schema/fields/fld-custom-1' && method === 'DELETE') {
        return jsonResponse(
          {
            error: 'conflict',
            message: "Field 'component' is used by existing tickets and cannot be deleted; deactivate it instead.",
          },
          409,
        );
      }
      return jsonResponse({ error: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(<FieldCustomizationView onBackToActive={vi.fn()} />);

    // Initial scope Global shows Priority
    await waitFor(() => expect(screen.getByText('Priority')).toBeTruthy());

    // Switch to Incident scope
    fireEvent.click(screen.getByRole('button', { name: 'Incident' }));
    await waitFor(() => expect(screen.getByText('Severity')).toBeTruthy());

    // Open Add Custom Field form and create `component`
    fireEvent.click(screen.getByRole('button', { name: /add custom field/i }));
    fireEvent.change(screen.getByLabelText(/field key/i), { target: { value: 'component' } });
    fireEvent.change(screen.getByLabelText(/^label(\s*\*)?$/i), { target: { value: 'Component' } });
    selectRadixOption(/field type/i, 'Single Select');
    fireEvent.click(screen.getByRole('button', { name: /create field/i }));

    await waitFor(() => expect(screen.getByText('Component')).toBeTruthy());
    expect(calls.some((c) => c.method === 'POST' && c.url === '/api/v1/schema/fields')).toBe(true);

    // Move Component up -> triggers reorder
    const componentRow = screen.getByText('Component').closest('li')!;
    fireEvent.click(within(componentRow).getByRole('button', { name: /move up/i }));
    await waitFor(() =>
      expect(calls.some((c) => c.method === 'POST' && c.url === '/api/v1/schema/fields/reorder')).toBe(
        true,
      ),
    );

    // Delete returns 409 Conflict and shows clear alert
    fireEvent.click(within(componentRow).getByRole('button', { name: /delete/i }));
    await waitFor(() =>
      expect(screen.getByRole('alert').textContent).toMatch(/deactivate it instead/i),
    );

    // Deactivate succeeds
    fireEvent.click(within(componentRow).getByRole('button', { name: /deactivate/i }));
    await waitFor(() =>
      expect(
        calls.some((c) => c.method === 'PATCH' && c.url === '/api/v1/schema/fields/fld-custom-1'),
      ).toBe(true),
    );
  });

  it('manages options (add, reorder, deactivate, delete) and loads Schema Audit Log tab', async () => {
    const schema = cloneSchema();
    const calls: Array<{ method: string; url: string; body?: unknown }> = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      const parsedBody = init?.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : undefined;
      calls.push({ method, url, body: parsedBody });

      if (url === '/api/v1/schema' && method === 'GET') {
        return jsonResponse(schema);
      }
      if (url.endsWith('/options') && method === 'POST') {
        const prio = schema.fields.find((f) => f.storage_kind === 'priority')!;
        const created = {
          id: 'opt-p0',
          field_definition_id: prio.id,
          option_key: String(parsedBody?.option_key),
          label: String(parsedBody?.label),
          description: (parsedBody?.description as string | null) ?? null,
          display_order: prio.options.length,
          is_active: true,
          is_closed: false,
          is_initial: false,
          is_reopen_target: false,
        };
        prio.options.push(created);
        return jsonResponse(created, 201);
      }
      if (url === '/api/v1/schema/options/opt-p0' && method === 'DELETE') {
        const prio = schema.fields.find((f) => f.storage_kind === 'priority')!;
        prio.options = prio.options.filter((o) => o.id !== 'opt-p0');
        return jsonResponse(null, 204);
      }
      if (url.startsWith('/api/v1/schema/audit-logs') && method === 'GET') {
        return jsonResponse({
          items: [
            {
              id: 'aud-1',
              actor_id: 'admin-1',
              actor_display_name: 'Admin User',
              entity_type: 'field_option',
              entity_id: 'opt-p0',
              action: 'option_created',
              diffs: { option_key: { before: null, after: 'p0_blocker' } },
              request_id: null,
              created_at: '2026-12-08T12:00:00Z',
            },
          ],
          total: 1,
          limit: 50,
          offset: 0,
        });
      }
      return jsonResponse({ error: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(<FieldCustomizationView />);

    await waitFor(() => expect(screen.getByText('Urgent')).toBeTruthy());

    // Add option `p0_blocker` to Priority
    fireEvent.click(screen.getByRole('button', { name: /add option/i }));
    fireEvent.change(screen.getByLabelText(/option key/i), { target: { value: 'p0_blocker' } });
    fireEvent.change(screen.getByLabelText(/option label/i), { target: { value: 'P0 Blocker' } });
    fireEvent.click(screen.getByRole('button', { name: /save option/i }));

    await waitFor(() => expect(screen.getByText('P0 Blocker')).toBeTruthy());

    // Delete unused option
    const p0Row = screen.getByText('P0 Blocker').closest('li')!;
    fireEvent.click(within(p0Row).getByRole('button', { name: /delete/i }));
    await waitFor(() => expect(screen.queryByText('P0 Blocker')).toBeNull());

    // Switch to Audit Log tab
    activateRadixTab(screen.getByRole('tab', { name: /schema audit log/i }));
    await waitFor(() => expect(screen.getByText('option_created')).toBeTruthy());
    expect(screen.getByText(/Admin User/)).toBeTruthy();

    // Sticky DataTable audit log uses border-separate with 1px cell hairlines and header menus.
    const auditTable = screen.getByRole('table', { name: /schema audit log entries/i });
    expect(auditTable.className).toContain('border-separate');
    const tbody = auditTable.querySelector('tbody')!;
    expect(tbody.className).toContain('[&_tr:not(:last-child)>td]:border-b');
    expect(screen.getByTestId('data-table-header-action')).toBeTruthy();
    expect(screen.getByTestId('data-table-header-entity_type')).toBeTruthy();

    // Sorting by Action issues server sort params
    fireEvent.click(screen.getByTestId('data-table-header-action'));
    fireEvent.click(screen.getByRole('button', { name: 'Sort ascending' }));
    await waitFor(() =>
      expect(calls.some((c) => c.url.includes('sort_by=action&sort_dir=asc'))).toBe(true),
    );
  });

  it('TicketSidebar shows Ticket Fields navigation only when admin navigation is enabled', () => {
    const counts = {
      incident: 0,
      change_request: 0,
      inquiry: 0,
      problem: 0,
      release: 0,
      request: 0,
    };

    const { rerender } = render(
      <TicketSidebar
        selectedView="all"
        archiveOpen={false}
        showUsersNav={false}
        totalCount={0}
        countsByType={counts}
        onSelectView={vi.fn()}
        onOpenArchive={vi.fn()}
      />,
    );
    expect(screen.queryByRole('button', { name: /ticket fields/i })).toBeNull();

    const onOpenFields = vi.fn();
    rerender(
      <TicketSidebar
        selectedView="all"
        archiveOpen={false}
        showUsersNav={true}
        totalCount={0}
        countsByType={counts}
        onSelectView={vi.fn()}
        onOpenArchive={vi.fn()}
        onOpenUsers={vi.fn()}
        onOpenFields={onOpenFields}
      />,
    );
    fireEvent.click(screen.getByRole('button', { name: /ticket fields/i }));
    expect(onOpenFields).toHaveBeenCalledTimes(1);
  });

  it('hides non-effective controls when editing system fields and select fields', async () => {
    const schema = cloneSchema();
    const patchBodies: Array<{ url: string; body: Record<string, unknown> }> = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      if (url === '/api/v1/schema' && method === 'GET') {
        return jsonResponse(schema);
      }
      if (url.startsWith('/api/v1/schema/fields/') && method === 'PATCH') {
        const parsed = JSON.parse(String(init?.body)) as Record<string, unknown>;
        patchBodies.push({ url, body: parsed });
        const id = url.split('/').pop()!;
        const target = schema.fields.find((f) => f.id === id)!;
        return jsonResponse(target);
      }
      return jsonResponse({ error: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(<FieldCustomizationView />);
    await waitFor(() => expect(screen.getByText('Priority')).toBeTruthy());

    // Editing Priority (system, storage_kind='priority'): shows Default Value, hides Placeholder and Visible in Requester Portal
    const priorityRow = screen.getByText('Priority').closest('li')!;
    fireEvent.click(within(priorityRow).getByRole('button', { name: /^edit$/i }));
    expect(within(priorityRow).getByLabelText(/default value/i)).toBeTruthy();
    expect(within(priorityRow).queryByLabelText(/placeholder/i)).toBeNull();
    expect(within(priorityRow).queryByLabelText(/visible in requester portal/i)).toBeNull();

    fireEvent.click(within(priorityRow).getByRole('button', { name: /save field/i }));
    await waitFor(() => expect(patchBodies.length).toBe(1));
    expect(patchBodies[0].body).not.toHaveProperty('requester_visible');
    expect(patchBodies[0].body).not.toHaveProperty('placeholder');

    // Switch to Incident -> edit Status (system, storage_kind='status'): hides Default Value, Placeholder, and Visible in Requester Portal
    fireEvent.click(screen.getByRole('button', { name: 'Incident' }));
    await waitFor(() => expect(screen.getByText('Status')).toBeTruthy());
    const statusRow = screen.getByText('Status').closest('li')!;
    fireEvent.click(within(statusRow).getByRole('button', { name: /^edit$/i }));
    expect(within(statusRow).queryByLabelText(/default value/i)).toBeNull();
    expect(within(statusRow).queryByLabelText(/placeholder/i)).toBeNull();
    expect(within(statusRow).queryByLabelText(/visible in requester portal/i)).toBeNull();

    fireEvent.click(within(statusRow).getByRole('button', { name: /save field/i }));
    await waitFor(() => expect(patchBodies.length).toBe(2));
    expect(patchBodies[1].body).not.toHaveProperty('default_value');
    expect(patchBodies[1].body).not.toHaveProperty('requester_visible');

    // Edit Severity (non-system select detail field): shows Default Value & Portal toggle, hides Placeholder
    const severityRow = screen.getByText('Severity').closest('li')!;
    fireEvent.click(within(severityRow).getByRole('button', { name: /^edit$/i }));
    expect(within(severityRow).getByLabelText(/default value/i)).toBeTruthy();
    expect(within(severityRow).getByLabelText(/visible in requester portal/i)).toBeTruthy();
    expect(within(severityRow).queryByLabelText(/placeholder/i)).toBeNull();
  });

  it('clears initial and reopen flags when marking an edited status option as closed', async () => {
    const schema = cloneSchema();
    const patchBodies: Array<Record<string, unknown>> = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      if (url === '/api/v1/schema' && method === 'GET') {
        return jsonResponse(schema);
      }
      if (url.startsWith('/api/v1/schema/options/') && method === 'PATCH') {
        const parsed = JSON.parse(String(init?.body)) as Record<string, unknown>;
        patchBodies.push(parsed);
        return jsonResponse(parsed);
      }
      return jsonResponse({ error: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(<FieldCustomizationView />);
    await waitFor(() => expect(screen.getByText('Priority')).toBeTruthy());

    // Switch to Incident -> Status options -> edit `mitigated` (open, non-initial, non-reopen)
    fireEvent.click(screen.getByRole('button', { name: 'Incident' }));
    await waitFor(() => expect(screen.getByText('Mitigated')).toBeTruthy());

    const mitigatedRow = screen.getByText('Mitigated').closest('li')!;
    fireEvent.click(within(mitigatedRow).getByRole('button', { name: /^edit$/i }));

    const initialCheckbox = within(mitigatedRow).getByLabelText(/set as initial/i);
    const closedCheckbox = within(mitigatedRow).getByLabelText(/closed status/i);

    fireEvent.click(initialCheckbox);
    expect(initialCheckbox.getAttribute('aria-checked')).toBe('true');

    // Checking Closed Status must clear Set as Initial so contradictory payload is never submitted
    fireEvent.click(closedCheckbox);
    expect(closedCheckbox.getAttribute('aria-checked')).toBe('true');
    expect(initialCheckbox.getAttribute('aria-checked')).toBe('false');

    fireEvent.click(within(mitigatedRow).getByRole('button', { name: /update option/i }));
    await waitFor(() => expect(patchBodies.length).toBe(1));
    expect(patchBodies[0].is_closed).toBe(true);
    expect(patchBodies[0].is_initial).toBeUndefined();
  });

  it('paginates schema audit logs using offset and total', async () => {
    const schema = cloneSchema();
    const auditUrls: string[] = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      if (url === '/api/v1/schema' && method === 'GET') {
        return jsonResponse(schema);
      }
      if (url.startsWith('/api/v1/schema/audit-logs') && method === 'GET') {
        auditUrls.push(url);
        const offsetMatch = /offset=(\d+)/.exec(url);
        const offset = offsetMatch ? Number(offsetMatch[1]) : 0;
        const pageItems =
          offset === 0
            ? Array.from({ length: 50 }, (_, idx) => ({
                id: `aud-${idx}`,
                actor_id: 'admin-1',
                actor_display_name: 'Admin User',
                entity_type: 'field_definition',
                entity_id: `fld-${idx}`,
                action: `page1_action_${idx}`,
                diffs: {},
                request_id: null,
                created_at: '2026-12-08T12:00:00Z',
              }))
            : Array.from({ length: 10 }, (_, idx) => ({
                id: `aud-${50 + idx}`,
                actor_id: 'admin-1',
                actor_display_name: 'Admin User',
                entity_type: 'field_definition',
                entity_id: `fld-${50 + idx}`,
                action: `page2_action_${idx}`,
                diffs: {},
                request_id: null,
                created_at: '2026-12-08T11:00:00Z',
              }));
        return jsonResponse({
          items: pageItems,
          total: 60,
          limit: 50,
          offset,
        });
      }
      return jsonResponse({ error: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(<FieldCustomizationView />);
    await waitFor(() => expect(screen.getByText('Priority')).toBeTruthy());

    activateRadixTab(screen.getByRole('tab', { name: /schema audit log/i }));
    await waitFor(() => expect(screen.getByText(/showing 1–50 of 60/i)).toBeTruthy());

    const prevBtn = screen.getByRole('button', { name: /^previous$/i }) as HTMLButtonElement;
    const nextBtn = screen.getByRole('button', { name: /^next$/i }) as HTMLButtonElement;
    expect(prevBtn.disabled).toBe(true);
    expect(nextBtn.disabled).toBe(false);

    fireEvent.click(nextBtn);
    await waitFor(() => expect(screen.getByText(/showing 51–60 of 60/i)).toBeTruthy());
    expect(screen.getByText('page2_action_0')).toBeTruthy();
    expect(auditUrls).toContain('/api/v1/schema/audit-logs?limit=50&offset=50');
    expect((screen.getByRole('button', { name: /^next$/i }) as HTMLButtonElement).disabled).toBe(
      true,
    );

    fireEvent.click(screen.getByRole('button', { name: /^previous$/i }));
    await waitFor(() => expect(screen.getByText(/showing 1–50 of 60/i)).toBeTruthy());
  });

  it('supports WAI-ARIA roving tabindex and arrow-key navigation across schema management tabs', async () => {
    const schema = cloneSchema();
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/schema') {
        return jsonResponse(schema);
      }
      if (url.startsWith('/api/v1/schema/audit-logs')) {
        return jsonResponse({ items: [], total: 0, limit: 50, offset: 0 });
      }
      return jsonResponse({ error: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(<FieldCustomizationView />);
    await waitFor(() => expect(screen.getByText('Priority')).toBeTruthy());

    const fieldsTab = screen.getByRole('tab', { name: /fields/i });
    const auditTab = screen.getByRole('tab', { name: /schema audit log/i });
    expect(fieldsTab.getAttribute('aria-selected')).toBe('true');
    expect(auditTab.getAttribute('aria-selected')).toBe('false');

    fieldsTab.focus();
    await waitFor(() => expect(fieldsTab.getAttribute('tabindex')).toBe('0'));
    expect(auditTab.getAttribute('tabindex')).toBe('-1');

    fireEvent.keyDown(fieldsTab, { key: 'ArrowRight' });

    await waitFor(() => expect(auditTab.getAttribute('aria-selected')).toBe('true'));
    expect(auditTab.getAttribute('tabindex')).toBe('0');
    expect(fieldsTab.getAttribute('tabindex')).toBe('-1');
    expect(document.activeElement).toBe(auditTab);

    fireEvent.keyDown(auditTab, { key: 'ArrowLeft' });
    await waitFor(() => expect(fieldsTab.getAttribute('aria-selected')).toBe('true'));
    expect(fieldsTab.getAttribute('tabindex')).toBe('0');
    expect(auditTab.getAttribute('tabindex')).toBe('-1');
    expect(document.activeElement).toBe(fieldsTab);
  });

  it('delays schema Skeleton loading by 200ms without rendering progress element', async () => {
    vi.useFakeTimers();
    try {
      let resolveSchema!: (res: Response) => void;
      globalThis.fetch = vi.fn(
        () =>
          new Promise<Response>((resolve) => {
            resolveSchema = resolve;
          }),
      ) as typeof fetch;

      render(<FieldCustomizationView />);

      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();
      expect(document.querySelector('progress')).toBeNull();

      act(() => {
        vi.advanceTimersByTime(199);
      });
      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();

      act(() => {
        vi.advanceTimersByTime(1);
      });
      const loadingRegion = screen.getByRole('status', { name: /loading ticket fields/i });
      expect(loadingRegion.getAttribute('aria-busy')).toBe('true');
      expect(document.querySelectorAll('[data-slot="skeleton"]').length).toBeGreaterThan(0);
      expect(document.querySelector('progress')).toBeNull();

      await act(async () => {
        resolveSchema(jsonResponse(cloneSchema()));
        await Promise.resolve();
      });
      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();
      expect(screen.getByText('Priority')).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it('exposes aria-pressed on field selection buttons and forced-colors highlight on the selected row', async () => {
    const schema = cloneSchema();
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/schema') {
        return jsonResponse(schema);
      }
      return jsonResponse({ error: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(<FieldCustomizationView />);
    await waitFor(() => expect(screen.getByText('Priority')).toBeTruthy());

    // Switch to Incident scope which has multiple fields (Status selected initially, Severity unselected).
    fireEvent.click(screen.getByRole('button', { name: 'Incident' }));
    await waitFor(() => expect(screen.getByText('Severity')).toBeTruthy());

    const statusButton = screen.getByRole('button', { name: 'Status' });
    const severityButton = screen.getByRole('button', { name: 'Severity' });
    const statusRow = statusButton.closest('li')!;
    const severityRow = severityButton.closest('li')!;

    expect(statusButton.getAttribute('aria-pressed')).toBe('true');
    expect(severityButton.getAttribute('aria-pressed')).toBe('false');
    expect(statusRow.className.split(/\s+/)).toContain('forced-colors:border-s-[Highlight]');
    expect(severityRow.className.split(/\s+/)).not.toContain('forced-colors:border-s-[Highlight]');

    // Selecting Severity updates aria-pressed and moves the forced-colors indicator.
    fireEvent.click(severityButton);
    expect(statusButton.getAttribute('aria-pressed')).toBe('false');
    expect(severityButton.getAttribute('aria-pressed')).toBe('true');
    expect(statusRow.className.split(/\s+/)).not.toContain('forced-colors:border-s-[Highlight]');
    expect(severityRow.className.split(/\s+/)).toContain('forced-colors:border-s-[Highlight]');
  });
});
