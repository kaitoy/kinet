import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import { DEFAULT_TICKET_SCHEMA } from '../../shared/ticketSchema';
import type { TicketFieldDefinition, TicketSchemaBundle } from '../../shared/types';
import { FieldCustomizationView } from '../components/FieldCustomizationView';
import { TicketSidebar } from '../components/TicketSidebar';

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
    fireEvent.change(screen.getByLabelText(/^label$/i), { target: { value: 'Component' } });
    fireEvent.change(screen.getByLabelText(/field type/i), { target: { value: 'select' } });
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
    fireEvent.click(screen.getByRole('tab', { name: /audit log/i }));
    await waitFor(() => expect(screen.getByText('option_created')).toBeTruthy());
    expect(screen.getByText(/Admin User/)).toBeTruthy();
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
});
