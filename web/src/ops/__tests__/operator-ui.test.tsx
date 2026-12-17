import { useState } from 'react';
import type { CommonPowerSyncDatabase } from '@powersync/web';
import { PowerSyncContext } from '@powersync/react';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type {
  TicketAuditLogRecord,
  TicketCommentRecord,
  TicketRecord,
  UserRecord,
} from '../../shared/types';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import { KinetPowerSyncConnector, type SyncRejectEvent } from '../sync/connector';
import type { TicketLinkWithPeer, TicketListFilters } from '../sync/queries';

vi.mock('../sync/mutations', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../sync/mutations')>();
  return {
    createTicketOptimistic: vi.fn(actual.createTicketOptimistic),
    updateTicketOptimistic: vi.fn(actual.updateTicketOptimistic),
    addCommentOptimistic: vi.fn(actual.addCommentOptimistic),
    editCommentOptimistic: vi.fn(actual.editCommentOptimistic),
    addLinkOptimistic: vi.fn(actual.addLinkOptimistic),
    deleteLinkOptimistic: vi.fn(actual.deleteLinkOptimistic),
  };
});

import * as mutations from '../sync/mutations';
import { ArchiveSearchView } from '../components/ArchiveSearchView';
import { CommandPalette } from '../components/CommandPalette';
import { ConflictToast } from '../components/ConflictToast';
import { CreateTicketModal } from '../components/CreateTicketModal';
import { TicketDetail } from '../components/TicketDetail';
import { TicketList } from '../components/TicketList';
import { TicketSidebar } from '../components/TicketSidebar';
import { LIST_TAB_ID, WorkspaceTabs } from '../components/WorkspaceTabs';
import { useUsersDirectory } from '../sync/queries';
import { hasOpenModalOverlay, isEditableKeyboardTarget } from '../ticketFieldMeta';

function selectRadixOption(label: RegExp | string, option: RegExp | string): void {
  const trigger = screen.getByRole('combobox', { name: label });
  fireEvent.click(trigger);
  const listbox = screen.getByRole('listbox');
  fireEvent.click(within(listbox).getByRole('option', { name: option }));
}

function makeMockDb(getAllRows: unknown[] = []) {
  const execute = vi.fn(async () => ({
    rowsAffected: 1,
    insertId: undefined,
    rows: { _array: [], length: 0, item: () => undefined },
  }));
  const getAll = vi.fn(async () => getAllRows);
  return {
    db: { execute } as unknown as CommonPowerSyncDatabase,
    dbWithGetAll: { execute, getAll } as unknown as CommonPowerSyncDatabase,
    execute,
    getAll,
  };
}

function makeOperator(overrides: Partial<UserRecord> = {}): UserRecord {
  return {
    id: '01950000-0000-7000-8000-000000000010',
    display_name: 'Ops Alice',
    email: 'ops-alice@kinet.local',
    role: 'operator',
    is_active: true,
    updated_at: '2026-12-05T08:00:00Z',
    ...overrides,
  };
}

function makeRequester(overrides: Partial<UserRecord> = {}): UserRecord {
  return {
    id: '01950000-0000-7000-8000-000000000020',
    display_name: 'Bob Requester',
    email: 'bob@example.com',
    role: 'requester',
    is_active: true,
    updated_at: '2026-12-05T08:00:00Z',
    ...overrides,
  };
}

function makeIncidentTicket(overrides: Partial<TicketRecord<'incident'>> = {}): TicketRecord<'incident'> {
  return {
    id: '01950000-0000-7000-8000-000000000101',
    ticket_key: 'INC-42',
    ticket_type: 'incident',
    title: 'Checkout API 502 spike',
    description: 'Elevated 502 responses from edge proxy',
    status: 'in_progress',
    priority: 'urgent',
    requester_id: '01950000-0000-7000-8000-000000000020',
    requester_email: 'bob@example.com',
    requester_name: 'Bob Requester',
    assignee_id: '01950000-0000-7000-8000-000000000010',
    details: {
      severity: 'sev1',
      affected_service: 'checkout-api',
      impact: 'Checkout failures',
    },
    version: 3,
    is_archived: false,
    created_at: '2026-12-05T07:00:00Z',
    updated_at: '2026-12-05T08:30:00Z',
    closed_at: null,
    ...overrides,
  };
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

describe('Operator Workspace UI components', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.clearAllMocks();
    clearAuthSession();
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('renders type-specific details fields and prevents visibility toggle when editing existing comment', async () => {
    const { db } = makeMockDb();
    const currentUser = makeOperator();
    const otherOperator = makeOperator({
      id: '01950000-0000-7000-8000-000000000011',
      display_name: 'Ops Carol',
      email: 'ops-carol@kinet.local',
    });
    const users = [currentUser, otherOperator, makeRequester()];
    const usersById = new Map(users.map((u) => [u.id, u]));
    const ticket = makeIncidentTicket();

    const comments: TicketCommentRecord[] = [
      {
        id: '01950000-0000-7000-8000-000000000301',
        ticket_id: ticket.id,
        author_id: currentUser.id,
        author_display_name: currentUser.display_name,
        visibility: 'internal',
        body: 'Initial triage note',
        is_archived: false,
        created_at: '2026-12-05T08:10:00Z',
        updated_at: '2026-12-05T08:10:00Z',
      },
      {
        id: '01950000-0000-7000-8000-000000000302',
        ticket_id: ticket.id,
        author_id: otherOperator.id,
        author_display_name: otherOperator.display_name,
        visibility: 'public',
        body: 'Public status update',
        is_archived: false,
        created_at: '2026-12-05T08:20:00Z',
        updated_at: '2026-12-05T08:20:00Z',
      },
    ];

    render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticket}
          comments={comments}
          links={[]}
          currentUserId={currentUser.id}
          operators={[currentUser, otherOperator]}
          usersById={usersById}
          activeTickets={[ticket]}
        />
      </PowerSyncContext.Provider>,
    );

    expect(screen.getByLabelText(/severity/i)).toBeTruthy();
    expect(screen.getByLabelText(/affected service/i)).toBeTruthy();
    expect(screen.queryByLabelText(/rollback plan/i)).toBeNull();

    // Only author's own comment gets an Edit button.
    const editButtons = screen.getAllByRole('button', { name: /^edit/i });
    expect(editButtons).toHaveLength(1);

    fireEvent.click(editButtons[0]);

    const editTextarea = screen.getByLabelText(/edit comment/i) as HTMLTextAreaElement;
    expect(editTextarea.value).toBe('Initial triage note');

    // No visibility toggle may exist inside the comment edit form.
    const editForm = editTextarea.closest('form')!;
    expect(within(editForm).queryByLabelText(/visibility/i)).toBeNull();
    expect(within(editForm).queryByRole('combobox')).toBeNull();

    fireEvent.change(editTextarea, { target: { value: 'Updated internal root cause note' } });
    fireEvent.click(within(editForm).getByRole('button', { name: /save/i }));

    await waitFor(() => {
      expect(mutations.editCommentOptimistic).toHaveBeenCalledWith(
        db,
        '01950000-0000-7000-8000-000000000301',
        'Updated internal root cause note',
      );
    });
  });

  it('sends null when clearing optional details fields, passes ticket_type on status update, manages links, and loads audit logs on demand', async () => {
    const { db } = makeMockDb();
    const currentUser = makeOperator();
    const users = [currentUser, makeRequester()];
    const usersById = new Map(users.map((u) => [u.id, u]));
    const ticket = makeIncidentTicket();
    const peerTicket: TicketRecord<'problem'> = {
      id: '01950000-0000-7000-8000-000000000102',
      ticket_key: 'PRB-9',
      ticket_type: 'problem',
      title: 'Upstream connection pool exhaustion',
      description: '',
      status: 'investigating',
      priority: 'high',
      requester_id: currentUser.id,
      requester_email: currentUser.email,
      requester_name: currentUser.display_name,
      assignee_id: currentUser.id,
      details: {},
      version: 1,
      is_archived: false,
      created_at: '2026-12-05T07:30:00Z',
      updated_at: '2026-12-05T08:00:00Z',
      closed_at: null,
    };
    const existingLinks: TicketLinkWithPeer[] = [
      {
        id: '01950000-0000-7000-8000-000000000401',
        source_ticket_id: ticket.id,
        target_ticket_id: peerTicket.id,
        link_type: 'caused_by',
        created_by: currentUser.id,
        is_archived: false,
        created_at: '2026-12-05T08:15:00Z',
        direction: 'outgoing',
        peer_ticket_id: peerTicket.id,
        peer_ticket_key: peerTicket.ticket_key,
        peer_title: peerTicket.title,
        peer_ticket_type: peerTicket.ticket_type,
        peer_status: peerTicket.status,
      },
    ];
    const auditLogs: TicketAuditLogRecord[] = [
      {
        id: '01950000-0000-7000-8000-000000000501',
        ticket_id: ticket.id,
        actor_id: currentUser.id,
        actor_display_name: currentUser.display_name,
        action: 'status_changed',
        diffs: {
          status: { before: 'triaged', after: 'in_progress' },
        },
        request_id: 'req-1',
        created_at: '2026-12-05T08:05:00Z',
      },
    ];

    setAccessToken('ops-token');
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === `/api/v1/tickets/${ticket.id}/audit-logs`) {
        return jsonResponse({ items: auditLogs });
      }
      return jsonResponse({ error: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticket}
          comments={[]}
          links={existingLinks}
          currentUserId={currentUser.id}
          operators={[currentUser]}
          usersById={usersById}
          activeTickets={[ticket, peerTicket]}
        />
      </PowerSyncContext.Provider>,
    );

    // Status change must pass ticket_type so closed_at updates optimistically.
    selectRadixOption(/^status$/i, 'Closed');
    await waitFor(() => {
      expect(mutations.updateTicketOptimistic).toHaveBeenCalledWith(db, ticket.id, {
        status: 'closed',
        ticket_type: 'incident',
      });
    });

    // Assignee change to Unassigned must translate SELECT_EMPTY_VALUE back to null.
    selectRadixOption(/^assignee$/i, 'Unassigned');
    await waitFor(() => {
      expect(mutations.updateTicketOptimistic).toHaveBeenCalledWith(db, ticket.id, {
        assignee_id: null,
      });
    });

    // Clearing optional details field sends null.
    const affectedInput = screen.getByLabelText(/affected service/i);
    fireEvent.change(affectedInput, { target: { value: '' } });
    fireEvent.click(screen.getByRole('button', { name: /save details/i }));

    await waitFor(() => {
      expect(mutations.updateTicketOptimistic).toHaveBeenCalledWith(
        db,
        ticket.id,
        expect.objectContaining({
          details: expect.objectContaining({
            severity: 'sev1',
            affected_service: null,
          }),
        }),
      );
    });

    // Delete link
    fireEvent.click(screen.getByRole('button', { name: /remove.*PRB-9/i }));
    await waitFor(() => {
      expect(mutations.deleteLinkOptimistic).toHaveBeenCalledWith(
        db,
        '01950000-0000-7000-8000-000000000401',
      );
    });

    // Audit History tab loads on demand
    fireEvent.click(screen.getByRole('tab', { name: /audit history/i }));
    expect(await screen.findByText(/status_changed/i)).toBeTruthy();
    expect(screen.getByText(/triaged/)).toBeTruthy();
    expect(screen.getByText(/in_progress/)).toBeTruthy();
  });

  it('allows creating a ticket with shadow requester email when user is not registered', async () => {
    const { db } = makeMockDb();
    const currentUser = makeOperator();
    const onClose = vi.fn();
    const onCreated = vi.fn();

    render(
      <PowerSyncContext.Provider value={db}>
        <CreateTicketModal
          open={true}
          onClose={onClose}
          users={[currentUser, makeRequester()]}
          operators={[currentUser]}
          currentUserId={currentUser.id}
          onCreated={onCreated}
        />
      </PowerSyncContext.Provider>,
    );

    selectRadixOption(/ticket type/i, 'Inquiry');
    fireEvent.click(screen.getByLabelText(/unregistered|external requester/i));

    fireEvent.change(screen.getByLabelText(/requester email/i), {
      target: { value: ' Alice@Example.COM ' },
    });
    fireEvent.change(screen.getByLabelText(/requester name/i), {
      target: { value: 'Alice' },
    });
    fireEvent.change(screen.getByLabelText(/^title/i), {
      target: { value: 'VPN question' },
    });

    fireEvent.click(screen.getByRole('button', { name: /create ticket/i }));

    await waitFor(() => {
      expect(mutations.createTicketOptimistic).toHaveBeenCalledWith(
        db,
        expect.objectContaining({
          ticket_type: 'inquiry',
          requester_id: null,
          requester_email: 'alice@example.com',
          requester_name: 'Alice',
          title: 'VPN question',
        }),
      );
    });
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onCreated).toHaveBeenCalledTimes(1);
  });

  it('displays persistent 409 conflict details in ConflictToast at z-40 without popover, respects suppressed, and hands focus on dismiss', () => {
    vi.useFakeTimers();
    try {
      const priorButton = document.createElement('button');
      priorButton.textContent = 'Workspace Control';
      document.body.appendChild(priorButton);
      priorButton.focus();

      const firstEvent: SyncRejectEvent = {
        status: 409,
        code: 'conflict',
        message: 'Conflict on ticket INC-42',
        conflicts: [
          {
            field: 'status',
            server_value: 'resolved',
            client_value: 'mitigated',
          },
        ],
        transactionId: 12,
      };
      const secondEvent: SyncRejectEvent = {
        status: 422,
        code: 'validation_error',
        message: 'Severity is required',
        transactionId: 13,
      };

      const { rerender } = render(
        <ConflictToast initialEvents={[firstEvent, secondEvent]} />,
      );

      const region = screen.getByRole('region', { name: 'Sync notifications' });
      expect(region.hasAttribute('popover')).toBe(false);
      expect(region.getAttribute('aria-live')).toBe('assertive');
      expect(region.className).toContain('fixed');
      expect(region.className).toContain('right-4');
      expect(region.className).toContain('bottom-4');
      expect(region.className).toContain('z-40');
      expect(region.hidden).toBe(false);

      expect(screen.getByText('Sync Conflict (409)')).toBeTruthy();
      expect(screen.getByText('Sync Rejected (422)')).toBeTruthy();
      expect(screen.getByText(/status/i)).toBeTruthy();
      expect(screen.getByText(/resolved/i)).toBeTruthy();

      // Persistent: must NEVER auto-dismiss on a timer.
      vi.advanceTimersByTime(60_000);
      expect(screen.getByText('Sync Conflict (409)')).toBeTruthy();
      expect(screen.getByText('Sync Rejected (422)')).toBeTruthy();

      // Suppressed hides toast tray while modals are open, then restores it when cleared.
      rerender(<ConflictToast initialEvents={[firstEvent, secondEvent]} suppressed={true} />);
      expect(region.hidden).toBe(true);
      rerender(<ConflictToast initialEvents={[firstEvent, secondEvent]} suppressed={false} />);
      expect(region.hidden).toBe(false);

      // Focus handoff: dismissing focused first toast focuses next dismiss button,
      // then dismissing the last toast returns focus to prior workspace control.
      const dismissButtons = screen.getAllByRole('button', { name: /dismiss/i });
      expect(dismissButtons).toHaveLength(2);
      expect(dismissButtons[0].getAttribute('data-toast-dismiss')).toBe('true');

      fireEvent.focus(dismissButtons[0], { relatedTarget: priorButton });
      fireEvent.click(dismissButtons[0]);
      expect(screen.queryByText(/resolved/i)).toBeNull();

      vi.runAllTimers();
      const remainingDismiss = screen.getByRole('button', { name: /dismiss/i });
      expect(document.activeElement).toBe(remainingDismiss);

      fireEvent.click(remainingDismiss);
      expect(screen.queryByText('Severity is required')).toBeNull();
      expect(region.hidden).toBe(true);
      expect(document.activeElement).toBe(priorButton);

      priorButton.remove();
    } finally {
      vi.useRealTimers();
    }
  });

  it('supports virtualized list rendering and j/k keyboard navigation when not focused in an input', () => {
    const currentUser = makeOperator();
    const usersById = new Map([[currentUser.id, currentUser]]);
    const first = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000101',
      ticket_key: 'INC-1',
      title: 'First incident',
    });
    const second = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000102',
      ticket_key: 'INC-2',
      title: 'Second incident',
    });
    const onSelectTicket = vi.fn();

    render(
      <TicketList
        tickets={[first, second]}
        selectedTicketId={first.id}
        onSelectTicket={onSelectTicket}
        filters={{}}
        onFiltersChange={vi.fn()}
        operators={[currentUser]}
        usersById={usersById}
      />,
    );

    expect(screen.getByText('INC-1')).toBeTruthy();
    expect(screen.getByText('Second incident')).toBeTruthy();

    const scrollViewport = screen.getByRole('list').parentElement!;
    expect(scrollViewport.classList.contains('min-h-0')).toBe(true);
    expect(scrollViewport.classList.contains('max-[900px]:min-h-64')).toBe(true);
    expect(scrollViewport.classList.contains('min-h-64')).toBe(false);

    fireEvent.keyDown(document.body, { key: 'j' });
    expect(onSelectTicket).toHaveBeenCalledWith(second.id);

    // Must not navigate when typing inside search input.
    onSelectTicket.mockClear();
    const searchInput = screen.getByLabelText(/search tickets/i);
    searchInput.focus();
    fireEvent.keyDown(searchInput, { key: 'k' });
    expect(onSelectTicket).not.toHaveBeenCalled();
  });

  it('searches archived tickets via API, displays read-only detail, and reopens into active workspace', async () => {
    const currentUser = makeOperator();
    const usersById = new Map([[currentUser.id, currentUser]]);
    const archivedTicket = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000999',
      ticket_key: 'INC-999',
      title: 'Legacy outage',
      status: 'closed',
      is_archived: true,
      closed_at: '2026-01-01T00:00:00Z',
    });
    const reopenedTicket: TicketRecord<'incident'> = {
      ...archivedTicket,
      status: 'in_progress',
      is_archived: false,
      closed_at: null,
      version: 4,
    };

    setAccessToken('ops-token');
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url.startsWith('/api/v1/tickets/search')) {
        expect(url).toContain('include_archived=true');
        return jsonResponse({
          items: [archivedTicket],
          total: 1,
          limit: 25,
          offset: 0,
        });
      }
      if (url === `/api/v1/tickets/${archivedTicket.id}`) {
        return jsonResponse({
          ticket: archivedTicket,
          comments: [],
          links: [],
        });
      }
      if (url === `/api/v1/tickets/${archivedTicket.id}/audit-logs`) {
        return jsonResponse({ items: [] });
      }
      if (url === `/api/v1/tickets/${archivedTicket.id}/reopen`) {
        expect(init?.method).toBe('POST');
        return jsonResponse(reopenedTicket);
      }
      return jsonResponse({ error: 'not_found', message: 'Not found' }, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    const onTicketReopened = vi.fn();
    render(
      <ArchiveSearchView
        operators={[currentUser]}
        usersById={usersById}
        onTicketReopened={onTicketReopened}
      />,
    );

    const row = await screen.findByRole('button', { name: /INC-999/i });
    fireEvent.click(row);

    const reopenBtn = await screen.findByRole('button', { name: /reopen ticket/i });
    fireEvent.click(reopenBtn);

    await waitFor(() => {
      expect(onTicketReopened).toHaveBeenCalledWith(reopenedTicket);
    });
  });

  it('opens CommandPalette on Ctrl+K, supports cmdk keyboard navigation/selection, and closes on Escape', () => {
    const ticket = makeIncidentTicket();
    const secondTicket = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000199',
      ticket_key: 'INC-99',
      title: 'Edge cache invalidation lag',
    });
    const onOpenChange = vi.fn();
    const onSelectTicket = vi.fn();
    const onCreateTicket = vi.fn();
    const onOpenArchive = vi.fn();

    const { rerender } = render(
      <CommandPalette
        open={false}
        onOpenChange={onOpenChange}
        tickets={[ticket, secondTicket]}
        onSelectTicket={onSelectTicket}
        onCreateTicket={onCreateTicket}
        onOpenArchive={onOpenArchive}
      />,
    );

    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    expect(onOpenChange).toHaveBeenCalledWith(true);

    rerender(
      <CommandPalette
        open={true}
        onOpenChange={onOpenChange}
        tickets={[ticket, secondTicket]}
        onSelectTicket={onSelectTicket}
        onCreateTicket={onCreateTicket}
        onOpenArchive={onOpenArchive}
      />,
    );

    const dialog = screen.getByRole('dialog');
    expect(dialog.querySelector('[data-slot="command-dialog"]')).toBeTruthy();

    const searchInput = screen.getByLabelText(/filter tickets and actions/i);
    fireEvent.change(searchInput, { target: { value: 'INC-' } });

    const firstOption = screen.getByRole('option', { name: /INC-42/i });
    const secondOption = screen.getByRole('option', { name: /INC-99/i });
    expect(firstOption.getAttribute('aria-selected')).toBe('true');

    // Keyboard navigation via ArrowDown selects second ticket, Enter invokes it.
    fireEvent.keyDown(searchInput, { key: 'ArrowDown' });
    expect(secondOption.getAttribute('aria-selected')).toBe('true');
    fireEvent.keyDown(searchInput, { key: 'Enter' });
    expect(onSelectTicket).toHaveBeenCalledWith(secondTicket.id);
    expect(onOpenChange).toHaveBeenCalledWith(false);

    // Click selection and Escape close also work cleanly.
    onOpenChange.mockClear();
    onSelectTicket.mockClear();
    fireEvent.click(firstOption);
    expect(onSelectTicket).toHaveBeenCalledWith(ticket.id);
    expect(onOpenChange).toHaveBeenCalledWith(false);

    onOpenChange.mockClear();
    fireEvent.keyDown(dialog, { key: 'Escape' });
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it('subscribes ConflictToast to KinetPowerSyncConnector onSyncError events', async () => {
    const connector = new KinetPowerSyncConnector({
      ensureFreshToken: async () => 'ops-token',
      fetchImpl: vi.fn(async () =>
        jsonResponse(
          {
            error: 'conflict',
            message: 'Version mismatch',
            conflicts: [{ field: 'priority', server_value: 'urgent', client_value: 'low' }],
          },
          409,
        ),
      ),
    });

    render(<ConflictToast connector={connector} />);

    // Trigger upload rejection via connector
    const tx = {
      crud: [
        {
          clientId: 1,
          id: '01950000-0000-7000-8000-000000000101',
          op: 'PATCH',
          table: 'tickets',
          opData: { priority: 'low' },
          previousValues: { priority: 'medium', version: 1 },
          transactionId: 1,
        },
      ],
      transactionId: 1,
      haveMore: false,
      complete: vi.fn(async () => undefined),
    };
    const queueDb = {
      getNextCrudTransaction: vi.fn().mockResolvedValueOnce(tx).mockResolvedValueOnce(null),
    } as unknown as CommonPowerSyncDatabase;

    await connector.uploadData(queueDb);

    expect(await screen.findByText(/priority/i)).toBeTruthy();
    expect(screen.getByText(/urgent/i)).toBeTruthy();
  });

  it('preserves unsaved TicketDetail comment draft and CreateTicketModal inputs across reactive reference refreshes', () => {
    const { db } = makeMockDb();
    const currentUser = makeOperator();
    const usersById = new Map([[currentUser.id, currentUser]]);
    const ticket = makeIncidentTicket();

    const { rerender } = render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticket}
          comments={[]}
          links={[]}
          currentUserId={currentUser.id}
          operators={[currentUser]}
          usersById={usersById}
        />
      </PowerSyncContext.Provider>,
    );

    const newCommentInput = screen.getByLabelText(/new comment/i) as HTMLTextAreaElement;
    fireEvent.change(newCommentInput, { target: { value: 'Drafting root cause' } });

    // Simulate PowerSync emitting a refreshed row object with updated_at and cloned details.
    rerender(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={{
            ...ticket,
            updated_at: '2026-12-05T08:45:00Z',
            details: { ...ticket.details },
          }}
          comments={[]}
          links={[]}
          currentUserId={currentUser.id}
          operators={[currentUser]}
          usersById={usersById}
        />
      </PowerSyncContext.Provider>,
    );

    expect((screen.getByLabelText(/new comment/i) as HTMLTextAreaElement).value).toBe(
      'Drafting root cause',
    );

    // Also verify CreateTicketModal does not wipe user input when users array refreshes while open.
    const modal = render(
      <PowerSyncContext.Provider value={db}>
        <CreateTicketModal
          open={true}
          onClose={vi.fn()}
          users={[currentUser]}
          operators={[currentUser]}
          currentUserId={currentUser.id}
        />
      </PowerSyncContext.Provider>,
    );

    const titleInput = modal.getByLabelText(/^title/i) as HTMLInputElement;
    fireEvent.change(titleInput, { target: { value: 'Work in progress title' } });

    modal.rerender(
      <PowerSyncContext.Provider value={db}>
        <CreateTicketModal
          open={true}
          onClose={vi.fn()}
          users={[currentUser, makeRequester()]}
          operators={[currentUser]}
          currentUserId={currentUser.id}
        />
      </PowerSyncContext.Provider>,
    );

    expect((modal.getByLabelText(/^title/i) as HTMLInputElement).value).toBe(
      'Work in progress title',
    );
  });

  it('queries local SQLite via db.getAll for unfiltered candidates in CommandPalette and TicketDetail link search', async () => {
    const currentUser = makeOperator();
    const incident = makeIncidentTicket();
    const problemRow = {
      id: '01950000-0000-7000-8000-000000000777',
      ticket_key: 'PRB-77',
      ticket_type: 'problem',
      title: 'Database pool exhaustion',
      description: 'Exhausted pg pool',
      status: 'investigating',
      priority: 'high',
      requester_id: currentUser.id,
      requester_email: currentUser.email,
      requester_name: currentUser.display_name,
      assignee_id: currentUser.id,
      details: '{}',
      version: 2,
      created_at: '2026-12-05T07:00:00Z',
      updated_at: '2026-12-05T08:00:00Z',
      closed_at: null,
    };
    const { dbWithGetAll, getAll } = makeMockDb([problemRow]);
    const usersById = new Map([[currentUser.id, currentUser]]);

    // TicketDetail only receives filtered activeTickets=[incident], yet link target search must find PRB-77 via db.getAll.
    render(
      <PowerSyncContext.Provider value={dbWithGetAll}>
        <TicketDetail
          ticket={incident}
          comments={[]}
          links={[]}
          currentUserId={currentUser.id}
          operators={[currentUser]}
          usersById={usersById}
          activeTickets={[incident]}
        />
      </PowerSyncContext.Provider>,
    );

    const filterInput = screen.getByLabelText(/filter target/i);
    fireEvent.change(filterInput, { target: { value: 'PRB-77' } });

    await waitFor(() => {
      expect(getAll).toHaveBeenCalled();
    });
    const targetTrigger = screen.getByRole('combobox', { name: /target ticket/i });
    await waitFor(() => {
      expect(targetTrigger.textContent).toContain('PRB-77 — Database pool exhaustion');
    });
    fireEvent.click(targetTrigger);
    const targetListbox = screen.getByRole('listbox');
    expect(
      within(targetListbox).getByRole('option', { name: /PRB-77 — Database pool exhaustion/i }),
    ).toBeTruthy();
    fireEvent.keyDown(targetListbox, { key: 'Escape' });

    const lastDetailQuery = getAll.mock.calls.at(-1) as unknown as [string, unknown[]];
    expect(lastDetailQuery[0]).toContain('id != ?');
    expect(lastDetailQuery[0]).toContain('LIMIT ?');
    expect(lastDetailQuery[1]).toContain(incident.id);
    expect(lastDetailQuery[1]).toContain(50);

    // CommandPalette only receives filtered tickets=[incident], yet must show PRB-77 from db.getAll.
    getAll.mockClear();
    const onSelectTicket = vi.fn();
    render(
      <PowerSyncContext.Provider value={dbWithGetAll}>
        <CommandPalette
          open={true}
          onOpenChange={vi.fn()}
          tickets={[incident]}
          onSelectTicket={onSelectTicket}
          onCreateTicket={vi.fn()}
          onOpenArchive={vi.fn()}
        />
      </PowerSyncContext.Provider>,
    );

    const problemAction = await screen.findByRole('option', {
      name: /PRB-77 — Database pool exhaustion/i,
    });
    expect(getAll).toHaveBeenCalled();
    fireEvent.click(problemAction);
    expect(onSelectTicket).toHaveBeenCalledWith(problemRow.id);
  });

  it('rejects non-ISO-8601 values on change_request, release, and request timestamp detail fields', async () => {
    const { db } = makeMockDb();
    const currentUser = makeOperator();

    render(
      <PowerSyncContext.Provider value={db}>
        <CreateTicketModal
          open={true}
          onClose={vi.fn()}
          users={[currentUser]}
          operators={[currentUser]}
          currentUserId={currentUser.id}
        />
      </PowerSyncContext.Provider>,
    );

    fireEvent.change(screen.getByLabelText(/^title/i), { target: { value: 'Deploy v2' } });

    // 1. change_request -> planned_start_at
    selectRadixOption(/ticket type/i, 'Change Request');
    fireEvent.change(screen.getByLabelText(/planned start at/i), {
      target: { value: 'next Tuesday' },
    });
    fireEvent.click(screen.getByRole('button', { name: /create ticket/i }));
    expect(await screen.findByRole('alert')).toBeTruthy();
    expect(mutations.createTicketOptimistic).not.toHaveBeenCalled();

    // 2. release -> planned_release_at
    selectRadixOption(/ticket type/i, 'Release');
    fireEvent.change(screen.getByLabelText(/planned release at/i), { target: { value: 'soon' } });
    fireEvent.click(screen.getByRole('button', { name: /create ticket/i }));
    expect(await screen.findByRole('alert')).toBeTruthy();
    expect(mutations.createTicketOptimistic).not.toHaveBeenCalled();

    // 3. request -> requested_due_at
    selectRadixOption(/ticket type/i, 'Request');
    fireEvent.change(screen.getByLabelText(/requested due at/i), { target: { value: 'tomorrow' } });
    fireEvent.click(screen.getByRole('button', { name: /create ticket/i }));
    expect(await screen.findByRole('alert')).toBeTruthy();
    expect(mutations.createTicketOptimistic).not.toHaveBeenCalled();

    // 4. TicketDetail update path also rejects invalid ISO-8601 on change_request planned_end_at
    const changeTicket: TicketRecord<'change_request'> = {
      id: '01950000-0000-7000-8000-000000000801',
      ticket_key: 'CHG-12',
      ticket_type: 'change_request',
      title: 'Rotate certs',
      description: '',
      status: 'draft',
      priority: 'medium',
      requester_id: currentUser.id,
      requester_email: currentUser.email,
      requester_name: currentUser.display_name,
      assignee_id: currentUser.id,
      details: {},
      version: 1,
      is_archived: false,
      created_at: '2026-12-05T08:00:00Z',
      updated_at: '2026-12-05T08:00:00Z',
      closed_at: null,
    };

    cleanup();
    render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={changeTicket}
          comments={[]}
          links={[]}
          currentUserId={currentUser.id}
          operators={[currentUser]}
          usersById={new Map([[currentUser.id, currentUser]])}
        />
      </PowerSyncContext.Provider>,
    );

    fireEvent.change(screen.getByLabelText(/planned end at/i), { target: { value: 'invalid-date' } });
    fireEvent.click(screen.getByRole('button', { name: /save details/i }));
    expect(await screen.findByRole('alert')).toBeTruthy();
    expect(mutations.updateTicketOptimistic).not.toHaveBeenCalled();
  });

  it('uses submittedFilters when paginating ArchiveSearchView and ignores aborted or stale responses', async () => {
    const currentUser = makeOperator();
    const usersById = new Map([[currentUser.id, currentUser]]);
    const ticket1 = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000901',
      ticket_key: 'INC-100',
      title: 'Stale first result',
      status: 'closed',
      is_archived: true,
    });
    const ticket2 = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000902',
      ticket_key: 'INC-200',
      title: 'Fresh second result',
      status: 'closed',
      is_archived: true,
    });

    setAccessToken('ops-token');

    let resolveSlowSearch!: (res: Response) => void;
    let slowSearchSignal: AbortSignal | null | undefined;
    let resolveSlowDetail!: (res: Response) => void;
    let slowDetailSignal: AbortSignal | null | undefined;
    const seenSearchUrls: string[] = [];

    globalThis.fetch = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url.startsWith('/api/v1/tickets/search')) {
        seenSearchUrls.push(url);
        if (url.includes('q=first')) {
          slowSearchSignal = init?.signal;
          return new Promise<Response>((resolve) => {
            resolveSlowSearch = resolve;
          });
        }
        if (url.includes('q=second')) {
          return Promise.resolve(
            jsonResponse({ items: [ticket2], total: 1, limit: 25, offset: 0 }),
          );
        }
        if (url.includes('offset=25')) {
          return Promise.resolve(
            jsonResponse({ items: [ticket2], total: 30, limit: 25, offset: 25 }),
          );
        }
        return Promise.resolve(
          jsonResponse({ items: [ticket1, ticket2], total: 30, limit: 25, offset: 0 }),
        );
      }

      if (url === `/api/v1/tickets/${ticket1.id}`) {
        slowDetailSignal = init?.signal;
        return new Promise<Response>((resolve) => {
          resolveSlowDetail = resolve;
        });
      }
      if (url === `/api/v1/tickets/${ticket2.id}`) {
        return Promise.resolve(
          jsonResponse({ ticket: ticket2, comments: [], links: [] }),
        );
      }
      return Promise.resolve(jsonResponse({ error: 'not_found', message: 'Not found' }, 404));
    }) as typeof fetch;

    render(
      <ArchiveSearchView
        operators={[currentUser]}
        usersById={usersById}
        onTicketReopened={vi.fn()}
      />,
    );

    await screen.findByRole('button', { name: /INC-100/i });

    // 1. Edit draft filter WITHOUT submitting Search Archive, then click Next -> pagination must use submittedFilters (no ticket_type=release).
    selectRadixOption(/^type$/i, 'Release');
    fireEvent.click(screen.getByRole('button', { name: /^next$/i }));

    await waitFor(() => {
      expect(seenSearchUrls.some((u) => u.includes('offset=25'))).toBe(true);
    });
    const paginatedUrl = seenSearchUrls.find((u) => u.includes('offset=25'))!;
    expect(paginatedUrl).not.toContain('ticket_type=release');

    // Reset draft type back to all and test out-of-order search abort/staleness.
    selectRadixOption(/^type$/i, 'All types');
    fireEvent.change(screen.getByLabelText(/keyword/i), { target: { value: 'first' } });
    fireEvent.click(screen.getByRole('button', { name: /search archive/i }));

    fireEvent.change(screen.getByLabelText(/keyword/i), { target: { value: 'second' } });
    fireEvent.click(screen.getByRole('button', { name: /search archive/i }));

    expect(await screen.findByRole('button', { name: /INC-200/i })).toBeTruthy();
    expect(slowSearchSignal?.aborted).toBe(true);

    // Resolve stale search #1 after search #2 already completed -> must NOT overwrite INC-200 with INC-100.
    resolveSlowSearch(jsonResponse({ items: [ticket1], total: 1, limit: 25, offset: 0 }));
    await waitFor(() => {
      expect(screen.queryByRole('button', { name: /INC-100/i })).toBeNull();
    });
    expect(screen.getByRole('button', { name: /INC-200/i })).toBeTruthy();

    // Test out-of-order row detail selection: click slow row (via fresh search returning both)
    fireEvent.change(screen.getByLabelText(/keyword/i), { target: { value: '' } });
    fireEvent.click(screen.getByRole('button', { name: /search archive/i }));
    const row1Btn = await screen.findByRole('button', { name: /INC-100/i });
    const row2Btn = screen.getByRole('button', { name: /INC-200/i });

    fireEvent.click(row1Btn);
    fireEvent.click(row2Btn);

    expect(await screen.findByRole('heading', { name: /Fresh second result/i })).toBeTruthy();
    expect(slowDetailSignal?.aborted).toBe(true);

    // Resolve stale row 1 detail after row 2 resolved -> must keep row 2 detail!
    resolveSlowDetail(jsonResponse({ ticket: ticket1, comments: [], links: [] }));
    await waitFor(() => {
      expect(screen.getByRole('heading', { name: /Fresh second result/i })).toBeTruthy();
      expect(screen.queryByRole('heading', { name: /Stale first result/i })).toBeNull();
    });
  });

  it('encodes ticketId with encodeURIComponent in ArchiveSearchView and TicketDetail audit-logs fetches', async () => {
    const currentUser = makeOperator();
    const usersById = new Map([[currentUser.id, currentUser]]);
    const specialId = 'arch/id?foo#bar';
    const encodedId = encodeURIComponent(specialId);
    const archivedTicket = makeIncidentTicket({
      id: specialId,
      ticket_key: 'INC-888',
      title: 'Encoded archive ticket',
      status: 'closed',
      is_archived: true,
    });
    const reopenedTicket = { ...archivedTicket, status: 'in_progress', is_archived: false };

    setAccessToken('ops-token');
    const seenRequests: string[] = [];
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      seenRequests.push(`${init?.method ?? 'GET'} ${url}`);
      if (url.startsWith('/api/v1/tickets/search')) {
        return jsonResponse({ items: [archivedTicket], total: 1, limit: 25, offset: 0 });
      }
      if (url === `/api/v1/tickets/${encodedId}`) {
        return jsonResponse({ ticket: archivedTicket, comments: [], links: [] });
      }
      if (url === `/api/v1/tickets/${encodedId}/audit-logs`) {
        return jsonResponse({ items: [] });
      }
      if (url === `/api/v1/tickets/${encodedId}/reopen` && init?.method === 'POST') {
        return jsonResponse(reopenedTicket);
      }
      return jsonResponse({ error: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    const onTicketReopened = vi.fn();
    render(
      <ArchiveSearchView
        operators={[currentUser]}
        usersById={usersById}
        onTicketReopened={onTicketReopened}
      />,
    );

    fireEvent.click(await screen.findByRole('button', { name: /INC-888/i }));
    await screen.findByRole('heading', { name: /Encoded archive ticket/i });

    fireEvent.click(screen.getByRole('tab', { name: /audit history/i }));
    await screen.findByText(/no audit entries recorded/i);

    fireEvent.click(screen.getByRole('button', { name: /reopen ticket/i }));
    await waitFor(() => {
      expect(onTicketReopened).toHaveBeenCalledWith(reopenedTicket);
    });

    expect(seenRequests).toContain(`GET /api/v1/tickets/${encodedId}`);
    expect(seenRequests).toContain(`GET /api/v1/tickets/${encodedId}/audit-logs`);
    expect(seenRequests).toContain(`POST /api/v1/tickets/${encodedId}/reopen`);
  });

  it('round-trips ArchiveSearchView Radix Select filters, Include archived Checkbox, Reset button, and delayed Skeleton without leaking __empty__', async () => {
    vi.useFakeTimers();
    try {
      const currentUser = makeOperator();
      const usersById = new Map([[currentUser.id, currentUser]]);
      const requestedUrls: string[] = [];
      let resolveDelayedSearch: ((res: Response) => void) | null = null;

      setAccessToken('ops-token');
      globalThis.fetch = vi.fn((input: RequestInfo | URL) => {
        const url = typeof input === 'string' ? input : input.toString();
        requestedUrls.push(url);
        if (url.includes('q=slow')) {
          return new Promise<Response>((resolve) => {
            resolveDelayedSearch = resolve;
          });
        }
        return Promise.resolve(jsonResponse({ items: [], total: 0, limit: 25, offset: 0 }));
      }) as typeof fetch;

      render(
        <ArchiveSearchView
          operators={[currentUser]}
          usersById={usersById}
          onTicketReopened={vi.fn()}
        />,
      );

      await act(async () => {
        await Promise.resolve();
      });
      expect(requestedUrls[0]).toBe('/api/v1/tickets/search?include_archived=true&limit=25&offset=0');

      // Select all filter controls + uncheck Include archived, submit Search Archive
      fireEvent.change(screen.getByLabelText(/keyword/i), { target: { value: 'gateway' } });
      selectRadixOption(/^type$/i, 'Incident');
      selectRadixOption(/^status$/i, 'In Progress');
      selectRadixOption(/^priority$/i, 'Urgent');
      selectRadixOption(/^assignee$/i, 'Ops Alice');
      const archivedCheckbox = screen.getByRole('checkbox', { name: /include archived/i });
      expect(archivedCheckbox.getAttribute('aria-checked')).toBe('true');
      fireEvent.click(archivedCheckbox);
      expect(archivedCheckbox.getAttribute('aria-checked')).toBe('false');

      fireEvent.click(screen.getByRole('button', { name: /search archive/i }));
      await act(async () => {
        await Promise.resolve();
      });

      expect(requestedUrls.at(-1)).toBe(
        `/api/v1/tickets/search?q=gateway&ticket_type=incident&status=in_progress&priority=urgent&assignee_id=${encodeURIComponent(currentUser.id)}&include_archived=false&limit=25&offset=0`,
      );

      // Reset each Radix Select back to empty sentinel and re-submit -> zero __empty__ leaked
      selectRadixOption(/^type$/i, 'All types');
      selectRadixOption(/^status$/i, 'All statuses');
      selectRadixOption(/^priority$/i, 'All priorities');
      selectRadixOption(/^assignee$/i, 'Anyone');
      fireEvent.click(screen.getByRole('button', { name: /search archive/i }));
      await act(async () => {
        await Promise.resolve();
      });

      expect(requestedUrls.at(-1)).toBe(
        '/api/v1/tickets/search?q=gateway&include_archived=false&limit=25&offset=0',
      );

      // Reset button restores INITIAL_FILTERS and fetches default query
      fireEvent.click(screen.getByRole('button', { name: /^reset$/i }));
      await act(async () => {
        await Promise.resolve();
      });
      expect(requestedUrls.at(-1)).toBe('/api/v1/tickets/search?include_archived=true&limit=25&offset=0');
      expect(archivedCheckbox.getAttribute('aria-checked')).toBe('true');

      for (const url of requestedUrls) {
        expect(url).not.toContain('__empty__');
      }

      // Delayed Skeleton appears only after 200ms and never renders <progress>
      fireEvent.change(screen.getByLabelText(/keyword/i), { target: { value: 'slow' } });
      fireEvent.click(screen.getByRole('button', { name: /search archive/i }));
      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();
      expect(document.querySelector('progress')).toBeNull();

      act(() => {
        vi.advanceTimersByTime(199);
      });
      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();

      act(() => {
        vi.advanceTimersByTime(1);
      });
      const loadingStatus = screen.getByRole('status', { name: /searching archive/i });
      expect(loadingStatus.getAttribute('aria-busy')).toBe('true');
      expect(document.querySelectorAll('[data-slot="skeleton"]').length).toBeGreaterThan(0);
      expect(document.querySelector('progress')).toBeNull();

      await act(async () => {
        resolveDelayedSearch?.(jsonResponse({ items: [], total: 0, limit: 25, offset: 0 }));
        await Promise.resolve();
      });
      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it('renders TicketSidebar with All Tickets, all six ITSM ticket types, live counts, and Archive Search', () => {
    const onSelectView = vi.fn();
    const onOpenArchive = vi.fn();

    render(
      <TicketSidebar
        selectedView="problem"
        archiveOpen={false}
        totalCount={15}
        countsByType={{
          incident: 4,
          change_request: 2,
          inquiry: 3,
          problem: 1,
          release: 2,
          request: 3,
        }}
        onSelectView={onSelectView}
        onOpenArchive={onOpenArchive}
      />,
    );

    const nav = screen.getByRole('navigation', { name: /ticket types/i });
    expect(within(nav).getByRole('button', { name: /all tickets.*15/i })).toBeTruthy();
    expect(within(nav).getByRole('button', { name: /INC-.*Incident.*4/i })).toBeTruthy();
    expect(within(nav).getByRole('button', { name: /CHG-.*Change Request.*2/i })).toBeTruthy();
    expect(within(nav).getByRole('button', { name: /INQ-.*Inquiry.*3/i })).toBeTruthy();
    const problemBtn = within(nav).getByRole('button', { name: /PRB-.*Problem.*1/i });
    expect(problemBtn.getAttribute('aria-current')).toBe('page');
    expect(within(nav).getByRole('button', { name: /REL-.*Release.*2/i })).toBeTruthy();
    expect(within(nav).getByRole('button', { name: /REQ-.*Request.*3/i })).toBeTruthy();

    fireEvent.click(within(nav).getByRole('button', { name: /INC-.*Incident/i }));
    expect(onSelectView).toHaveBeenCalledWith('incident');

    fireEvent.click(within(nav).getByRole('button', { name: /archive search/i }));
    expect(onOpenArchive).toHaveBeenCalledTimes(1);
  });

  it('implements WAI-ARIA tabs pattern, sibling close buttons, middle-click close, and keyboard navigation in WorkspaceTabs', () => {
    const onSelectTab = vi.fn();
    const onCloseTab = vi.fn();

    render(
      <WorkspaceTabs
        activeTabId="t1"
        openTabs={[
          { id: 't1', ticket_key: 'INC-10', title: 'Database latency' },
          { id: 't2', ticket_key: 'PRB-4', title: 'Connection pool exhaustion' },
        ]}
        onSelectTab={onSelectTab}
        onCloseTab={onCloseTab}
        listPanel={<div>List panel content</div>}
        detailPanel={<div>Detail panel content</div>}
      />,
    );

    const tablist = screen.getByRole('tablist', { name: /open workspace views/i });
    const tabs = within(tablist).getAllByRole('tab');
    expect(tabs).toHaveLength(3);

    const [listTab, firstDetailTab, secondDetailTab] = tabs;
    expect(listTab.getAttribute('aria-selected')).toBe('false');
    expect(listTab.tabIndex).toBe(-1);
    expect(firstDetailTab.getAttribute('aria-selected')).toBe('true');
    expect(firstDetailTab.tabIndex).toBe(0);
    expect(secondDetailTab.getAttribute('aria-selected')).toBe('false');
    expect(secondDetailTab.tabIndex).toBe(-1);

    // Active detail tab uses w-max + max-w-[22rem] (never min-w-max, which overrides max-width).
    const firstTabClasses = firstDetailTab.parentElement!.className.split(/\s+/);
    expect(firstTabClasses).toContain('w-max');
    expect(firstTabClasses).toContain('min-w-[8.5rem]');
    expect(firstTabClasses).toContain('max-w-[22rem]');
    expect(firstTabClasses).not.toContain('min-w-max');

    // Every tab has aria-controls referencing an existing tabpanel.
    const detailPanelId = firstDetailTab.getAttribute('aria-controls');
    expect(detailPanelId).toBeTruthy();
    const visiblePanel = screen.getByRole('tabpanel');
    expect(visiblePanel.id).toBe(detailPanelId);
    expect(visiblePanel.getAttribute('aria-labelledby')).toBe(firstDetailTab.id);

    // Close buttons must NEVER be nested inside a role="tab" button.
    const closeInc10 = screen.getByRole('button', { name: 'Close INC-10' });
    expect(closeInc10.closest('[role="tab"]')).toBeNull();

    // Keyboard navigation: ArrowRight, ArrowLeft, Home, End, Delete.
    firstDetailTab.focus();
    fireEvent.keyDown(firstDetailTab, { key: 'ArrowRight' });
    expect(onSelectTab).toHaveBeenLastCalledWith('t2');
    expect(document.activeElement).toBe(secondDetailTab);

    fireEvent.keyDown(secondDetailTab, { key: 'Home' });
    expect(onSelectTab).toHaveBeenLastCalledWith(LIST_TAB_ID);
    expect(document.activeElement).toBe(listTab);

    fireEvent.keyDown(listTab, { key: 'End' });
    expect(onSelectTab).toHaveBeenLastCalledWith('t2');
    expect(document.activeElement).toBe(secondDetailTab);

    fireEvent.keyDown(secondDetailTab, { key: 'ArrowLeft' });
    expect(onSelectTab).toHaveBeenLastCalledWith('t1');

    // Delete on pinned Ticket List tab must NOT close anything.
    fireEvent.keyDown(listTab, { key: 'Delete' });
    expect(onCloseTab).not.toHaveBeenCalled();

    // Delete on closable tab requests close with adjacent focus.
    fireEvent.keyDown(firstDetailTab, { key: 'Delete' });
    expect(onCloseTab).toHaveBeenCalledWith('t1', { focusAdjacent: true });

    // Middle-click (auxclick button === 1) closes the tab.
    onCloseTab.mockClear();
    const secondTabWrapper = secondDetailTab.parentElement!;
    fireEvent.mouseDown(secondTabWrapper, { button: 1 });
    fireEvent(
      secondTabWrapper,
      new MouseEvent('auxclick', { bubbles: true, cancelable: true, button: 1 }),
    );
    expect(onCloseTab).toHaveBeenCalledWith('t2', { focusAdjacent: false });
  });

  it('supports hideTypeFilter, distinct j/k highlight vs Enter open, and preserves sidebar ticketType on Clear in TicketList', () => {
    const currentUser = makeOperator();
    const usersById = new Map([[currentUser.id, currentUser]]);
    const first = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000101',
      ticket_key: 'INC-1',
      title: 'First incident',
    });
    const second = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000102',
      ticket_key: 'INC-2',
      title: 'Second incident',
    });
    const onSelectTicket = vi.fn();
    const onOpenTicket = vi.fn();
    const onFiltersChange = vi.fn();

    render(
      <TicketList
        tickets={[first, second]}
        selectedTicketId={first.id}
        onSelectTicket={onSelectTicket}
        onOpenTicket={onOpenTicket}
        filters={{ ticketType: 'incident', status: 'in_progress' }}
        onFiltersChange={onFiltersChange}
        operators={[currentUser]}
        usersById={usersById}
        hideTypeFilter={true}
        viewTitle="Incident"
      />,
    );

    expect(screen.queryByLabelText(/^type$/i)).toBeNull();
    expect(screen.getByRole('heading', { name: 'Incident' })).toBeTruthy();

    // j highlights second ticket without opening a detail tab.
    fireEvent.keyDown(document.body, { key: 'j' });
    expect(onSelectTicket).toHaveBeenCalledWith(second.id);
    expect(onOpenTicket).not.toHaveBeenCalled();

    // Enter opens the currently highlighted ticket.
    fireEvent.keyDown(document.body, { key: 'Enter' });
    expect(onOpenTicket).toHaveBeenCalledWith(first.id);

    // Clear resets list filters while keeping sidebar ticketType.
    fireEvent.click(screen.getByRole('button', { name: /^clear$/i }));
    expect(onFiltersChange).toHaveBeenCalledWith({ ticketType: 'incident' });
  });

  it('renders TicketSidebar Users navigation under Administration only when showUsersNav and onOpenUsers are provided', () => {
    const onSelectView = vi.fn();
    const onOpenArchive = vi.fn();
    const onOpenUsers = vi.fn();

    const { rerender } = render(
      <TicketSidebar
        selectedView="problem"
        archiveOpen={false}
        usersOpen={true}
        showUsersNav={true}
        totalCount={5}
        countsByType={{
          incident: 2,
          change_request: 0,
          inquiry: 1,
          problem: 2,
          release: 0,
          request: 0,
        }}
        onSelectView={onSelectView}
        onOpenArchive={onOpenArchive}
        onOpenUsers={onOpenUsers}
      />,
    );

    const nav = screen.getByRole('navigation', { name: /ticket types/i });
    expect(within(nav).getByRole('heading', { name: /administration/i })).toBeTruthy();
    const usersBtn = within(nav).getByRole('button', { name: /USR.*Users/i });
    expect(usersBtn.getAttribute('aria-current')).toBe('page');
    expect(
      within(nav).getByRole('button', { name: /PRB-.*Problem/i }).getAttribute('aria-current'),
    ).toBeNull();
    expect(
      within(nav).getByRole('button', { name: /archive search/i }).getAttribute('aria-current'),
    ).toBeNull();

    fireEvent.click(usersBtn);
    expect(onOpenUsers).toHaveBeenCalledTimes(1);

    rerender(
      <TicketSidebar
        selectedView="problem"
        archiveOpen={false}
        usersOpen={false}
        showUsersNav={false}
        totalCount={5}
        countsByType={{
          incident: 2,
          change_request: 0,
          inquiry: 1,
          problem: 2,
          release: 0,
          request: 0,
        }}
        onSelectView={onSelectView}
        onOpenArchive={onOpenArchive}
        onOpenUsers={onOpenUsers}
      />,
    );

    expect(within(nav).queryByRole('heading', { name: /administration/i })).toBeNull();
    expect(within(nav).queryByRole('button', { name: /users/i })).toBeNull();

    rerender(
      <TicketSidebar
        selectedView="problem"
        archiveOpen={false}
        totalCount={5}
        countsByType={{
          incident: 2,
          change_request: 0,
          inquiry: 1,
          problem: 2,
          release: 0,
          request: 0,
        }}
        onSelectView={onSelectView}
        onOpenArchive={onOpenArchive}
      />,
    );

    expect(within(nav).queryByRole('heading', { name: /administration/i })).toBeNull();
    expect(within(nav).queryByRole('button', { name: /users/i })).toBeNull();
  });

  it('exposes Open User Management in CommandPalette only when onOpenUsers is provided', () => {
    const onOpenChange = vi.fn();
    const onOpenUsers = vi.fn();

    const { rerender } = render(
      <CommandPalette
        open={true}
        onOpenChange={onOpenChange}
        tickets={[]}
        onSelectTicket={vi.fn()}
        onCreateTicket={vi.fn()}
        onOpenArchive={vi.fn()}
        onOpenUsers={onOpenUsers}
      />,
    );

    fireEvent.click(screen.getByRole('option', { name: /open user management/i }));
    expect(onOpenChange).toHaveBeenCalledWith(false);
    expect(onOpenUsers).toHaveBeenCalledTimes(1);

    rerender(
      <CommandPalette
        open={true}
        onOpenChange={onOpenChange}
        tickets={[]}
        onSelectTicket={vi.fn()}
        onCreateTicket={vi.fn()}
        onOpenArchive={vi.fn()}
      />,
    );

    expect(screen.queryByRole('option', { name: /open user management/i })).toBeNull();
  });

  it('includes active admin users alongside active operators in useUsersDirectory().operators', () => {
    const rows = [
      {
        id: 'u-admin-active',
        display_name: 'Active Admin',
        email: 'admin@kinet.local',
        role: 'admin',
        is_active: 1,
        updated_at: '2026-12-06T00:00:00Z',
      },
      {
        id: 'u-admin-inactive',
        display_name: 'Inactive Admin',
        email: 'inactive-admin@kinet.local',
        role: 'admin',
        is_active: 0,
        updated_at: '2026-12-06T00:00:00Z',
      },
      {
        id: 'u-op-active',
        display_name: 'Active Operator',
        email: 'op@kinet.local',
        role: 'operator',
        is_active: 1,
        updated_at: '2026-12-06T00:00:00Z',
      },
      {
        id: 'u-req-active',
        display_name: 'Active Requester',
        email: 'req@kinet.local',
        role: 'requester',
        is_active: 1,
        updated_at: '2026-12-06T00:00:00Z',
      },
    ];

    const watchableDb = {
      currentStatus: {},
      registerListener: () => () => undefined,
      customQuery: () => ({
        watch: () => {
          const state = { isLoading: false, isFetching: false, data: rows, error: undefined };
          return {
            state,
            registerListener: (listener: { onStateChange: (s: typeof state) => void }) => {
              listener.onStateChange(state);
              return () => undefined;
            },
            updateSettings: () => undefined,
            close: () => undefined,
          };
        },
      }),
    } as unknown as CommonPowerSyncDatabase;

    function DirectoryProbe() {
      const { operators, users } = useUsersDirectory();
      return (
        <div
          data-testid="dir-probe"
          data-users={users.map((u) => u.id).join(',')}
          data-operators={operators.map((u) => u.id).join(',')}
        />
      );
    }

    render(
      <PowerSyncContext.Provider value={watchableDb}>
        <DirectoryProbe />
      </PowerSyncContext.Provider>,
    );

    const probe = screen.getByTestId('dir-probe');
    expect(probe.getAttribute('data-users')).toBe(
      'u-admin-active,u-admin-inactive,u-op-active,u-req-active',
    );
    expect(probe.getAttribute('data-operators')).toBe('u-admin-active,u-op-active');
  });

  it('renders TicketDetail header pills, title Reset, Version fact, monochrome internal lock SVG, and mode-reactive internal composer', () => {
    const { db } = makeMockDb();
    const currentUser = makeOperator();
    const usersById = new Map([[currentUser.id, currentUser]]);
    const ticket = makeIncidentTicket({ status: 'in_progress', priority: 'urgent', version: 7 });
    const comments: TicketCommentRecord[] = [
      {
        id: '01950000-0000-7000-8000-000000000399',
        ticket_id: ticket.id,
        author_id: currentUser.id,
        author_display_name: currentUser.display_name,
        visibility: 'internal',
        body: 'Sensitive diagnostic output',
        is_archived: false,
        created_at: '2026-12-05T08:10:00Z',
        updated_at: '2026-12-05T08:10:00Z',
      },
    ];

    const { container } = render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticket}
          comments={comments}
          links={[]}
          currentUserId={currentUser.id}
          operators={[currentUser]}
          usersById={usersById}
          activeTickets={[ticket]}
        />
      </PowerSyncContext.Provider>,
    );

    // Header includes semantic status pill + priority badge + Version fact in <dl>
    const header = container.querySelector('header')!;
    expect(header.querySelector('[data-status-slot="active"]')).toBeTruthy();
    expect(header.querySelector('[data-priority-tier="critical"]')).toBeTruthy();
    const factsRow = container.querySelector('dl')!;
    expect(within(factsRow).getByText('Version')).toBeTruthy();
    expect(within(factsRow).getByText('v7')).toBeTruthy();

    // Dirty title shows Reset alongside Save Title, and Reset restores original title
    const titleInput = screen.getByLabelText(/ticket title/i) as HTMLInputElement;
    fireEvent.change(titleInput, { target: { value: 'Temporary edited title' } });
    const resetBtn = screen.getByRole('button', { name: /^reset$/i });
    fireEvent.click(resetBtn);
    expect(titleInput.value).toBe(ticket.title);

    // Internal comment carries monochrome SVG lock (never emoji U+1F512)
    const internalBadge = container.querySelector('[data-comment-visibility="internal"]')!;
    expect(internalBadge.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
    expect(internalBadge.textContent).not.toContain('\u{1F512}');

    // Mode-reactive composer adopts amber internal tint when visibility switches to internal
    const composer = screen.getByLabelText(/new comment/i).closest('form')!;
    expect(composer.getAttribute('data-visibility')).toBe('public');
    selectRadixOption(/^visibility$/i, /internal/i);
    expect(composer.getAttribute('data-visibility')).toBe('internal');
    expect(composer.className).toContain('bg-[var(--color-internal-surface)]');
    expect(composer.className).toContain('border-s-[var(--color-internal-border)]');
  });

  it('delays Audit History Skeleton placeholder by 200ms on slow network fetch and renders structured monospace diffs', async () => {
    vi.useFakeTimers();
    try {
      const { db } = makeMockDb();
      const currentUser = makeOperator();
      const usersById = new Map([[currentUser.id, currentUser]]);
      const ticket = makeIncidentTicket();

      let resolveAudit!: (res: Response) => void;
      setAccessToken('ops-token');
      globalThis.fetch = vi.fn((input: RequestInfo | URL) => {
        const url = typeof input === 'string' ? input : input.toString();
        if (url === `/api/v1/tickets/${ticket.id}/audit-logs`) {
          return new Promise<Response>((resolve) => {
            resolveAudit = resolve;
          });
        }
        return Promise.resolve(jsonResponse({ enabled: false, priority: null, detail_fields: [], linked_tickets: [] }));
      }) as typeof fetch;

      render(
        <PowerSyncContext.Provider value={db}>
          <TicketDetail
            ticket={ticket}
            comments={[]}
            links={[]}
            currentUserId={currentUser.id}
            operators={[currentUser]}
            usersById={usersById}
          />
        </PowerSyncContext.Provider>,
      );

      fireEvent.click(screen.getByRole('tab', { name: /audit history/i }));

      // Before 200ms pending delay: no Skeleton or <progress> shown.
      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();
      expect(document.querySelector('progress')).toBeNull();
      act(() => {
        vi.advanceTimersByTime(199);
      });
      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();

      // At 200ms: accessible Skeleton status region appears (never <progress>).
      act(() => {
        vi.advanceTimersByTime(1);
      });
      const loadingRegion = screen.getByRole('status', { name: /loading audit history/i });
      expect(loadingRegion.getAttribute('aria-busy')).toBe('true');
      expect(document.querySelectorAll('[data-slot="skeleton"]').length).toBeGreaterThan(0);
      expect(document.querySelector('progress')).toBeNull();

      await act(async () => {
        resolveAudit(
          jsonResponse({
            items: [
              {
                id: '01950000-0000-7000-8000-000000000555',
                ticket_id: ticket.id,
                actor_id: currentUser.id,
                actor_display_name: currentUser.display_name,
                action: 'priority_changed',
                diffs: { priority: { before: 'medium', after: 'urgent' } },
                request_id: 'req-audit-1',
                created_at: '2026-12-05T08:15:00Z',
              },
            ],
          }),
        );
        await Promise.resolve();
      });

      expect(screen.getByText('priority_changed')).toBeTruthy();
      expect(screen.getByText('medium')).toBeTruthy();
      expect(screen.getByText('urgent')).toBeTruthy();
      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it('guards keyboard shortcuts for editable inputs and Radix overlays via isEditableKeyboardTarget and hasOpenModalOverlay', () => {
    expect(isEditableKeyboardTarget(null)).toBe(false);
    expect(isEditableKeyboardTarget(document.body)).toBe(false);
    expect(hasOpenModalOverlay()).toBe(false);

    const input = document.createElement('input');
    const textarea = document.createElement('textarea');
    const select = document.createElement('select');
    const editableDiv = document.createElement('div');
    editableDiv.contentEditable = 'true';
    Object.defineProperty(editableDiv, 'isContentEditable', { value: true });
    const plainButton = document.createElement('button');

    expect(isEditableKeyboardTarget(input)).toBe(true);
    expect(isEditableKeyboardTarget(textarea)).toBe(true);
    expect(isEditableKeyboardTarget(select)).toBe(true);
    expect(isEditableKeyboardTarget(editableDiv)).toBe(true);
    expect(isEditableKeyboardTarget(plainButton)).toBe(false);

    for (const role of ['dialog', 'alertdialog', 'listbox', 'menu'] as const) {
      const overlay = document.createElement('div');
      overlay.setAttribute('role', role);
      const childBtn = document.createElement('button');
      overlay.appendChild(childBtn);
      document.body.appendChild(overlay);
      try {
        expect(isEditableKeyboardTarget(childBtn)).toBe(true);
        expect(hasOpenModalOverlay()).toBe(role === 'dialog' || role === 'alertdialog');
      } finally {
        overlay.remove();
      }
    }

    for (const slot of ['dialog-content', 'select-content', 'dropdown-menu-content'] as const) {
      const slotEl = document.createElement('div');
      slotEl.setAttribute('data-slot', slot);
      const childBtn = document.createElement('button');
      slotEl.appendChild(childBtn);
      document.body.appendChild(slotEl);
      try {
        expect(isEditableKeyboardTarget(childBtn)).toBe(true);
      } finally {
        slotEl.remove();
      }
    }

    const nativeDialog = document.createElement('dialog');
    nativeDialog.setAttribute('open', '');
    const dialogBtn = document.createElement('button');
    nativeDialog.appendChild(dialogBtn);
    document.body.appendChild(nativeDialog);
    try {
      expect(isEditableKeyboardTarget(dialogBtn)).toBe(true);
      expect(hasOpenModalOverlay()).toBe(true);
    } finally {
      nativeDialog.remove();
    }
    expect(hasOpenModalOverlay()).toBe(false);
  });

  it('filters TicketList with Radix Select controls, resets back to All cleanly, and suppresses j/k while listbox is open', () => {
    const currentUser = makeOperator();
    const usersById = new Map([[currentUser.id, currentUser]]);
    const first = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000101',
      ticket_key: 'INC-1',
      title: 'First incident',
    });
    const second = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000102',
      ticket_key: 'INC-2',
      title: 'Second incident',
    });
    const onSelectTicket = vi.fn();
    const onFiltersChange = vi.fn();

    function StatefulTicketListHarness() {
      const [filters, setFilters] = useState<TicketListFilters>({});
      return (
        <TicketList
          tickets={[first, second]}
          selectedTicketId={first.id}
          onSelectTicket={onSelectTicket}
          filters={filters}
          onFiltersChange={(next) => {
            onFiltersChange(next);
            setFilters(next);
          }}
          operators={[currentUser]}
          usersById={usersById}
          hideTypeFilter={false}
        />
      );
    }

    render(<StatefulTicketListHarness />);

    selectRadixOption(/^type$/i, 'Incident');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ ticketType: 'incident' }),
    );

    selectRadixOption(/^type$/i, 'All types');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ ticketType: 'all' }),
    );

    selectRadixOption(/^status$/i, 'In Progress');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ status: 'in_progress' }),
    );

    selectRadixOption(/^status$/i, 'All statuses');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ status: 'all' }),
    );

    selectRadixOption(/^priority$/i, 'Urgent');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ priority: 'urgent' }),
    );

    selectRadixOption(/^priority$/i, 'All priorities');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ priority: 'all' }),
    );

    selectRadixOption(/^assignee$/i, 'Unassigned');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ assigneeId: 'unassigned' }),
    );

    selectRadixOption(/^assignee$/i, 'Anyone');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ assigneeId: 'all' }),
    );

    // Ensure SELECT_EMPTY_VALUE never leaks into any filter callback.
    for (const [callArg] of onFiltersChange.mock.calls) {
      expect(Object.values(callArg as Record<string, unknown>)).not.toContain('__empty__');
    }

    // While a Radix Select listbox is open, j must not change row selection even if dispatched on document.body.
    fireEvent.click(screen.getByRole('combobox', { name: /^status$/i }));
    expect(screen.getByRole('listbox')).toBeTruthy();
    fireEvent.keyDown(document.body, { key: 'j' });
    expect(onSelectTicket).not.toHaveBeenCalled();
    fireEvent.keyDown(screen.getByRole('listbox'), { key: 'Escape' });
  });

  it('renders dense TicketList rows with 40px wide estimate fallback, single ticket count, compact accessible filters, and coarse-pointer floor', () => {
    const currentUser = makeOperator();
    const usersById = new Map([[currentUser.id, currentUser]]);
    const first = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000101',
      ticket_key: 'INC-101',
      title: 'Primary checkout gateway latency alert',
    });
    const second = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000102',
      ticket_key: 'INC-102',
      title: 'Secondary replica lag warning',
    });

    const { rerender } = render(
      <TicketList
        tickets={[first, second]}
        selectedTicketId={first.id}
        onSelectTicket={vi.fn()}
        filters={{}}
        onFiltersChange={vi.fn()}
        operators={[currentUser]}
        usersById={usersById}
        hideTypeFilter={false}
        viewTitle="All Tickets"
      />,
    );

    // Ticket count appears once (no duplicate count between header and footer)
    expect(screen.getAllByText('2 tickets')).toHaveLength(1);
    expect(screen.getByText(/j \/ k navigate/i)).toBeTruthy();

    // All four filter comboboxes keep accessible names, use compact triggers, and preserve coarse-pointer specificity
    for (const label of [/^type$/i, /^status$/i, /^priority$/i, /^assignee$/i]) {
      const trigger = screen.getByRole('combobox', { name: label });
      expect(trigger.getAttribute('data-size')).toBe('compact');
      expect(trigger.className).toContain(
        'data-[size=compact]:[@media(pointer:coarse)]:h-[var(--control-height)]',
      );
    }

    // Virtualized <li> items omit fixed inline blockSize and space rows at 40px wide estimate in jsdom
    const listItems = screen.getAllByRole('listitem');
    expect(listItems).toHaveLength(2);
    expect(listItems[0].style.blockSize).toBe('');
    expect(listItems[1].style.blockSize).toBe('');
    expect(listItems[0].style.transform).toBe('translateY(0px)');
    expect(listItems[1].style.transform).toBe('translateY(40px)');

    // Row buttons enforce 40px desktop minimum at 56rem, uncapped Track 2 badges, and 44px coarse-pointer floor
    const rowButton = within(listItems[0]).getByRole('button');
    expect(rowButton.className).toContain('@min-[56rem]/ticket-list:min-h-10');
    expect(rowButton.className).toContain(
      '@min-[56rem]/ticket-list:grid-cols-[minmax(5rem,auto)_auto_minmax(0,1fr)_auto_auto]',
    );
    expect(rowButton.className).toContain('[@media(pointer:coarse)]:min-h-11');
    const typeBadgeWrapper = rowButton.querySelector('[data-ticket-type="incident"]')?.parentElement;
    expect(typeBadgeWrapper?.className).not.toContain('overflow-clip');
    expect(typeBadgeWrapper?.className).toContain('flex-wrap');
    expect(typeBadgeWrapper?.className).toContain('@min-[56rem]/ticket-list:flex-nowrap');

    // When viewTitle is omitted, count and shortcut legend still render once cleanly
    rerender(
      <TicketList
        tickets={[first, second]}
        selectedTicketId={first.id}
        onSelectTicket={vi.fn()}
        filters={{}}
        onFiltersChange={vi.fn()}
        operators={[currentUser]}
        usersById={usersById}
        hideTypeFilter={true}
      />,
    );
    expect(screen.getAllByText('2 tickets')).toHaveLength(1);
    expect(screen.getByText(/j \/ k navigate/i)).toBeTruthy();
    expect(screen.queryByRole('combobox', { name: /^type$/i })).toBeNull();
  });

  it('guards TicketList hidden-tab width=0 and re-measures mounted rows when crossing the 56rem breakpoint', () => {
    const originalResizeObserver = globalThis.ResizeObserver;
    const observers: Array<{
      callback: ResizeObserverCallback;
      elements: Element[];
    }> = [];

    class MockResizeObserver implements ResizeObserver {
      private record: { callback: ResizeObserverCallback; elements: Element[] };
      constructor(callback: ResizeObserverCallback) {
        this.record = { callback, elements: [] };
        observers.push(this.record);
      }
      observe(target: Element) {
        this.record.elements.push(target);
      }
      unobserve(target: Element) {
        this.record.elements = this.record.elements.filter((el) => el !== target);
      }
      disconnect() {
        this.record.elements = [];
      }
    }

    globalThis.ResizeObserver = MockResizeObserver;
    try {
      const currentUser = makeOperator();
      const usersById = new Map([[currentUser.id, currentUser]]);
      const first: TicketRecord = {
        ...makeIncidentTicket({
          id: '01950000-0000-7000-8000-000000000201',
          ticket_key: 'CHG-201',
          title: 'Database upgrade window',
        }),
        ticket_type: 'change_request',
        status: 'draft',
        details: {},
      };
      const second: TicketRecord = {
        ...makeIncidentTicket({
          id: '01950000-0000-7000-8000-000000000202',
          ticket_key: 'CHG-202',
          title: 'Firewall rule rotation',
        }),
        ticket_type: 'change_request',
        status: 'draft',
        details: {},
      };

      render(
        <TicketList
          tickets={[first, second]}
          selectedTicketId={first.id}
          onSelectTicket={vi.fn()}
          filters={{}}
          onFiltersChange={vi.fn()}
          operators={[currentUser]}
          usersById={usersById}
          viewTitle="Change Request"
        />,
      );

      const scrollEl = screen.getByRole('list').parentElement!;
      const scrollObserver = observers.find((o) => o.elements.includes(scrollEl));
      expect(scrollObserver).toBeTruthy();

      const fireResize = (width: number, height: number) => {
        Object.defineProperty(scrollEl, 'clientWidth', { configurable: true, value: width });
        Object.defineProperty(scrollEl, 'clientHeight', { configurable: true, value: height });
        act(() => {
          scrollObserver!.callback(
            [
              {
                target: scrollEl,
                borderBoxSize: [{ inlineSize: width, blockSize: height }],
                contentRect: { width, height } as DOMRectReadOnly,
              } as unknown as ResizeObserverEntry,
            ],
            {} as ResizeObserver,
          );
        });
      };

      // Hidden tab reports 0x0 (e.g. display:none): must preserve wide 40px spacing
      fireResize(0, 0);
      expect(screen.getAllByRole('listitem')[1].style.transform).toBe('translateY(40px)');

      // Narrow resize (< 56rem = 896px) with mounted row height 62px must re-measure mounted <li> nodes
      const firstItem = screen.getAllByRole('listitem')[0];
      const rectSpy = vi.spyOn(firstItem, 'getBoundingClientRect').mockReturnValue({
        x: 0,
        y: 0,
        top: 0,
        left: 0,
        bottom: 62,
        right: 480,
        width: 480,
        height: 62,
        toJSON: () => ({}),
      });
      fireResize(480, 640);
      expect(screen.getAllByRole('listitem')[1].style.transform).toBe('translateY(62px)');

      // Restore zero height and resize back to wide then narrow to verify 56px narrow fallback
      rectSpy.mockRestore();
      fireResize(960, 640);
      expect(screen.getAllByRole('listitem')[1].style.transform).toBe('translateY(40px)');
      fireResize(480, 640);
      expect(screen.getAllByRole('listitem')[1].style.transform).toBe('translateY(56px)');
    } finally {
      globalThis.ResizeObserver = originalResizeObserver;
    }
  });

  it('renders compact ArchiveSearchView filters, expanded 72dvh viewport, and 2-line archived result rows', async () => {
    const currentUser = makeOperator();
    const usersById = new Map([[currentUser.id, currentUser]]);
    const longTitle =
      'Extremely long historical incident title describing regional failover across multiple clusters';
    const archivedTicket = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000888',
      ticket_key: 'INC-888',
      title: longTitle,
      status: 'closed',
      priority: 'high',
      is_archived: true,
    });

    setAccessToken('ops-token');
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url.startsWith('/api/v1/tickets/search')) {
        return jsonResponse({
          items: [archivedTicket],
          total: 1,
          limit: 25,
          offset: 0,
        });
      }
      return jsonResponse({ error: 'not_found' }, 404);
    }) as typeof fetch;

    render(
      <ArchiveSearchView
        operators={[currentUser]}
        usersById={usersById}
        currentUserId={currentUser.id}
        onTicketReopened={vi.fn()}
      />,
    );

    // Filter triggers use compact sizing
    for (const label of [/^type$/i, /^status$/i, /^priority$/i, /^assignee$/i]) {
      const trigger = screen.getByRole('combobox', { name: label });
      expect(trigger.getAttribute('data-size')).toBe('compact');
    }

    const rowButton = await screen.findByRole('button', { name: /INC-888/i });
    expect(rowButton.className).toContain('py-1.5');
    expect(rowButton.className).toContain('[@media(pointer:coarse)]:min-h-11');

    // Compact 2-line row structure: Line 1 (key + truncated title + time), Line 2 (badges + status + archived)
    const lines = Array.from(rowButton.children) as HTMLElement[];
    expect(lines).toHaveLength(2);
    expect(within(lines[0]).getByText('INC-888')).toBeTruthy();
    const titleEl = within(lines[0]).getByText(longTitle);
    expect(titleEl.className).toContain('truncate');
    expect(titleEl.getAttribute('title')).toBe(longTitle);
    expect(lines[0].querySelector('time')).toBeTruthy();

    expect(lines[1].querySelector('[data-ticket-type="incident"]')).toBeTruthy();
    expect(lines[1].querySelector('[data-priority-tier="high"]')).toBeTruthy();
    expect(lines[1].querySelector('[data-status-slot="closed"]')).toBeTruthy();
    expect(within(lines[1]).getByText('Archived')).toBeTruthy();

    // Results scroll container expands to max-h-[72dvh]
    const scrollContainer = rowButton.closest('ul')!.parentElement!;
    expect(scrollContainer.className).toContain('max-h-[72dvh]');
  });
});
