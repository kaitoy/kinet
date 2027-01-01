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
import { emptyTicketList, jsonResponse, pageOf } from '@/test-utils/apiResponse';
import { selectRadixOption } from '@/test-utils/radix';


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
    avatar_style: 'emblem',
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
    avatar_style: 'emblem',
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
    assignee_group_id: null,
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
      assignee_group_id: null,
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
      if (url.startsWith(`/api/v1/tickets/${ticket.id}/audit-logs`)) {
        return jsonResponse(pageOf(auditLogs));
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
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
        expect.anything(),
        { allowVoidingApproval: true },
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

    // Audit History tab loads on demand and formats action & status labels
    fireEvent.click(screen.getByRole('tab', { name: /audit history/i }));
    const auditPanel = screen.getByRole('tabpanel', { name: /audit history/i });
    await waitFor(() => expect(auditPanel.querySelector('ol')).toBeTruthy());
    const timeline = auditPanel.querySelector('ol')!;
    expect(within(timeline).getByText('Status Changed')).toBeTruthy();
    expect(within(timeline).getByText('Triaged')).toBeTruthy();
    expect(within(timeline).getByText('In Progress')).toBeTruthy();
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

    const scrollViewport = screen.getByRole('table', { name: /active tickets/i }).parentElement!;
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
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      if (url.startsWith('/api/v1/tickets/search')) {
        expect(url).not.toContain('is_archived');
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
        });
      }
      if (url.startsWith(`/api/v1/tickets/${archivedTicket.id}/audit-logs`)) {
        return jsonResponse(pageOf([]));
      }
      if (url === `/api/v1/tickets/${archivedTicket.id}/external-ref`) {
        return jsonResponse({
          integration_name: 'prod alerts',
          source: 'grafana',
          fingerprint: 'c0ffee',
          occurrence_count: 3,
          last_fired_at: '2027-01-01T00:00:00Z',
        });
      }
      if (url === `/api/v1/tickets/${archivedTicket.id}/reopen`) {
        expect(init?.method).toBe('POST');
        return jsonResponse(reopenedTicket);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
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
    expect((await screen.findByRole('region', { name: 'Alert' })).textContent).toContain('c0ffee');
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
            code: 'conflict',
            message: 'Version mismatch',
            details: {
              conflicts: [{ field: 'priority', server_value: 'urgent', client_value: 'low' }],
            },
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
      assignee_group_id: null,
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
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return Promise.resolve(emptyList);
      if (url.startsWith('/api/v1/tickets/search')) {
        seenSearchUrls.push(url);
        if (url.includes('q=text%3Alike%3Afirst')) {
          slowSearchSignal = init?.signal;
          return new Promise<Response>((resolve) => {
            resolveSlowSearch = resolve;
          });
        }
        if (url.includes('q=text%3Alike%3Asecond')) {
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
          jsonResponse({ ticket: ticket2 }),
        );
      }
      return Promise.resolve(jsonResponse({ code: 'not_found', message: 'Not found' }, 404));
    }) as typeof fetch;

    render(
      <ArchiveSearchView
        operators={[currentUser]}
        usersById={usersById}
        onTicketReopened={vi.fn()}
      />,
    );

    await screen.findByRole('button', { name: /INC-100/i });

    // 1. Edit draft keyword WITHOUT submitting Search Archive, then click Next -> pagination must use submittedFilters (no q=unsubmitted).
    fireEvent.change(screen.getByLabelText(/keyword/i), { target: { value: 'unsubmitted' } });
    fireEvent.click(screen.getByRole('button', { name: /^next$/i }));

    await waitFor(() => {
      expect(seenSearchUrls.some((u) => u.includes('offset=25'))).toBe(true);
    });
    const paginatedUrl = seenSearchUrls.find((u) => u.includes('offset=25'))!;
    expect(paginatedUrl).not.toContain('q=unsubmitted');

    // Test out-of-order search abort/staleness.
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
    resolveSlowDetail(jsonResponse({ ticket: ticket1 }));
    await waitFor(() => {
      expect(screen.getByRole('heading', { name: /Fresh second result/i })).toBeTruthy();
      expect(screen.queryByRole('heading', { name: /Stale first result/i })).toBeNull();
    });
  });

  it('pages the comments, files, links and watchers of an archived ticket', async () => {
    const currentUser = makeOperator();
    const archivedTicket = makeIncidentTicket({
      id: 'arch-1',
      ticket_key: 'INC-700',
      title: 'Busy archived ticket',
      status: 'closed',
      is_archived: true,
    });
    const at = '2026-01-01T00:00:00Z';
    const count = 30;
    const numbers = Array.from({ length: count }, (_, i) => i + 1);
    const file = (id: string, commentId: string | null) => ({
      id,
      ticket_id: 'arch-1',
      comment_id: commentId,
      uploaded_by: currentUser.id,
      visibility: 'internal',
      filename: `${id}.txt`,
      content_type: 'text/plain',
      size_bytes: 1,
      sha256: 'x',
      is_archived: true,
      created_at: at,
    });
    const lists: Record<string, unknown[]> = {
      comments: [...numbers].reverse().map((n) => ({
        id: `c${n}`,
        ticket_id: 'arch-1',
        author_id: currentUser.id,
        author_display_name: 'Ops',
        visibility: 'internal',
        body: `Note ${n}`,
        is_archived: true,
        created_at: at,
        updated_at: at,
      })),
      attachments: numbers.map((n) => file(`ticket-file-${n}`, null)),
      links: numbers.map((n) => ({
        id: `l${n}`,
        source_ticket_id: 'arch-1',
        target_ticket_id: `peer${n}`,
        link_type: 'related_to',
        created_by: currentUser.id,
        is_archived: true,
        created_at: at,
        direction: 'outgoing',
        peer_ticket_id: `peer${n}`,
        peer_ticket_key: `PRB-${n}`,
        peer_title: `Peer ${n}`,
        peer_ticket_type: 'problem',
        peer_status: 'closed',
      })),
      watchers: numbers.map((n) => ({
        id: `w${n}`,
        ticket_id: 'arch-1',
        user_id: null,
        email: `w${n}@example.com`,
        role: 'participant',
        created_at: at,
      })),
    };
    setAccessToken('ops-token');
    const commentFileQueries: string[] = [];
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = new URL(String(input), 'http://localhost');
      if (url.pathname === '/api/v1/tickets/search') {
        return jsonResponse(pageOf([archivedTicket]));
      }
      if (url.pathname === '/api/v1/tickets/arch-1') {
        return jsonResponse({ ticket: archivedTicket });
      }
      const q = url.searchParams.get('q');
      if (q?.startsWith('comment_id:in:')) {
        commentFileQueries.push(q);
        const ids = q.slice('comment_id:in:'.length).split(',');
        return jsonResponse(
          pageOf(['c30', 'c1'].filter((id) => ids.includes(id)).map((id) => file(`on-${id}`, id))),
        );
      }
      const name = url.pathname.split('/').at(-1)!;
      if (name === 'attachments') {
        expect(q).toBe('on_comment:eq:false');
      }
      const offset = Number(url.searchParams.get('offset'));
      return jsonResponse(pageOf(lists[name].slice(offset, offset + 25), count, offset));
    }) as typeof fetch;

    render(
      <ArchiveSearchView
        operators={[currentUser]}
        usersById={new Map([[currentUser.id, currentUser]])}
        onTicketReopened={vi.fn()}
      />,
    );
    fireEvent.click(await screen.findByRole('button', { name: /INC-700/i }));

    expect(await screen.findByRole('heading', { name: 'Comments (30)' })).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Linked Tickets (30)' })).toBeTruthy();
    const newest = screen.getByText('Note 30').closest('li')!;
    expect(within(newest).getByText('on-c30.txt')).toBeTruthy();
    expect(screen.queryByText('Note 5')).toBeNull();

    for (const [button, before, after] of [
      ['Show older comments', 'Note 6', 'Note 1'],
      ['Show more attachments', 'ticket-file-25.txt', 'ticket-file-30.txt'],
      ['Show more links', 'PRB-25', 'PRB-30'],
      ['Show more watchers', /w25@example.com/, /w30@example.com/],
    ] as const) {
      expect(screen.getByText(before)).toBeTruthy();
      expect(screen.queryByText(after)).toBeNull();
      fireEvent.click(screen.getByRole('button', { name: button }));
      expect(await screen.findByText(after)).toBeTruthy();
      expect(screen.queryByRole('button', { name: button })).toBeNull();
    }
    const oldest = screen.getByText('Note 1').closest('li')!;
    expect(within(oldest).getByText('on-c1.txt')).toBeTruthy();
    expect(commentFileQueries).toHaveLength(2);

    // Clicking the ticket on screen again reloads its lists, not just the ticket.
    lists.comments = [{ ...(lists.comments[0] as object), id: 'c31', body: 'Note 31' }];
    lists.attachments = [file('new-file', null)];
    lists.links = [{ ...(lists.links[0] as object), id: 'l31', peer_ticket_key: 'PRB-31' }];
    lists.watchers = [{ ...(lists.watchers[0] as object), id: 'w31', email: 'w31@example.com' }];
    fireEvent.click(screen.getAllByRole('button', { name: /INC-700/i })[0]);
    expect(await screen.findByText('Note 31')).toBeTruthy();
    expect(await screen.findByText('new-file.txt')).toBeTruthy();
    expect(await screen.findByText('PRB-31')).toBeTruthy();
    expect(await screen.findByText(/w31@example.com/)).toBeTruthy();
    expect(screen.queryByText('Note 30')).toBeNull();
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
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      seenRequests.push(`${init?.method ?? 'GET'} ${url}`);
      if (url.startsWith('/api/v1/tickets/search')) {
        return jsonResponse({ items: [archivedTicket], total: 1, limit: 25, offset: 0 });
      }
      if (url === `/api/v1/tickets/${encodedId}`) {
        return jsonResponse({ ticket: archivedTicket });
      }
      if (url.startsWith(`/api/v1/tickets/${encodedId}/audit-logs`)) {
        return jsonResponse(pageOf([]));
      }
      if (url === `/api/v1/tickets/${encodedId}/reopen` && init?.method === 'POST') {
        return jsonResponse(reopenedTicket);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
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
    expect(
      seenRequests.some((entry) =>
        entry.startsWith(`GET /api/v1/tickets/${encodedId}/audit-logs?`),
      ),
    ).toBe(true);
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
      expect(requestedUrls[0]).toBe('/api/v1/tickets/search?limit=25&offset=0');

      // Select keyword, column header filters, sort, and uncheck Include archived
      fireEvent.change(screen.getByLabelText(/keyword/i), { target: { value: 'gateway' } });
      const archivedCheckbox = screen.getByRole('checkbox', { name: /include archived/i });
      expect(archivedCheckbox.getAttribute('aria-checked')).toBe('true');
      fireEvent.click(archivedCheckbox);
      expect(archivedCheckbox.getAttribute('aria-checked')).toBe('false');

      fireEvent.click(screen.getByTestId('data-table-header-ticket_type'));
      selectRadixOption('Filter Type', 'Incident');
      fireEvent.keyDown(window, { key: 'Escape' });

      fireEvent.click(screen.getByTestId('data-table-header-status'));
      selectRadixOption('Filter Status', 'In Progress');
      fireEvent.keyDown(window, { key: 'Escape' });

      fireEvent.click(screen.getByTestId('data-table-header-priority'));
      selectRadixOption('Filter Priority', 'Urgent');
      fireEvent.keyDown(window, { key: 'Escape' });

      fireEvent.click(screen.getByTestId('data-table-header-assignee'));
      selectRadixOption('Filter Assignee', 'Ops Alice');
      fireEvent.keyDown(window, { key: 'Escape' });

      await act(async () => {
        await Promise.resolve();
      });

      expect(requestedUrls.at(-1)).toBe(
        `/api/v1/tickets/search?q=text%3Alike%3Agateway&q=ticket_type%3Aeq%3Aincident&q=status%3Aeq%3Ain_progress&q=priority%3Aeq%3Aurgent&q=assignee_id%3Aeq%3A${encodeURIComponent(currentUser.id)}&q=is_archived%3Aeq%3Afalse&limit=25&offset=0`,
      );

      // Reset each column header Select back to empty sentinel -> zero __empty__ leaked
      fireEvent.click(screen.getByTestId('data-table-header-ticket_type'));
      selectRadixOption('Filter Type', 'All types');
      fireEvent.keyDown(window, { key: 'Escape' });

      fireEvent.click(screen.getByTestId('data-table-header-status'));
      selectRadixOption('Filter Status', 'All statuses');
      fireEvent.keyDown(window, { key: 'Escape' });

      fireEvent.click(screen.getByTestId('data-table-header-priority'));
      selectRadixOption('Filter Priority', 'All priorities');
      fireEvent.keyDown(window, { key: 'Escape' });

      fireEvent.click(screen.getByTestId('data-table-header-assignee'));
      selectRadixOption('Filter Assignee', 'Anyone');
      fireEvent.keyDown(window, { key: 'Escape' });

      await act(async () => {
        await Promise.resolve();
      });

      expect(requestedUrls.at(-1)).toBe(
        '/api/v1/tickets/search?q=text%3Alike%3Agateway&q=is_archived%3Aeq%3Afalse&limit=25&offset=0',
      );

      // Reset button restores INITIAL_FILTERS and fetches default query
      fireEvent.click(screen.getByRole('button', { name: /^reset$/i }));
      await act(async () => {
        await Promise.resolve();
      });
      expect(requestedUrls.at(-1)).toBe('/api/v1/tickets/search?limit=25&offset=0');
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
    const onNavigate = vi.fn();

    render(
      <TicketSidebar
        selectedView="problem"
        activeView="tickets"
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
        onNavigate={onNavigate}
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
    expect(onNavigate).toHaveBeenCalledWith('archive');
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

  it('renders TicketSidebar Users navigation under Administration only when showAdminNav is set', () => {
    const onSelectView = vi.fn();
    const onNavigate = vi.fn();

    const { rerender } = render(
      <TicketSidebar
        selectedView="problem"
        activeView="users"
        showAdminNav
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
        onNavigate={onNavigate}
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
    expect(onNavigate).toHaveBeenCalledWith('users');

    rerender(
      <TicketSidebar
        selectedView="problem"
        activeView="tickets"
        showAdminNav={false}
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
        onNavigate={onNavigate}
      />,
    );

    expect(within(nav).queryByRole('heading', { name: /administration/i })).toBeNull();
    expect(within(nav).queryByRole('button', { name: /users/i })).toBeNull();

    rerender(
      <TicketSidebar
        selectedView="problem"
        activeView="tickets"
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
        onNavigate={onNavigate}
      />,
    );

    expect(within(nav).queryByRole('heading', { name: /administration/i })).toBeNull();
    expect(within(nav).queryByRole('button', { name: /users/i })).toBeNull();
  });

  it('renders TicketSidebar Delivery Queue navigation only for admins and marks it active', () => {
    const onNavigate = vi.fn();
    const counts = {
      incident: 2,
      change_request: 0,
      inquiry: 1,
      problem: 2,
      release: 0,
      request: 0,
    };

    const { rerender } = render(
      <TicketSidebar
        selectedView="incident"
        activeView="deliveryQueue"
        showAdminNav
        totalCount={5}
        countsByType={counts}
        onSelectView={vi.fn()}
        onNavigate={onNavigate}
      />,
    );

    const nav = screen.getByRole('navigation', { name: /ticket types/i });
    const queueBtn = within(nav).getByRole('button', {
      name: /EML.*Delivery Queue/i,
    });
    expect(queueBtn.getAttribute('aria-current')).toBe('page');
    expect(
      within(nav).getByRole('button', { name: /INC-.*Incident/i }).getAttribute('aria-current'),
    ).toBeNull();

    fireEvent.click(queueBtn);
    expect(onNavigate).toHaveBeenCalledWith('deliveryQueue');

    rerender(
      <TicketSidebar
        selectedView="incident"
        activeView="tickets"
        showAdminNav={false}
        totalCount={5}
        countsByType={counts}
        onSelectView={vi.fn()}
        onNavigate={onNavigate}
      />,
    );

    expect(within(nav).queryByRole('button', { name: /Delivery Queue/i })).toBeNull();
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
        if (url.startsWith(`/api/v1/tickets/${ticket.id}/audit-logs`)) {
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
          jsonResponse(pageOf([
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
          ])),
        );
        await Promise.resolve();
      });

      const auditPanel = screen.getByRole('tabpanel', { name: /audit history/i });
      expect(within(auditPanel).getByText('Priority Changed')).toBeTruthy();
      expect(within(auditPanel).getByText('Medium')).toBeTruthy();
      expect(within(auditPanel).getByText('Urgent')).toBeTruthy();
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

  it('filters and sorts TicketList via column header menus, resets back to All cleanly, and suppresses j/k while header menu is open', () => {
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

    const pickColumnOption = (colId: string, filterLabel: string, optionLabel: string) => {
      fireEvent.click(screen.getByTestId(`data-table-header-${colId}`));
      selectRadixOption(filterLabel, optionLabel);
      fireEvent.keyDown(window, { key: 'Escape' });
    };

    pickColumnOption('ticket_type', 'Filter Type', 'Incident');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ ticketType: 'incident' }),
    );

    pickColumnOption('ticket_type', 'Filter Type', 'All types');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ ticketType: 'all' }),
    );

    pickColumnOption('status', 'Filter Status', 'In Progress');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ status: 'in_progress' }),
    );

    pickColumnOption('status', 'Filter Status', 'All statuses');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ status: 'all' }),
    );

    pickColumnOption('priority', 'Filter Priority', 'Urgent');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ priority: 'urgent' }),
    );

    pickColumnOption('priority', 'Filter Priority', 'All priorities');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ priority: 'all' }),
    );

    pickColumnOption('assignee', 'Filter Assignee', 'Unassigned');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ assigneeId: 'unassigned' }),
    );

    pickColumnOption('assignee', 'Filter Assignee', 'Anyone');
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ assigneeId: 'all' }),
    );

    // Sort ascending via column header menu
    fireEvent.click(screen.getByTestId('data-table-header-priority'));
    fireEvent.click(screen.getByRole('button', { name: 'Sort ascending' }));
    expect(onFiltersChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ sort: { field: 'priority', direction: 'asc' } }),
    );

    // Ensure SELECT_EMPTY_VALUE never leaks into any filter callback.
    for (const [callArg] of onFiltersChange.mock.calls) {
      expect(Object.values(callArg as Record<string, unknown>)).not.toContain('__empty__');
    }

    // While a column header menu dialog is open, j must not change row selection even if dispatched on document.body.
    fireEvent.click(screen.getByTestId('data-table-header-status'));
    expect(screen.getByRole('dialog', { name: 'Status column menu' })).toBeTruthy();
    fireEvent.keyDown(document.body, { key: 'j' });
    expect(onSelectTicket).not.toHaveBeenCalled();
    fireEvent.keyDown(window, { key: 'Escape' });
  });

  it('renders TicketList as a dense virtualized DataTable with column headers, single ticket count, ColumnPicker, and coarse-pointer floor', () => {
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
    expect(screen.getByRole('button', { name: 'Columns' })).toBeTruthy();

    // Column headers render interactive TableHeaderMenu triggers
    const table = screen.getByRole('table', { name: 'All Tickets tickets' });
    const columnHeaders = within(table).getAllByRole('columnheader');
    expect(columnHeaders.map((h) => h.textContent?.trim())).toEqual([
      'Key',
      'Type',
      'Title',
      'Priority',
      'Status',
      'Assignee',
      'Updated',
    ]);

    // Virtualized <tr> rows enforce 40px desktop / 44px coarse-pointer cell heights and selected rail
    const rows = screen.getAllByTestId('data-table-row');
    expect(rows).toHaveLength(2);
    expect(rows[0].getAttribute('data-state')).toBe('selected');
    expect(rows[1].getAttribute('data-state')).toBeNull();
    const firstCell = rows[0].querySelector('td')!;
    expect(firstCell.className).toContain('h-10');
    expect(firstCell.className).toContain('[@media(pointer:coarse)]:h-11');
    expect(firstCell.className).toContain('border-s-primary!');

    // When hideTypeFilter is true and scoped to a single type, redundant Type column is omitted
    rerender(
      <TicketList
        tickets={[first, second]}
        selectedTicketId={first.id}
        onSelectTicket={vi.fn()}
        filters={{ ticketType: 'incident' }}
        onFiltersChange={vi.fn()}
        operators={[currentUser]}
        usersById={usersById}
        hideTypeFilter={true}
      />,
    );
    expect(screen.getAllByText('2 tickets')).toHaveLength(1);
    expect(screen.queryByTestId('data-table-header-ticket_type')).toBeNull();
  });

  it('renders TicketList with optional built-in and custom detail columns toggled via ColumnPicker', () => {
    const currentUser = makeOperator();
    const usersById = new Map([[currentUser.id, currentUser]]);
    const first = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000201',
      ticket_key: 'INC-201',
      title: 'Database upgrade window',
      details: {
        severity: 'sev1',
        affected_service: 'payments-db',
      },
    });

    window.localStorage.clear();
    render(
      <TicketList
        tickets={[first]}
        selectedTicketId={first.id}
        onSelectTicket={vi.fn()}
        filters={{ ticketType: 'incident' }}
        onFiltersChange={vi.fn()}
        operators={[currentUser]}
        usersById={usersById}
        hideTypeFilter={true}
        viewTitle="Incident"
      />,
    );

    expect(screen.queryByText('payments-db')).toBeNull();

    // Open ColumnPicker and enable Requester + Affected Service
    fireEvent.click(screen.getByRole('button', { name: 'Columns' }));
    const picker = screen.getByRole('dialog', { name: 'Column visibility' });
    fireEvent.click(within(picker).getByLabelText('Requester'));
    fireEvent.click(within(picker).getByLabelText('Affected Service'));
    fireEvent.keyDown(window, { key: 'Escape' });

    expect(screen.getByText('Bob Requester')).toBeTruthy();
    expect(screen.getByText('payments-db')).toBeTruthy();
    expect(screen.getByTestId('data-table-header-detail:affected_service')).toBeTruthy();
    window.localStorage.clear();
  });

  it('renders stacked ArchiveSearchView DataTable with sortable/filterable headers, ColumnPicker, and archived badge', async () => {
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
      return jsonResponse({ code: 'not_found' }, 404);
    }) as typeof fetch;

    render(
      <ArchiveSearchView
        operators={[currentUser]}
        usersById={usersById}
        currentUserId={currentUser.id}
        onTicketReopened={vi.fn()}
      />,
    );

    expect(screen.getByRole('button', { name: 'Columns' })).toBeTruthy();
    expect(screen.getByTestId('data-table-header-ticket_key')).toBeTruthy();
    expect(screen.getByTestId('data-table-header-ticket_type')).toBeTruthy();
    expect(screen.getByTestId('data-table-header-priority')).toBeTruthy();
    expect(screen.getByTestId('data-table-header-status')).toBeTruthy();
    expect(screen.getByTestId('data-table-header-assignee')).toBeTruthy();

    const keyButton = await screen.findByRole('button', { name: /INC-888/i });
    const row = keyButton.closest('tr')!;
    expect(within(row).getByText(longTitle).className).toContain('truncate');
    expect(row.querySelector('[data-ticket-type="incident"]')).toBeTruthy();
    expect(row.querySelector('[data-priority-tier="high"]')).toBeTruthy();
    expect(row.querySelector('[data-status-slot="closed"]')).toBeTruthy();
    expect(within(row).getByText('Archived')).toBeTruthy();
    expect(row.querySelector('time')).toBeTruthy();

    // Results scroll container is bounded at max-h-[48dvh] above TicketDetail preview
    const scrollContainer = screen.getByRole('table', { name: 'Archive search results' }).parentElement!;
    expect(scrollContainer.className).toContain('max-h-[48dvh]');
  });

  it('supports Audit History filtering, sort order, incremental Load more pagination, Refresh, and batch user/ticket ID resolution with fallback', async () => {
    const { db } = makeMockDb();
    const currentUser = makeOperator();
    const usersById = new Map([[currentUser.id, currentUser]]);
    const ticket = makeIncidentTicket();
    const resolvedUserId = '01950000-0000-7000-8000-000000000077';
    const unresolvedUserId = '01950000-0000-7000-8000-000000000088';
    const archivedPeerId = '01950000-0000-7000-8000-000000000777';

    const page1Entries: TicketAuditLogRecord[] = Array.from({ length: 20 }, (_, idx): TicketAuditLogRecord => {
      const diffs: TicketAuditLogRecord['diffs'] =
        idx === 0
          ? {
              target_ticket_id: { before: null, after: archivedPeerId },
              link_type: { before: null, after: 'caused_by' },
            }
          : idx === 1
            ? {
                assignee_id: { before: unresolvedUserId, after: resolvedUserId },
                'details.severity': { before: 'sev2', after: 'sev1' },
              }
            : { title: { before: `Old ${idx}`, after: `New ${idx}` } };
      return {
        id: `01950000-0000-7000-8000-000000001${String(idx).padStart(3, '0')}`,
        ticket_id: ticket.id,
        actor_id: currentUser.id,
        actor_display_name: currentUser.display_name,
        action: idx === 0 ? 'link_added' : 'updated',
        diffs,
        request_id: `req-${idx}`,
        created_at: `2026-12-05T08:${String(59 - idx).padStart(2, '0')}:00Z`,
      };
    });

    const page2Entries: TicketAuditLogRecord[] = [
      {
        id: '01950000-0000-7000-8000-000000002001',
        ticket_id: ticket.id,
        actor_id: currentUser.id,
        actor_display_name: currentUser.display_name,
        action: 'created',
        diffs: { status: { before: null, after: 'new' } },
        request_id: 'req-create',
        created_at: '2026-12-05T07:00:00Z',
      },
    ];

    const seenUrls: string[] = [];
    setAccessToken('ops-token');
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      seenUrls.push(`${init?.method ?? 'GET'} ${url}`);

      if (url.startsWith(`/api/v1/tickets/${ticket.id}/audit-logs`)) {
        const parsed = new URL(url, 'http://localhost');
        const offset = Number(parsed.searchParams.get('offset') ?? '0');
        const qFilters = parsed.searchParams.getAll('q');
        const fieldFilters = parsed.searchParams.getAll('field');
        const items =
          qFilters.includes('action:eq:created') || fieldFilters.includes('details.severity')
            ? page2Entries
            : offset === 0
              ? page1Entries
              : page2Entries;
        // Page 1 is full; only `total` tells that a second page exists.
        return jsonResponse(pageOf(items, items === page1Entries ? 21 : items.length, offset));
      }
      if (url === '/api/v1/users/resolve-names' && init?.method === 'POST') {
        return jsonResponse([{ id: resolvedUserId, display_name: 'Former Ops' }]);
      }
      if (url === '/api/v1/tickets/resolve-names' && init?.method === 'POST') {
        return jsonResponse([{ id: archivedPeerId, ticket_key: 'PRB-404', title: 'Archived DB deadlock' }]);
      }
      return jsonResponse({ enabled: false, priority: null, detail_fields: [], linked_tickets: [] });
    }) as typeof fetch;

    const onSelectTicket = vi.fn();
    render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticket}
          comments={[]}
          links={[]}
          currentUserId={currentUser.id}
          operators={[currentUser]}
          usersById={usersById}
          onSelectTicket={onSelectTicket}
        />
      </PowerSyncContext.Provider>,
    );

    fireEvent.click(screen.getByRole('tab', { name: /audit history/i }));
    const auditPanel = screen.getByRole('tabpanel', { name: /audit history/i });

    // Batch resolution displays user name, clickable ticket key, schema field label, and raw UUID fallback
    expect(await within(auditPanel).findByText('Former Ops')).toBeTruthy();
    // Omitted/unresolved user IDs must not trigger a second redundant resolve-names POST
    expect(seenUrls.filter((u) => u === 'POST /api/v1/users/resolve-names')).toHaveLength(1);
    const timeline = auditPanel.querySelector('ol')!;
    expect(within(timeline).getByText(unresolvedUserId)).toBeTruthy();
    const peerBtn = await within(timeline).findByRole('button', {
      name: /PRB-404 — Archived DB deadlock/i,
    });
    fireEvent.click(peerBtn);
    expect(onSelectTicket).toHaveBeenCalledWith(archivedPeerId);
    expect(within(timeline).getByText('Severity')).toBeTruthy();
    expect(within(timeline).getByText('Link Added')).toBeTruthy();

    // Load more button appears because page 1 returned 20 entries; clicking loads offset=20 and hides Load more
    const loadMoreBtn = within(auditPanel).getByRole('button', { name: /load more/i });
    fireEvent.click(loadMoreBtn);
    expect(await within(timeline).findByText('Created')).toBeTruthy();
    expect(within(auditPanel).queryByRole('button', { name: /load more/i })).toBeNull();
    expect(
      seenUrls.some((u) => u.includes('/audit-logs?limit=20&offset=20')),
    ).toBe(true);

    // Filter by Action and Order sends q=action:eq:created and s=created_at
    selectRadixOption(/^action$/i, 'Created');
    await waitFor(() => {
      expect(
        seenUrls.some((u) => u.includes('q=action%3Aeq%3Acreated')),
      ).toBe(true);
    });

    selectRadixOption(/^order$/i, 'Oldest first');
    await waitFor(() => {
      expect(seenUrls.some((u) => u.includes('s=created_at'))).toBe(true);
    });

    // Field filter input submits field=details.severity
    const fieldInput = within(auditPanel).getByLabelText(/^field$/i);
    fireEvent.change(fieldInput, { target: { value: 'details.severity' } });
    fireEvent.submit(fieldInput.closest('form')!);
    await waitFor(() => {
      expect(seenUrls.some((u) => u.includes('field=details.severity'))).toBe(true);
    });

    // Refresh refetches active query
    const countBeforeRefresh = seenUrls.filter((u) => u.includes('/audit-logs')).length;
    fireEvent.click(within(auditPanel).getByRole('button', { name: /refresh/i }));
    await waitFor(() => {
      expect(seenUrls.filter((u) => u.includes('/audit-logs')).length).toBeGreaterThan(
        countBeforeRefresh,
      );
    });
  });

  it('inspects resolved Audit History inside ArchiveSearchView read-only preview', async () => {
    const currentUser = makeOperator();
    const usersById = new Map([[currentUser.id, currentUser]]);
    const archivedTicket = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000901',
      ticket_key: 'INC-901',
      title: 'Legacy outage record',
      status: 'closed',
      is_archived: true,
    });
    const archivedPeerId = '01950000-0000-7000-8000-000000000902';

    setAccessToken('ops-token');
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      if (url.startsWith('/api/v1/tickets/search')) {
        return jsonResponse({ items: [archivedTicket], total: 1, limit: 25, offset: 0 });
      }
      if (url === `/api/v1/tickets/${archivedTicket.id}`) {
        return jsonResponse({ ticket: archivedTicket });
      }
      if (url.startsWith(`/api/v1/tickets/${archivedTicket.id}/audit-logs`)) {
        return jsonResponse(pageOf([
          {
            id: '01950000-0000-7000-8000-000000009999',
            ticket_id: archivedTicket.id,
            actor_id: currentUser.id,
            actor_display_name: currentUser.display_name,
            action: 'link_added',
            diffs: {
              target_ticket_id: { before: null, after: archivedPeerId },
            },
            request_id: 'req-arch-hist',
            created_at: '2026-08-01T12:00:00Z',
          },
        ]));
      }
      if (url === '/api/v1/tickets/resolve-names' && init?.method === 'POST') {
        return jsonResponse([{ id: archivedPeerId, ticket_key: 'CHG-12', title: 'Firewall upgrade' }]);
      }
      return jsonResponse({ code: 'not_found' }, 404);
    }) as typeof fetch;

    render(
      <ArchiveSearchView
        operators={[currentUser]}
        usersById={usersById}
        currentUserId={currentUser.id}
        onTicketReopened={vi.fn()}
      />,
    );

    fireEvent.click(await screen.findByRole('button', { name: /INC-901/i }));
    await screen.findByRole('heading', { name: /Legacy outage record/i });

    fireEvent.click(screen.getByRole('tab', { name: /audit history/i }));
    const auditPanel = screen.getByRole('tabpanel', { name: /audit history/i });
    await waitFor(() => expect(auditPanel.querySelector('ol')).toBeTruthy());
    const timeline = auditPanel.querySelector('ol')!;
    expect(within(timeline).getByText('Link Added')).toBeTruthy();
    expect(await within(timeline).findByText('CHG-12 — Firewall upgrade')).toBeTruthy();
  });

  it('resets filters cleanly on ticket switch without double fetch, ignores stale aborted responses, and advances nextOffset despite overlapping rows', async () => {
    const { db } = makeMockDb();
    const currentUser = makeOperator();
    const usersById = new Map([[currentUser.id, currentUser]]);
    const ticketA = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000a01',
      ticket_key: 'INC-A1',
      title: 'First ticket',
    });
    const ticketB = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000b02',
      ticket_key: 'INC-B2',
      title: 'Second ticket',
    });

    const page1 = Array.from({ length: 20 }, (_, i): TicketAuditLogRecord => ({
      id: `01950000-0000-7000-8000-000000010${String(i).padStart(3, '0')}`,
      ticket_id: ticketA.id,
      actor_id: currentUser.id,
      actor_display_name: currentUser.display_name,
      action: 'updated',
      diffs: { title: { before: `A${i}`, after: `B${i}` } },
      request_id: null,
      created_at: `2026-12-05T09:${String(59 - i).padStart(2, '0')}:00Z`,
    }));
    // Page 2 has 3 overlapping rows with Page 1 (simulating 3 newly inserted rows between page clicks)
    const page2 = [
      ...page1.slice(17, 20),
      ...Array.from({ length: 17 }, (_, i): TicketAuditLogRecord => ({
        id: `01950000-0000-7000-8000-000000020${String(i).padStart(3, '0')}`,
        ticket_id: ticketA.id,
        actor_id: currentUser.id,
        actor_display_name: currentUser.display_name,
        action: 'updated',
        diffs: { title: { before: `P2-${i}`, after: `P2N-${i}` } },
        request_id: null,
        created_at: `2026-12-05T08:${String(59 - i).padStart(2, '0')}:00Z`,
      })),
    ];

    let resolveSlowCreated!: (res: Response) => void;
    const seenUrls: string[] = [];
    setAccessToken('ops-token');
    globalThis.fetch = vi.fn((input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      seenUrls.push(url);
      if (url.includes(`/api/v1/tickets/${ticketA.id}/audit-logs`)) {
        const parsed = new URL(url, 'http://localhost');
        const offset = Number(parsed.searchParams.get('offset') ?? '0');
        const q = parsed.searchParams.getAll('q');
        if (q.includes('action:eq:created')) {
          return new Promise<Response>((resolve) => {
            resolveSlowCreated = resolve;
          });
        }
        if (q.includes('action:eq:reopened')) {
          return Promise.resolve(
            jsonResponse(pageOf([
              {
                id: '01950000-0000-7000-8000-000000099999',
                ticket_id: ticketA.id,
                actor_id: currentUser.id,
                actor_display_name: currentUser.display_name,
                action: 'reopened',
                diffs: { status: { before: 'closed', after: 'in_progress' } },
                request_id: null,
                created_at: '2026-12-05T10:00:00Z',
              },
            ])),
          );
        }
        const data = offset === 0 ? page1 : offset === 20 ? page2 : [];
        return Promise.resolve(
          jsonResponse(pageOf(data, 41, offset)),
        );
      }
      if (url.includes(`/api/v1/tickets/${ticketB.id}/audit-logs`)) {
        return Promise.resolve(
          jsonResponse(pageOf([])),
        );
      }
      return Promise.resolve(jsonResponse({ enabled: false, priority: null, detail_fields: [], linked_tickets: [] }));
    }) as typeof fetch;

    const { rerender } = render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticketA}
          comments={[]}
          links={[]}
          currentUserId={currentUser.id}
          operators={[currentUser]}
          usersById={usersById}
        />
      </PowerSyncContext.Provider>,
    );

    fireEvent.click(screen.getByRole('tab', { name: /audit history/i }));
    const auditPanel = screen.getByRole('tabpanel', { name: /audit history/i });
    await waitFor(() => expect(auditPanel.querySelectorAll('ol > li')).toHaveLength(20));

    // Load page 2 (3 overlapping rows -> 37 unique entries), then Load more again must request offset=40 (not 37)
    fireEvent.click(within(auditPanel).getByRole('button', { name: /load more/i }));
    await waitFor(() => expect(auditPanel.querySelectorAll('ol > li')).toHaveLength(37));
    fireEvent.click(within(auditPanel).getByRole('button', { name: /load more/i }));
    await waitFor(() =>
      expect(seenUrls).toContain(`/api/v1/tickets/${ticketA.id}/audit-logs?limit=20&offset=40`),
    );

    // Rapid filter switch: start slow 'Created' fetch, then immediately switch to 'Reopened'
    selectRadixOption(/^action$/i, 'Created');
    await waitFor(() => expect(typeof resolveSlowCreated).toBe('function'));
    selectRadixOption(/^action$/i, 'Reopened');
    await waitFor(() => {
      const tl = auditPanel.querySelector('ol');
      expect(tl && within(tl).queryByText('Reopened')).toBeTruthy();
    });

    // Late resolution of stale 'Created' fetch must be ignored
    await act(async () => {
      resolveSlowCreated(
        jsonResponse([
          {
            id: '01950000-0000-7000-8000-000000088888',
            ticket_id: ticketA.id,
            actor_id: currentUser.id,
            actor_display_name: currentUser.display_name,
            action: 'created',
            diffs: { title: { before: null, after: 'Stale entry' } },
            request_id: null,
            created_at: '2026-12-05T06:00:00Z',
          },
        ]),
      );
      await Promise.resolve();
    });
    const timelineAfterStale = auditPanel.querySelector('ol')!;
    expect(within(timelineAfterStale).getByText('Reopened')).toBeTruthy();
    expect(within(timelineAfterStale).queryByText('Stale entry')).toBeNull();

    // Switching to Ticket B while on Audit History tab must fire exactly ONE clean fetch (no stale action filter)
    rerender(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticketB}
          comments={[]}
          links={[]}
          currentUserId={currentUser.id}
          operators={[currentUser]}
          usersById={usersById}
        />
      </PowerSyncContext.Provider>,
    );
    await screen.findByText(/no audit entries recorded/i);
    const ticketBRequests = seenUrls.filter((u) => u.includes(`/api/v1/tickets/${ticketB.id}/audit-logs`));
    expect(ticketBRequests).toEqual([`/api/v1/tickets/${ticketB.id}/audit-logs?limit=20&offset=0`]);
  });

  it('renders user seed avatars on assigned tickets, external requesters (normalized consistently), and comments while omitting empty slots (Review Focus #5)', () => {
    const critterOps = makeOperator({ avatar_style: 'critter' });
    const usersById = new Map([[critterOps.id, critterOps]]);

    const assignedExternalTicket = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000501',
      ticket_key: 'INC-501',
      assignee_id: critterOps.id,
      requester_id: null,
      requester_email: '  Partner@Vendor.IO ',
      requester_name: null,
    });
    const unassignedEmptyTicket = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000502',
      ticket_key: 'INC-502',
      assignee_id: null,
      requester_id: null,
      requester_email: null,
      requester_name: null,
    });

    const listView = render(
      <TicketList
        tickets={[assignedExternalTicket, unassignedEmptyTicket]}
        operators={[critterOps]}
        usersById={usersById}
        filters={{}}
        onFiltersChange={vi.fn()}
        selectedTicketId={null}
        onSelectTicket={vi.fn()}
        onOpenTicket={vi.fn()}
      />,
    );

    // Enable optional Requester column via ColumnPicker so both Assignee and Requester cells render
    fireEvent.click(screen.getByRole('button', { name: /columns/i }));
    fireEvent.click(screen.getByRole('checkbox', { name: /requester/i }));
    fireEvent.keyDown(window, { key: 'Escape' });

    const assignedRow = screen.getByText('INC-501').closest('tr')!;
    const unassignedRow = screen.getByText('INC-502').closest('tr')!;

    // Assigned operator gets an 18px critter avatar inside a full-width truncating flex wrapper; Unassigned row gets zero avatar SVGs
    const assigneeAvatar = assignedRow.querySelector('svg[data-avatar-variant="critter"][width="18"]');
    expect(assigneeAvatar).not.toBeNull();
    expect(assigneeAvatar?.parentElement?.className).toContain('flex');
    expect(assigneeAvatar?.parentElement?.className).toContain('w-full');
    expect(assigneeAvatar?.parentElement?.className).toContain('min-w-0');
    expect(unassignedRow.querySelectorAll('svg[data-avatar-variant]')).toHaveLength(0);

    // External requester avatar palette & path in table inside a full-width truncating flex wrapper
    const requesterTableAvatar = assignedRow.querySelector('svg[data-avatar-variant="emblem"][width="18"]');
    expect(requesterTableAvatar).not.toBeNull();
    expect(requesterTableAvatar?.parentElement?.className).toContain('flex');
    expect(requesterTableAvatar?.parentElement?.className).toContain('w-full');
    expect(requesterTableAvatar?.parentElement?.className).toContain('min-w-0');
    const tablePalette = requesterTableAvatar?.getAttribute('data-avatar-palette');
    const tableMarkup = requesterTableAvatar?.innerHTML;
    listView.unmount();

    // TicketDetail renders identical external requester avatar + 24px critter comment avatar
    const { db } = makeMockDb();
    const publicComment: TicketCommentRecord = {
      id: '01950000-0000-7000-8000-000000000601',
      ticket_id: assignedExternalTicket.id,
      author_id: critterOps.id,
      author_display_name: critterOps.display_name,
      visibility: 'public',
      body: 'Investigating external partner report.',
      is_archived: false,
      created_at: '2026-12-05T08:10:00Z',
      updated_at: '2026-12-05T08:10:00Z',
    };
    const internalComment: TicketCommentRecord = {
      id: '01950000-0000-7000-8000-000000000602',
      ticket_id: assignedExternalTicket.id,
      author_id: critterOps.id,
      author_display_name: critterOps.display_name,
      visibility: 'internal',
      body: 'Internal escalation note.',
      is_archived: false,
      created_at: '2026-12-05T08:15:00Z',
      updated_at: '2026-12-05T08:15:00Z',
    };

    render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={assignedExternalTicket}
          comments={[publicComment, internalComment]}
          links={[]}
          currentUserId={critterOps.id}
          operators={[critterOps]}
          usersById={usersById}
        />
      </PowerSyncContext.Provider>,
    );

    const requesterTerm = screen.getByText('Requester');
    const requesterDd = requesterTerm.parentElement!.querySelector('dd')!;
    const detailRequesterAvatar = requesterDd.querySelector('svg[data-avatar-variant="emblem"][width="18"]');
    expect(detailRequesterAvatar).not.toBeNull();
    expect(detailRequesterAvatar?.getAttribute('data-avatar-palette')).toBe(tablePalette);
    expect(detailRequesterAvatar?.innerHTML).toBe(tableMarkup);

    const commentAvatars = document.querySelectorAll('li[data-visibility] svg[data-avatar-variant="critter"][width="24"]');
    expect(commentAvatars).toHaveLength(2);
  });
});
