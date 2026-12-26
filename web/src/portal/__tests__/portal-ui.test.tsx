import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { SELECT_EMPTY_VALUE } from '@/lib/utils';
import { AuthProvider } from '../../auth/AuthContext';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import { DEFAULT_TICKET_SCHEMA } from '../../shared/ticketSchema';
import type { TicketCommentRecord, TicketRecord, TicketSchemaBundle } from '../../shared/types';
import PortalApp from '../PortalApp';
import { PortalCreateTicket } from '../PortalCreateTicket';
import { PortalTicketDetail } from '../PortalTicketDetail';
import { PortalTicketList } from '../PortalTicketList';
import { emptyTicketList, jsonResponse, pageOf } from '@/test-utils/apiResponse';
import { selectRadixOption } from '@/test-utils/radix';


/** Signed-in requester who owns the fixture tickets. */
const REQUESTER_ID = '01950000-0000-7000-8000-000000000020';

function makeInquiryTicket(overrides: Partial<TicketRecord<'inquiry'>> = {}): TicketRecord<'inquiry'> {
  return {
    id: '01950000-0000-7000-8000-000000000201',
    ticket_key: 'INQ-12',
    ticket_type: 'inquiry',
    title: 'VPN certificate renewal steps',
    description: 'How do I renew my client VPN certificate before expiry?',
    status: 'new',
    priority: 'medium',
    requester_id: '01950000-0000-7000-8000-000000000020',
    requester_email: 'alice@kinet.local',
    requester_name: 'Alice Requester',
    assignee_id: null,
    assignee_group_id: null,
    details: {
      category: 'vpn',
      channel: 'portal',
    },
    version: 1,
    is_archived: false,
    created_at: '2026-12-05T08:00:00Z',
    updated_at: '2026-12-05T08:00:00Z',
    closed_at: null,
    ...overrides,
  };
}

function makeRequestTicket(overrides: Partial<TicketRecord<'request'>> = {}): TicketRecord<'request'> {
  return {
    id: '01950000-0000-7000-8000-000000000202',
    ticket_key: 'REQ-8',
    ticket_type: 'request',
    title: 'Grant staging GitHub repo access',
    description: 'Need write access for Q4 release prep.',
    status: 'in_progress',
    priority: 'high',
    requester_id: '01950000-0000-7000-8000-000000000020',
    requester_email: 'alice@kinet.local',
    requester_name: 'Alice Requester',
    assignee_id: '01950000-0000-7000-8000-000000000010',
    assignee_group_id: null,
    details: {
      request_category: 'access',
      target_system: 'github',
      requested_due_at: '2026-12-10',
    },
    version: 2,
    is_archived: false,
    created_at: '2026-12-05T07:00:00Z',
    updated_at: '2026-12-05T09:15:00Z',
    closed_at: null,
    ...overrides,
  };
}

function makeComment(overrides: Partial<TicketCommentRecord> = {}): TicketCommentRecord {
  return {
    id: '01950000-0000-7000-8000-000000000301',
    ticket_id: '01950000-0000-7000-8000-000000000201',
    author_id: '01950000-0000-7000-8000-000000000010',
    author_display_name: 'Ops Support',
    author_avatar_style: 'critter',
    visibility: 'public',
    body: 'Could you share which OS version you are running?',
    is_archived: false,
    created_at: '2026-12-05T08:30:00Z',
    updated_at: '2026-12-05T08:30:00Z',
    ...overrides,
  };
}

describe('Requester Portal UI', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    clearAuthSession();
    setAccessToken('portal-test-token');
    delete document.documentElement.dataset.workspace;
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    delete document.documentElement.dataset.workspace;
    globalThis.fetch = originalFetch;
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('restricts creation to inquiry and request only', async () => {
    const onCreated = vi.fn();
    const onCancel = vi.fn();

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/portal/tickets' && init?.method === 'POST') {
        const body = JSON.parse(String(init.body));
        expect(body).toEqual({
          ticket_type: 'request',
          title: 'Provision Okta SSO app',
          description: 'Need SSO enabled for internal analytics.',
          priority: 'high',
          details: {
            request_category: 'access',
            target_system: 'okta',
            requested_due_at: '2026-12-15',
          },
        });
        return jsonResponse(
          makeRequestTicket({
            id: '01950000-0000-7000-8000-000000000299',
            ticket_key: 'REQ-99',
            title: body.title,
            description: body.description,
            priority: body.priority,
            status: 'new',
            details: body.details,
          }),
          201,
        );
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    render(<PortalCreateTicket onCreated={onCreated} onCancel={onCancel} />);

    const typeTrigger = screen.getByRole('combobox', { name: /ticket type/i });
    fireEvent.click(typeTrigger);
    const typeListbox = screen.getByRole('listbox');
    const optionLabels = within(typeListbox)
      .getAllByRole('option')
      .map((opt) => opt.textContent?.trim());
    expect(optionLabels).toEqual(['Inquiry', 'Request']);
    expect(optionLabels).not.toContain('Incident');
    expect(optionLabels).not.toContain('Change Request');
    expect(optionLabels).not.toContain('Problem');
    expect(optionLabels).not.toContain('Release');

    // Inquiry mode shows category field; select Request from the open listbox.
    fireEvent.click(within(typeListbox).getByRole('option', { name: 'Request' }));
    expect(screen.getByLabelText(/request category/i)).toBeTruthy();
    expect(screen.getByLabelText(/target system/i)).toBeTruthy();
    const dueInput = screen.getByLabelText(/requested due at/i);

    fireEvent.change(screen.getByLabelText(/title/i), {
      target: { value: 'Provision Okta SSO app' },
    });
    fireEvent.change(screen.getByLabelText(/description/i), {
      target: { value: 'Need SSO enabled for internal analytics.' },
    });
    selectRadixOption(/priority/i, 'High');
    fireEvent.change(screen.getByLabelText(/request category/i), {
      target: { value: 'access' },
    });
    fireEvent.change(screen.getByLabelText(/target system/i), { target: { value: 'okta' } });
    fireEvent.change(dueInput, { target: { value: 'next-tuesday' } });

    fireEvent.click(screen.getByRole('button', { name: /submit ticket/i }));
    expect(await screen.findByRole('alert')).toBeTruthy();
    expect(fetchMock).not.toHaveBeenCalled();

    fireEvent.change(dueInput, { target: { value: '2026-12-15' } });
    fireEvent.click(screen.getByRole('button', { name: /submit ticket/i }));

    await waitFor(() => {
      expect(onCreated).toHaveBeenCalledTimes(1);
    });
    expect(onCreated.mock.calls[0][0].ticket_key).toBe('REQ-99');
  });

  it('shows Cancel button only when status is new and invokes cancel endpoint', async () => {
    const newTicket = makeInquiryTicket({ status: 'new' });
    const inProgressTicket = makeRequestTicket({ status: 'in_progress' });

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      if (url === `/api/v1/portal/tickets/${newTicket.id}` && (!init?.method || init.method === 'GET')) {
        return jsonResponse({ ticket: newTicket });
      }
      if (url === `/api/v1/portal/tickets/${newTicket.id}/cancel` && init?.method === 'POST') {
        return jsonResponse({
          ...newTicket,
          status: 'cancelled',
          version: 2,
          closed_at: '2026-12-05T10:00:00Z',
          updated_at: '2026-12-05T10:00:00Z',
        });
      }
      if (
        url === `/api/v1/portal/tickets/${inProgressTicket.id}` &&
        (!init?.method || init.method === 'GET')
      ) {
        return jsonResponse({ ticket: inProgressTicket });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    const onTicketUpdated = vi.fn();
    const { rerender } = render(
      <PortalTicketDetail currentUserId={REQUESTER_ID}
        ticketId={inProgressTicket.id}
        onBack={vi.fn()}
        onTicketUpdated={onTicketUpdated}
      />,
    );

    await screen.findByRole('heading', { name: inProgressTicket.title });
    expect(screen.queryByRole('button', { name: /cancel ticket/i })).toBeNull();

    rerender(
      <PortalTicketDetail currentUserId={REQUESTER_ID}
        ticketId={newTicket.id}
        onBack={vi.fn()}
        onTicketUpdated={onTicketUpdated}
      />,
    );

    await screen.findByRole('heading', { name: newTicket.title });
    const cancelBtn = screen.getByRole('button', { name: /cancel ticket/i });
    expect(cancelBtn).toBeTruthy();

    fireEvent.click(cancelBtn);

    await waitFor(() => {
      expect(
        fetchMock.mock.calls.some(
          ([url, init]) =>
            url === `/api/v1/portal/tickets/${newTicket.id}/cancel` && init?.method === 'POST',
        ),
      ).toBe(true);
    });

    await waitFor(() => {
      expect(screen.queryByRole('button', { name: /cancel ticket/i })).toBeNull();
    });
    expect(screen.getByText(/^cancelled$/i)).toBeTruthy();
    expect(onTicketUpdated).toHaveBeenCalledWith(
      expect.objectContaining({ id: newTicket.id, status: 'cancelled' }),
    );
  });

  it('submits public reply and reflects auto-resumed status from waiting_on_requester to in_progress', async () => {
    const waitingTicket = makeInquiryTicket({ status: 'waiting_on_requester' });
    const initialComment = makeComment({ ticket_id: waitingTicket.id });

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url.startsWith(`/api/v1/portal/tickets/${waitingTicket.id}/comments?`)) {
        return jsonResponse(pageOf([initialComment]));
      }
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      if (
        url === `/api/v1/portal/tickets/${waitingTicket.id}` &&
        (!init?.method || init.method === 'GET')
      ) {
        return jsonResponse({ ticket: waitingTicket });
      }
      if (url === `/api/v1/portal/tickets/${waitingTicket.id}/comments` && init?.method === 'POST') {
        const body = JSON.parse(String(init.body));
        expect(body).toEqual({ body: 'I am running macOS 15.2.' });
        return jsonResponse(
          {
            comment: {
              id: '01950000-0000-7000-8000-000000000302',
              ticket_id: waitingTicket.id,
              author_id: '01950000-0000-7000-8000-000000000020',
              author_display_name: 'Alice Requester',
              visibility: 'public',
              body: body.body,
              is_archived: false,
              created_at: '2026-12-05T10:15:00Z',
              updated_at: '2026-12-05T10:15:00Z',
            },
            ticket_status: 'in_progress',
          },
          201,
        );
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    const onTicketUpdated = vi.fn();
    render(
      <PortalTicketDetail currentUserId={REQUESTER_ID}
        ticketId={waitingTicket.id}
        onBack={vi.fn()}
        onTicketUpdated={onTicketUpdated}
      />,
    );

    await screen.findByRole('heading', { name: waitingTicket.title });
    expect(screen.getByText(/waiting on requester/i)).toBeTruthy();
    expect(screen.getByText(initialComment.body)).toBeTruthy();
    const authorHeader = screen.getByText('Ops Support').parentElement;
    expect(authorHeader?.querySelector('svg[data-avatar-variant="critter"]')).not.toBeNull();

    const replyBox = screen.getByLabelText(/reply/i) as HTMLTextAreaElement;
    fireEvent.change(replyBox, { target: { value: 'I am running macOS 15.2.' } });
    fireEvent.click(screen.getByRole('button', { name: /send reply/i }));

    expect(await screen.findByText('I am running macOS 15.2.')).toBeTruthy();
    expect(screen.getByText(/^in progress$/i)).toBeTruthy();
    expect(screen.getByRole('status').textContent).toMatch(/in progress/i);
    expect(replyBox.value).toBe('');
    expect(onTicketUpdated).toHaveBeenCalledWith(
      expect.objectContaining({ id: waitingTicket.id, status: 'in_progress' }),
    );
  });

  it('renders ticket list items with status, key, title, type badge, priority, and updated date', () => {
    const tickets = [makeInquiryTicket(), makeRequestTicket()];
    const onSelectTicket = vi.fn();
    const onNewTicket = vi.fn();

    render(
      <PortalTicketList currentUserId={REQUESTER_ID}
        page={pageOf(tickets)}
        onOffsetChange={vi.fn()}
        loading={false}
        error={null}
        onSelectTicket={onSelectTicket}
        onNewTicket={onNewTicket}
      />,
    );

    const list = screen.getByRole('list');
    const items = within(list).getAllByRole('listitem');
    expect(items).toHaveLength(2);

    expect(within(items[0]).getByText('INQ-12')).toBeTruthy();
    expect(within(items[0]).getByText('VPN certificate renewal steps')).toBeTruthy();
    expect(within(items[0]).getByText('Inquiry')).toBeTruthy();
    expect(within(items[0]).getByText('New')).toBeTruthy();
    expect(within(items[0]).getByText('Medium')).toBeTruthy();

    expect(within(items[1]).getByText('REQ-8')).toBeTruthy();
    expect(within(items[1]).getByText('Grant staging GitHub repo access')).toBeTruthy();
    expect(within(items[1]).getByText('Request')).toBeTruthy();
    expect(within(items[1]).getByText('In Progress')).toBeTruthy();
    expect(within(items[1]).getByText('High')).toBeTruthy();

    fireEvent.click(within(items[1]).getByRole('button'));
    expect(onSelectTicket).toHaveBeenCalledWith(tickets[1].id);

    fireEvent.click(screen.getByRole('button', { name: /new request \/ inquiry/i }));
    expect(onNewTicket).toHaveBeenCalledTimes(1);
  });

  it('navigates across list, create, and detail flows inside PortalApp', async () => {
    const existing = makeInquiryTicket();
    const created = makeRequestTicket({
      id: '01950000-0000-7000-8000-000000000255',
      ticket_key: 'REQ-55',
      title: 'Laptop replacement',
      status: 'new',
    });

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({
          access_token: 'portal-test-token',
          token_type: 'Bearer',
          expires_in: 900,
          user: {
            id: '01950000-0000-7000-8000-000000000020',
            display_name: 'Alice Requester',
            email: 'alice@kinet.local',
            role: 'requester',
            avatar_style: 'emblem',
          },
        });
      }
      if (url.startsWith('/api/v1/portal/tickets?')) {
        return jsonResponse(pageOf([existing]));
      }
      if (url === '/api/v1/portal/tickets' && init?.method === 'POST') {
        return jsonResponse(created, 201);
      }
      if (url === `/api/v1/portal/tickets/${created.id}`) {
        return jsonResponse({ ticket: created });
      }
      if (url.startsWith('/api/v1/notifications')) {
        return jsonResponse({ items: [], total: 0, unread_count: 0, limit: 50, offset: 0 });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/portal']}>
        <AuthProvider>
          <Routes>
            <Route path="/portal/*" element={<PortalApp />} />
          </Routes>
        </AuthProvider>
      </MemoryRouter>,
    );

    expect(await screen.findByText('INQ-12')).toBeTruthy();
    expect(document.documentElement.dataset.workspace).toBe('portal');
    const profileBtn = screen.getByTestId('user-menu-button');
    expect(profileBtn.querySelector('svg[data-avatar-variant="emblem"]')).not.toBeNull();

    fireEvent.click(screen.getByRole('button', { name: /new request \/ inquiry/i }));
    await screen.findByRole('combobox', { name: /ticket type/i });
    selectRadixOption(/ticket type/i, 'Request');
    fireEvent.change(screen.getByLabelText(/title/i), { target: { value: 'Laptop replacement' } });
    fireEvent.click(screen.getByRole('button', { name: /submit ticket/i }));

    expect(await screen.findByRole('heading', { name: 'Laptop replacement' })).toBeTruthy();
    expect(screen.getByRole('button', { name: /cancel ticket/i })).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: /back to my tickets/i }));
    expect(await screen.findByText('INQ-12')).toBeTruthy();
  });

  describe('paging', () => {
    /** Serves `total()` tickets page by page, delaying pages through `hold`, and renders the portal. */
    function renderPaged(total: () => number, hold?: (offset: number) => Promise<void> | undefined) {
      const offsets: number[] = [];
      globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
        const url = new URL(String(input), 'http://localhost');
        const emptyList = emptyTicketList(String(url));
        if (emptyList) return emptyList;
        if (url.pathname === '/api/v1/auth/refresh') {
          return jsonResponse({
            access_token: 'portal-test-token',
            token_type: 'Bearer',
            expires_in: 900,
            user: {
              id: REQUESTER_ID,
              display_name: 'Alice Requester',
              email: 'alice@kinet.local',
              role: 'requester',
              avatar_style: 'emblem',
            },
          });
        }
        if (url.pathname === '/api/v1/portal/tickets') {
          const offset = Number(url.searchParams.get('offset'));
          expect(url.searchParams.get('limit')).toBe('25');
          offsets.push(offset);
          const items = Array.from({ length: Math.max(0, Math.min(25, total() - offset)) }, (_, i) =>
            makeInquiryTicket({ id: `t${offset + i + 1}`, ticket_key: `INQ-${offset + i + 1}` }),
          );
          const response = jsonResponse(pageOf(items, total(), offset));
          await hold?.(offset);
          return response;
        }
        if (url.pathname === '/api/v1/portal/tickets/t26') {
          const ticket = makeInquiryTicket({ id: 't26', ticket_key: 'INQ-26' });
          return jsonResponse({ ticket });
        }
        return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
      }) as typeof fetch;
      render(
        <MemoryRouter initialEntries={['/portal']}>
          <AuthProvider>
            <Routes>
              <Route path="/portal/*" element={<PortalApp />} />
            </Routes>
          </AuthProvider>
        </MemoryRouter>,
      );
      return offsets;
    }

    it('pages through tickets and keeps the page after returning from one', async () => {
      const offsets = renderPaged(() => 30);
      expect(await screen.findByText('Showing 1–25 of 30')).toBeTruthy();
      expect(screen.getByText('30 tickets')).toBeTruthy();

      fireEvent.click(screen.getByRole('button', { name: 'Next' }));
      expect(await screen.findByText('Showing 26–30 of 30')).toBeTruthy();
      // The list starts above the pager, so the reader is taken back to its heading.
      expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'My Tickets' }));

      fireEvent.click(screen.getByText('INQ-26'));
      await screen.findByLabelText('Email address');
      fireEvent.click(await screen.findByRole('button', { name: /back to my tickets/i }));
      expect(await screen.findByText('Showing 26–30 of 30')).toBeTruthy();
      await waitFor(() => expect(offsets).toEqual([0, 25, 25]));
    });

    it('steps back when the page no longer exists', async () => {
      let total = 26;
      const offsets = renderPaged(() => total);
      const next = await screen.findByRole('button', { name: 'Next' });
      total = 25;
      fireEvent.click(next);
      expect(await screen.findByText('Showing 1–25 of 25')).toBeTruthy();
      expect(offsets).toEqual([0, 25, 0]);
    });

    it('ignores a stale page', async () => {
      let releaseFirst!: () => void;
      let calls = 0;
      renderPaged(
        () => 30,
        (offset) =>
          // Hold the reload of page 1 that opening the list again starts.
          offset === 0 && ++calls === 2
            ? new Promise<void>((resolve) => {
                releaseFirst = resolve;
              })
            : undefined,
      );
      const next = await screen.findByRole('button', { name: 'Next' });
      fireEvent.click(next);
      await screen.findByText('Showing 26–30 of 30');
      fireEvent.click(screen.getByRole('button', { name: 'Previous' }));
      await waitFor(() => expect(calls).toBe(2));
      // Leaving and returning asks for page 1 again; the held response arrives last.
      fireEvent.click(screen.getByText('INQ-26'));
      await screen.findByLabelText('Email address');
      fireEvent.click(await screen.findByRole('button', { name: /back to my tickets/i }));
      expect(await screen.findByText('Showing 1–25 of 30')).toBeTruthy();
      fireEvent.click(screen.getByRole('button', { name: 'Next' }));
      await screen.findByText('Showing 26–30 of 30');
      await act(async () => releaseFirst());
      expect(screen.getByText('Showing 26–30 of 30')).toBeTruthy();
    });
  });

  it('resets reply and cancel disabled state when switching ticketId while a reply is in flight', async () => {
    const ticketOne = makeInquiryTicket({
      id: '01950000-0000-7000-8000-000000000211',
      ticket_key: 'INQ-101',
      title: 'First ticket with pending reply',
      status: 'in_progress',
    });
    const ticketTwo = makeRequestTicket({
      id: '01950000-0000-7000-8000-000000000212',
      ticket_key: 'REQ-102',
      title: 'Second ticket ready for actions',
      status: 'new',
    });

    let replySignal: AbortSignal | null | undefined;
    let resolveInFlightReply!: (res: Response) => void;
    const inFlightReplyDeferred = new Promise<Response>((resolve) => {
      resolveInFlightReply = resolve;
    });

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      if (url === `/api/v1/portal/tickets/${ticketOne.id}` && (!init?.method || init.method === 'GET')) {
        return jsonResponse({ ticket: ticketOne });
      }
      if (url === `/api/v1/portal/tickets/${ticketOne.id}/comments` && init?.method === 'POST') {
        replySignal = init.signal;
        return inFlightReplyDeferred;
      }
      if (url === `/api/v1/portal/tickets/${ticketTwo.id}` && (!init?.method || init.method === 'GET')) {
        return jsonResponse({ ticket: ticketTwo });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    const { rerender } = render(
      <PortalTicketDetail currentUserId={REQUESTER_ID} ticketId={ticketOne.id} onBack={vi.fn()} />,
    );

    await screen.findByRole('heading', { name: ticketOne.title });
    fireEvent.change(screen.getByLabelText(/^reply$/i), {
      target: { value: 'Sending before switching tickets' },
    });
    fireEvent.click(screen.getByRole('button', { name: /send reply/i }));

    await waitFor(() => {
      expect(
        fetchMock.mock.calls.some(
          ([url, init]) =>
            url === `/api/v1/portal/tickets/${ticketOne.id}/comments` && init?.method === 'POST',
        ),
      ).toBe(true);
    });
    expect((screen.getByRole('button', { name: /sending/i }) as HTMLButtonElement).disabled).toBe(
      true,
    );

    // Switch ticketId while the reply request is still in flight.
    rerender(<PortalTicketDetail currentUserId={REQUESTER_ID} ticketId={ticketTwo.id} onBack={vi.fn()} />);

    await screen.findByRole('heading', { name: ticketTwo.title });
    expect(replySignal?.aborted).toBe(true);

    const cancelButton = screen.getByRole('button', { name: /cancel ticket/i }) as HTMLButtonElement;
    const replyTextarea = screen.getByLabelText(/^reply$/i) as HTMLTextAreaElement;
    const sendReplyButton = screen.getByRole('button', { name: /send reply/i }) as HTMLButtonElement;

    expect(cancelButton.disabled).toBe(false);
    expect(replyTextarea.disabled).toBe(false);
    expect(sendReplyButton.disabled).toBe(false);
    expect(replyTextarea.value).toBe('');

    // Even if the aborted response later settles, the newly selected ticket stays enabled.
    resolveInFlightReply(jsonResponse({ code: 'aborted', message: 'Aborted' }, 499));
    await Promise.resolve();
    expect(cancelButton.disabled).toBe(false);
    expect(sendReplyButton.disabled).toBe(false);
  });

  it('encodes ticketId route parameters with encodeURIComponent across detail, participants, reply, and cancel requests', async () => {
    const specialId = 'ticket/with?special#chars';
    const encodedId = encodeURIComponent(specialId);
    const specialTicket = makeInquiryTicket({
      id: specialId,
      ticket_key: 'INQ-777',
      title: 'Encoded ID test',
      status: 'new',
    });

    const requestedUrls: string[] = [];
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      requestedUrls.push(`${init?.method ?? 'GET'} ${url}`);
      if (url === `/api/v1/portal/tickets/${encodedId}`) {
        return jsonResponse({ ticket: specialTicket });
      }
      if (url === `/api/v1/portal/tickets/${encodedId}/comments` && init?.method === 'POST') {
        return jsonResponse(
          {
            comment: makeComment({ ticket_id: specialId, body: 'Encoded reply' }),
            ticket_status: 'new',
          },
          201,
        );
      }
      if (url === `/api/v1/portal/tickets/${encodedId}/cancel` && init?.method === 'POST') {
        return jsonResponse({ ...specialTicket, status: 'cancelled' });
      }
      if (url === `/api/v1/portal/tickets/${encodedId}/participants?limit=1000&offset=0`) {
        return jsonResponse({ items: [] });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    render(<PortalTicketDetail currentUserId={REQUESTER_ID} ticketId={specialId} onBack={vi.fn()} />);

    await screen.findByRole('heading', { name: specialTicket.title });
    fireEvent.change(screen.getByLabelText(/^reply$/i), { target: { value: 'Encoded reply' } });
    fireEvent.click(screen.getByRole('button', { name: /send reply/i }));
    await screen.findByText('Encoded reply');

    fireEvent.click(screen.getByRole('button', { name: /cancel ticket/i }));
    await waitFor(() => {
      expect(requestedUrls).toContain(`POST /api/v1/portal/tickets/${encodedId}/cancel`);
    });

    expect(requestedUrls).toEqual([
      `GET /api/v1/portal/tickets/${encodedId}`,
      `GET /api/v1/portal/tickets/${encodedId}/participants?limit=1000&offset=0`,
      `POST /api/v1/portal/tickets/${encodedId}/comments`,
      `POST /api/v1/portal/tickets/${encodedId}/cancel`,
    ]);
  });

  it('fetches /api/v1/portal/schema and dynamically renders custom priorities, statuses, and requester-visible fields across Portal views', async () => {
    const customPortalSchema: TicketSchemaBundle = {
      fields: [
        ...DEFAULT_TICKET_SCHEMA.fields.map((field) => {
          if (field.storage_kind === 'priority') {
            return {
              ...field,
              default_value: 'vip',
              options: [
                {
                  id: 'opt-vip',
                  field_definition_id: field.id,
                  option_key: 'vip',
                  label: 'VIP Priority',
                  description: null,
                  display_order: 0,
                  is_active: true,
                  is_closed: false,
                  is_initial: false,
                  is_reopen_target: false,
                },
                ...field.options.map((o, i) => ({ ...o, display_order: i + 1 })),
              ],
            };
          }
          if (field.storage_kind === 'status' && field.scope === 'inquiry') {
            return {
              ...field,
              options: [
                {
                  id: 'st-intake',
                  field_definition_id: field.id,
                  option_key: 'intake',
                  label: 'Intake Queue',
                  description: null,
                  display_order: 0,
                  is_active: true,
                  is_closed: false,
                  is_initial: true,
                  is_reopen_target: false,
                },
                {
                  id: 'st-retired-closed',
                  field_definition_id: field.id,
                  option_key: 'legacy_closed',
                  label: 'Legacy Closed',
                  description: null,
                  display_order: 1,
                  is_active: false,
                  is_closed: true,
                  is_initial: false,
                  is_reopen_target: false,
                },
                ...field.options.map((o, i) => ({
                  ...o,
                  is_initial: false,
                  display_order: i + 2,
                })),
              ],
            };
          }
          return field;
        }),
        {
          id: 'fld-dept',
          field_key: 'department',
          label: 'Department',
          scope: 'inquiry',
          field_kind: 'text',
          storage_kind: 'detail',
          is_system: false,
          is_required: true,
          default_value: null,
          placeholder: 'e.g. Finance',
          display_order: 10,
          requester_visible: true,
          is_active: true,
          options: [],
        },
        {
          id: 'fld-urgent-flag',
          field_key: 'needs_callback',
          label: 'Needs Callback',
          scope: 'global',
          field_kind: 'boolean',
          storage_kind: 'detail',
          is_system: false,
          is_required: false,
          default_value: null,
          placeholder: null,
          display_order: 1,
          requester_visible: true,
          is_active: true,
          options: [],
        },
        {
          id: 'fld-hidden-internal',
          field_key: 'internal_triage',
          label: 'Internal Triage',
          scope: 'inquiry',
          field_kind: 'text',
          storage_kind: 'detail',
          is_system: false,
          is_required: true,
          default_value: null,
          placeholder: null,
          display_order: 11,
          requester_visible: false,
          is_active: true,
          options: [],
        },
      ],
    };

    const onCreated = vi.fn();
    let submittedPayload: Record<string, unknown> | null = null;
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      if (url === '/api/v1/portal/tickets' && init?.method === 'POST') {
        submittedPayload = JSON.parse(String(init.body)) as Record<string, unknown>;
        return jsonResponse(
          makeInquiryTicket({
            status: 'intake',
            priority: 'vip',
            details: { department: 'Finance' },
          }),
          201,
        );
      }
      if (url === '/api/v1/portal/tickets/01950000-0000-7000-8000-000000000201') {
        return jsonResponse({
          ticket: makeInquiryTicket({
            status: 'legacy_closed',
            priority: 'vip',
            details: { department: 'Finance', internal_triage: 'secret' },
          }),
        });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    const { unmount } = render(
      <PortalCreateTicket schema={customPortalSchema} onCreated={onCreated} onCancel={vi.fn()} />,
    );

    // Operator-only hidden field must not render
    expect(screen.queryByLabelText(/internal triage/i)).toBeNull();
    expect(screen.getByRole('combobox', { name: /^priority$/i }).textContent).toContain(
      'VIP Priority',
    );

    fireEvent.change(screen.getByLabelText(/^title(\s*\*)?$/i), { target: { value: 'Dynamic inquiry' } });
    // Missing required Department blocks submit
    fireEvent.click(screen.getByRole('button', { name: /submit ticket/i }));
    expect(screen.getByRole('alert').textContent).toMatch(/department/i);

    fireEvent.change(screen.getByLabelText(/department/i), { target: { value: 'Finance' } });
    fireEvent.click(screen.getByRole('button', { name: /submit ticket/i }));

    await waitFor(() => expect(onCreated).toHaveBeenCalledTimes(1));
    expect(submittedPayload).toEqual({
      ticket_type: 'inquiry',
      title: 'Dynamic inquiry',
      description: '',
      priority: 'vip',
      details: { department: 'Finance' },
    });
    unmount();

    // PortalTicketDetail renders configured labels, hides non-requester_visible keys, and locks replies on deactivated closed status
    render(
      <PortalTicketDetail currentUserId={REQUESTER_ID}
        ticketId="01950000-0000-7000-8000-000000000201"
        schema={customPortalSchema}
        onBack={vi.fn()}
      />,
    );

    await screen.findByText('Legacy Closed');
    expect(screen.getByText('VIP Priority')).toBeTruthy();
    expect(screen.getByText('Finance')).toBeTruthy();
    expect(screen.queryByText('secret')).toBeNull();
    expect(screen.queryByLabelText(/^reply$/i)).toBeNull();
    expect(screen.queryByRole('button', { name: /cancel ticket/i })).toBeNull();
  });

  it('uses configured status label and active check for waiting_on_requester auto-resume hint and notice', async () => {
    const waitingTicket = makeInquiryTicket({
      id: '01950000-0000-7000-8000-000000000299',
      ticket_key: 'INQ-299',
      title: 'Waiting ticket',
      status: 'waiting_on_requester',
    });

    const renamedSchema: TicketSchemaBundle = {
      fields: DEFAULT_TICKET_SCHEMA.fields.map((field) => {
        if (field.storage_kind === 'status' && field.scope === 'inquiry') {
          return {
            ...field,
            options: field.options.map((opt) =>
              opt.option_key === 'in_progress'
                ? { ...opt, label: 'Active Work' }
                : opt.option_key === 'waiting_on_requester'
                  ? { ...opt, label: 'Needs Customer Input' }
                  : opt,
            ),
          };
        }
        return field;
      }),
    };

    const deactivatedInProgressSchema: TicketSchemaBundle = {
      fields: DEFAULT_TICKET_SCHEMA.fields.map((field) => {
        if (field.storage_kind === 'status' && field.scope === 'inquiry') {
          return {
            ...field,
            options: field.options.map((opt) =>
              opt.option_key === 'in_progress' ? { ...opt, is_active: false } : opt,
            ),
          };
        }
        return field;
      }),
    };

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      if (url === `/api/v1/portal/tickets/${waitingTicket.id}` && (!init?.method || init.method === 'GET')) {
        return jsonResponse({ ticket: waitingTicket });
      }
      if (url === `/api/v1/portal/tickets/${waitingTicket.id}/comments` && init?.method === 'POST') {
        return jsonResponse(
          {
            comment: makeComment({ ticket_id: waitingTicket.id, body: 'Here is the info' }),
            ticket_status: 'in_progress',
          },
          201,
        );
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    const { rerender } = render(
      <PortalTicketDetail currentUserId={REQUESTER_ID}
        ticketId={waitingTicket.id}
        schema={renamedSchema}
        onBack={vi.fn()}
      />,
    );

    await screen.findByText(
      /sending a reply will automatically resume this ticket to Active Work\./i,
    );

    // When `in_progress` is deactivated, the auto-resume hint must not be rendered
    rerender(
      <PortalTicketDetail currentUserId={REQUESTER_ID}
        ticketId={waitingTicket.id}
        schema={deactivatedInProgressSchema}
        onBack={vi.fn()}
      />,
    );
    expect(screen.queryByText(/automatically resume this ticket/i)).toBeNull();

    // Switch back to renamedSchema and submit reply -> post-reply notice uses configured labels
    rerender(
      <PortalTicketDetail currentUserId={REQUESTER_ID}
        ticketId={waitingTicket.id}
        schema={renamedSchema}
        onBack={vi.fn()}
      />,
    );
    fireEvent.change(screen.getByLabelText(/^reply$/i), {
      target: { value: 'Here is the info' },
    });
    fireEvent.click(screen.getByRole('button', { name: /send reply/i }));
    await screen.findByText(
      /automatically resumed from Needs Customer Input to Active Work\./i,
    );
  });

  it('applies DESIGN.md portal workspace sub-theme, inline logo, theme toggle, #portal-main skip link, and semantic badge slots', async () => {
    const waitingTicket = makeInquiryTicket({ status: 'waiting_on_requester', priority: 'urgent' });
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({
          access_token: 'portal-test-token',
          token_type: 'Bearer',
          expires_in: 900,
          user: {
            id: '01950000-0000-7000-8000-000000000020',
            display_name: 'Alice Requester',
            email: 'alice@kinet.local',
            role: 'requester',
            avatar_style: 'emblem',
          },
        });
      }
      if (url.startsWith('/api/v1/portal/tickets?')) {
        return jsonResponse(pageOf([waitingTicket]));
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    const { container } = render(
      <MemoryRouter initialEntries={['/portal']}>
        <AuthProvider>
          <Routes>
            <Route path="/portal/*" element={<PortalApp />} />
          </Routes>
        </AuthProvider>
      </MemoryRouter>,
    );

    expect(await screen.findByText('INQ-12')).toBeTruthy();
    expect(document.documentElement.dataset.workspace).toBe('portal');
    const avatarTrigger = screen.getByTestId('user-menu-button');
    expect(avatarTrigger.querySelector('svg[data-avatar-variant="emblem"]')).not.toBeNull();
    expect(container.querySelector('[data-workspace="portal"]')).toBeTruthy();
    expect(container.querySelector('.skip-link')?.getAttribute('href')).toBe('#portal-main');
    expect(document.getElementById('portal-main')?.getAttribute('tabindex')).toBe('-1');
    expect(container.querySelector('header .kinet-logo-mark')).toBeTruthy();
    expect(container.querySelector('[data-status-slot="waiting"]')).toBeTruthy();
    expect(container.querySelector('[data-priority-tier="critical"]')).toBeTruthy();
    expect(container.querySelector('button time[datetime]')).toBeTruthy();
    fireEvent.keyDown(avatarTrigger, { key: 'Enter' });
    const menu = await screen.findByRole('menu');
    expect(within(menu).getByRole('menuitem', { name: /switch to (dark|light) mode/i })).toBeTruthy();
    expect(within(menu).getByRole('menuitem', { name: /Sign Out/i })).toBeTruthy();
    fireEvent.click(within(menu).getByRole('menuitem', { name: /Alice Requester/i }));
    expect(await screen.findByRole('heading', { name: /^Profile$/i })).toBeTruthy();
    const allClassTokens = Array.from(container.querySelectorAll('[class]')).flatMap((el) =>
      Array.from(el.classList),
    );
    expect(
      allClassTokens.some((cls) =>
        /^(?:portal-|shell-|btn$|btn-|form-alert|app-shell|app-header|ops-)/.test(cls),
      ),
    ).toBe(false);
  });

  it('keeps Portal controls at portal scale, exposes required/invalid feedback, and defaults datetime placeholders', () => {
    const onRetry = vi.fn();
    render(
      <PortalTicketList currentUserId={REQUESTER_ID}
        page={null}
        onOffsetChange={vi.fn()}
        loading={false}
        error="Temporary portal outage"
        onSelectTicket={vi.fn()}
        onNewTicket={vi.fn()}
        onRetry={onRetry}
      />,
    );

    const retryBtn = screen.getByRole('button', { name: /retry/i });
    expect(retryBtn.className).not.toContain('ops-btn-compact');
    expect(retryBtn.className).toContain('h-[var(--control-height)]');

    cleanup();

    const customDatetimeSchema: TicketSchemaBundle = {
      fields: [
        ...DEFAULT_TICKET_SCHEMA.fields,
        {
          id: 'fld-custom-due',
          field_key: 'custom_due_at',
          label: 'Preferred Date',
          scope: 'inquiry',
          field_kind: 'datetime',
          storage_kind: 'detail',
          is_system: false,
          is_required: false,
          default_value: null,
          placeholder: null,
          display_order: 10,
          requester_visible: true,
          is_active: true,
          options: [],
        },
      ],
    };

    const { container } = render(
      <PortalCreateTicket schema={customDatetimeSchema} onCreated={vi.fn()} onCancel={vi.fn()} />,
    );

    expect(container.querySelector('label span[aria-hidden="true"]')?.textContent?.trim()).toBe(
      '*',
    );
    const dueInput = screen.getByLabelText(/preferred date/i) as HTMLInputElement;
    expect(dueInput.placeholder).toBe('YYYY-MM-DD or 2026-12-05T09:00:00Z');

    const titleInput = screen.getByLabelText(/title/i) as HTMLInputElement;
    expect(titleInput.getAttribute('aria-invalid')).toBe('false');

    fireEvent.click(screen.getByRole('button', { name: /submit ticket/i }));
    expect(titleInput.getAttribute('aria-invalid')).toBe('true');
    expect(titleInput.getAttribute('aria-describedby')).toBeTruthy();
    expect(document.activeElement).toBe(titleInput);
  });

  it('round-trips Radix Select empty sentinel back to empty without leaking __empty__ and toggles multi_select checkboxes', async () => {
    const schemaWithOptionalSelectAndCheckboxes: TicketSchemaBundle = {
      fields: [
        ...DEFAULT_TICKET_SCHEMA.fields,
        {
          id: 'fld-needs-callback',
          field_key: 'needs_callback',
          label: 'Needs Callback',
          scope: 'inquiry',
          field_kind: 'boolean',
          storage_kind: 'detail',
          is_system: false,
          is_required: false,
          default_value: null,
          placeholder: null,
          display_order: 10,
          requester_visible: true,
          is_active: true,
          options: [],
        },
        {
          id: 'fld-affected-systems',
          field_key: 'affected_systems',
          label: 'Affected Systems',
          scope: 'inquiry',
          field_kind: 'multi_select',
          storage_kind: 'detail',
          is_system: false,
          is_required: false,
          default_value: null,
          placeholder: null,
          display_order: 11,
          requester_visible: true,
          is_active: true,
          options: [
            {
              id: 'opt-sys-vpn',
              field_definition_id: 'fld-affected-systems',
              option_key: 'vpn',
              label: 'VPN',
              description: null,
              display_order: 0,
              is_active: true,
              is_closed: false,
              is_initial: false,
              is_reopen_target: false,
            },
            {
              id: 'opt-sys-sso',
              field_definition_id: 'fld-affected-systems',
              option_key: 'sso',
              label: 'SSO',
              description: null,
              display_order: 1,
              is_active: true,
              is_closed: false,
              is_initial: false,
              is_reopen_target: false,
            },
          ],
        },
      ],
    };

    let submittedBody: Record<string, unknown> | null = null;
    const onCreated = vi.fn();
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/portal/tickets' && init?.method === 'POST') {
        submittedBody = JSON.parse(String(init.body)) as Record<string, unknown>;
        return jsonResponse(
          makeInquiryTicket({
            details: submittedBody.details as Record<string, unknown>,
          }),
          201,
        );
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <PortalCreateTicket
        schema={schemaWithOptionalSelectAndCheckboxes}
        onCreated={onCreated}
        onCancel={vi.fn()}
      />,
    );

    // Choose non-empty options first, then reset back to empty sentinel ('Not set').
    selectRadixOption(/^channel$/i, 'Email');
    expect(screen.getByRole('combobox', { name: /^channel$/i }).textContent).toContain('Email');
    selectRadixOption(/^channel$/i, 'Not set');
    expect(screen.getByRole('combobox', { name: /^channel$/i }).textContent).toContain('Not set');

    selectRadixOption(/needs callback/i, 'Yes');
    expect(screen.getByRole('combobox', { name: /needs callback/i }).textContent).toContain('Yes');
    selectRadixOption(/needs callback/i, 'Not set');
    expect(screen.getByRole('combobox', { name: /needs callback/i }).textContent).toContain(
      'Not set',
    );

    // Toggle shadcn Checkbox in multi_select field.
    const vpnCheckbox = screen.getByRole('checkbox', { name: 'VPN' });
    expect(vpnCheckbox.getAttribute('aria-checked')).toBe('false');
    fireEvent.click(vpnCheckbox);
    expect(vpnCheckbox.getAttribute('aria-checked')).toBe('true');

    fireEvent.change(screen.getByLabelText(/^title/i), {
      target: { value: 'Sentinel round-trip check' },
    });
    fireEvent.click(screen.getByRole('button', { name: /submit ticket/i }));

    await waitFor(() => {
      expect(onCreated).toHaveBeenCalledTimes(1);
    });
    expect(submittedBody).toEqual({
      ticket_type: 'inquiry',
      title: 'Sentinel round-trip check',
      description: '',
      priority: 'medium',
      details: {
        affected_systems: ['vpn'],
      },
    });
    expect(JSON.stringify(submittedBody)).not.toContain(SELECT_EMPTY_VALUE);
  });

  it('delays Skeleton loading placeholders by 200ms in PortalTicketList and PortalTicketDetail', () => {
    vi.useFakeTimers();

    const { unmount } = render(
      <PortalTicketList currentUserId={REQUESTER_ID}
        page={null}
        onOffsetChange={vi.fn()}
        loading={true}
        error={null}
        onSelectTicket={vi.fn()}
        onNewTicket={vi.fn()}
      />,
    );

    expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();
    expect(document.querySelector('progress')).toBeNull();

    act(() => {
      vi.advanceTimersByTime(199);
    });
    expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();

    act(() => {
      vi.advanceTimersByTime(1);
    });
    const listLoadingRegion = screen.getByRole('status', { name: /loading your tickets/i });
    expect(listLoadingRegion.getAttribute('aria-busy')).toBe('true');
    expect(document.querySelectorAll('[data-slot="skeleton"]').length).toBeGreaterThan(0);
    expect(document.querySelector('progress')).toBeNull();
    unmount();

    globalThis.fetch = vi.fn(() => new Promise<Response>(() => {})) as typeof fetch;
    render(<PortalTicketDetail currentUserId={REQUESTER_ID} ticketId="01950000-0000-7000-8000-000000000201" onBack={vi.fn()} />);

    expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();
    act(() => {
      vi.advanceTimersByTime(200);
    });
    const detailLoadingRegion = screen.getByRole('status', { name: /loading ticket details/i });
    expect(detailLoadingRegion.getAttribute('aria-busy')).toBe('true');
    expect(document.querySelectorAll('[data-slot="skeleton"]').length).toBeGreaterThan(0);
    expect(document.querySelector('progress')).toBeNull();
  });

  it('filters out internal comments, omits empty metadata fields, and shows non-alert closed notice', async () => {
    const closedTicket = makeInquiryTicket({
      status: 'closed',
      closed_at: '2026-12-05T11:00:00Z',
      details: {
        category: 'vpn',
      },
    });
    const publicComment = makeComment({ visibility: 'public', body: 'Public reply visible.' });
    const internalComment = makeComment({
      id: '01950000-0000-7000-8000-000000000399',
      visibility: 'internal',
      body: 'Secret internal operator note.',
    });

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/comments?')) {
        return jsonResponse(pageOf([publicComment, internalComment]));
      }
      if (url.includes('/participants?')) {
        return jsonResponse({ items: [] });
      }
      return emptyTicketList(url) ?? jsonResponse({ ticket: closedTicket });
    }) as typeof fetch;

    render(<PortalTicketDetail currentUserId={REQUESTER_ID} ticketId={closedTicket.id} onBack={vi.fn()} />);

    await screen.findByRole('heading', { name: closedTicket.title });
    expect(await screen.findByText('Public reply visible.')).toBeTruthy();
    expect(screen.queryByText('Secret internal operator note.')).toBeNull();
    expect(screen.queryByText('Channel')).toBeNull();
    expect(screen.getByText(/no longer accepts new replies/i)).toBeTruthy();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByLabelText(/^reply$/i)).toBeNull();
  });

  it('loads older comments above the newest ones and keeps the ticket when a list fails', async () => {
    const ticket = makeInquiryTicket({ status: 'in_progress' });
    // Newest first, as the API returns them: Comment 30 down to Comment 1.
    const all = Array.from({ length: 30 }, (_, i) =>
      makeComment({ id: `c${30 - i}`, ticket_id: ticket.id, body: `Comment ${30 - i}` }),
    );
    let failOlder = true;
    let failAttachments = true;
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(String(input), 'http://localhost');
      if (url.pathname.endsWith('/comments') && init?.method === 'POST') {
        const comment = makeComment({ id: 'mine', ticket_id: ticket.id, body: 'My reply' });
        all.unshift(comment);
        return jsonResponse({ comment, ticket_status: 'in_progress' }, 201);
      }
      if (url.pathname.endsWith('/comments')) {
        expect(url.searchParams.get('s')).toBe('-created_at');
        const offset = Number(url.searchParams.get('offset'));
        if (offset > 0 && failOlder) {
          failOlder = false;
          return jsonResponse({ code: 'internal', message: 'Older page failed' }, 500);
        }
        return jsonResponse(pageOf(all.slice(offset, offset + 25), all.length, offset));
      }
      if (url.pathname.endsWith('/attachments') && failAttachments) {
        failAttachments = false;
        return jsonResponse({ code: 'internal', message: 'Files failed' }, 500);
      }
      return emptyTicketList(String(input), init) ?? jsonResponse({ ticket, items: [] });
    }) as typeof fetch;

    render(
      <PortalTicketDetail currentUserId={REQUESTER_ID} ticketId={ticket.id} onBack={vi.fn()} />,
    );
    const bodies = () => screen.getAllByText(/^(Comment \d+|My reply)$/).map((el) => el.textContent);

    // The failed attachment list does not take the ticket or its comments down.
    expect(await screen.findByText('Files failed')).toBeTruthy();
    expect(await screen.findByText('Comment 30')).toBeTruthy();
    expect(screen.getByRole('heading', { name: ticket.title })).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Public Comments (30)' })).toBeTruthy();
    expect(bodies()).toHaveLength(25);
    expect(bodies()[0]).toBe('Comment 6');
    fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(screen.queryByText('Files failed')).toBeNull());

    // A reply shifts the pages by one, which must neither skip nor repeat a comment.
    fireEvent.change(screen.getByLabelText(/^reply$/i), { target: { value: 'My reply' } });
    fireEvent.click(screen.getByRole('button', { name: /send reply/i }));
    await waitFor(() => expect(bodies().at(-1)).toBe('My reply'));

    fireEvent.click(screen.getByRole('button', { name: 'Show older comments' }));
    expect(await screen.findByText('Older page failed')).toBeTruthy();
    expect(bodies()).toHaveLength(26);
    fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
    expect(await screen.findByText('Comment 1')).toBeTruthy();
    expect(bodies()).toEqual([
      ...Array.from({ length: 30 }, (_, i) => `Comment ${i + 1}`),
      'My reply',
    ]);
    expect(screen.queryByRole('button', { name: 'Show older comments' })).toBeNull();
  });

  it('reloads the comments and attachments along with the ticket on Retry', async () => {
    const ticket = makeInquiryTicket({ status: 'in_progress' });
    let offline = true;
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (offline && url.includes(`/tickets/${ticket.id}`)) {
        return jsonResponse({ code: 'internal', message: 'Offline' }, 500);
      }
      if (url.includes('/comments?')) {
        return jsonResponse(pageOf([makeComment({ ticket_id: ticket.id, body: 'Back again' })]));
      }
      return emptyTicketList(url, init) ?? jsonResponse({ ticket, items: [] });
    }) as typeof fetch;

    render(
      <PortalTicketDetail currentUserId={REQUESTER_ID} ticketId={ticket.id} onBack={vi.fn()} />,
    );
    const retry = await screen.findByRole('button', { name: 'Retry' });
    offline = false;
    fireEvent.click(retry);

    expect(await screen.findByText('Back again')).toBeTruthy();
    expect(screen.queryByText('Offline')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull();
  });
});
