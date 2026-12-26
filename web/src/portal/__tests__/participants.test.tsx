import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import type { TicketRecord } from '../../shared/types';
import { PortalTicketDetail } from '../PortalTicketDetail';
import { PortalTicketList } from '../PortalTicketList';
import { emptyTicketList, jsonResponse, pageOf } from '@/test-utils/apiResponse';

const OWNER_ID = '01950000-0000-7000-8000-000000000020';
const BOB_USER_ID = '01950000-0000-7000-8000-000000000021';
const BOB = {
  id: '01950000-0000-7000-8000-000000000301',
  email: 'bob@example.com',
  created_at: '2026-12-05T08:00:00Z',
};

const TICKET = {
  id: '01950000-0000-7000-8000-000000000201',
  ticket_key: 'REQ-1',
  ticket_type: 'request',
  title: 'New laptop',
  description: '',
  status: 'new',
  priority: 'medium',
  requester_id: OWNER_ID,
  requester_email: 'alice@example.com',
  requester_name: 'Alice Owner',
  assignee_id: null,
  assignee_group_id: null,
  details: {},
  version: 1,
  is_archived: false,
  created_at: '2026-12-05T08:00:00Z',
  updated_at: '2026-12-05T08:00:00Z',
  closed_at: null,
} as TicketRecord;

const BASE = `/api/v1/portal/tickets/${TICKET.id}`;

describe('Portal participants', () => {
  const originalFetch = globalThis.fetch;
  let fetchMock: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    setAccessToken('portal-test-token');
    fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      const method = init?.method ?? 'GET';
      if (url === BASE) return jsonResponse({ ticket: TICKET });
      if (url === `${BASE}/participants?limit=1000&offset=0` && method === 'GET') return jsonResponse({ items: [] });
      if (url === `${BASE}/participants` && method === 'POST') {
        const { email } = JSON.parse(String(init?.body));
        return email === BOB.email
          ? jsonResponse(BOB, 201)
          : jsonResponse({ code: 'validation_error', message: 'invalid email' }, 400);
      }
      if (url === `${BASE}/participants/${BOB.id}`) return jsonResponse(null, 204);
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
  });

  it('marks shared tickets in the list', () => {
    render(
      <PortalTicketList
        page={pageOf([TICKET, { ...TICKET, id: 'other', requester_id: 'someone-else' }])}
        onOffsetChange={vi.fn()}
        loading={false}
        error={null}
        onSelectTicket={vi.fn()}
        onNewTicket={vi.fn()}
        currentUserId={OWNER_ID}
      />,
    );
    expect(screen.getAllByText('Shared with me')).toHaveLength(1);
  });

  it('lets the owner add and remove participants by email', async () => {
    render(<PortalTicketDetail ticketId={TICKET.id} onBack={vi.fn()} currentUserId={OWNER_ID} />);
    const email = await screen.findByLabelText('Email address');

    fireEvent.change(email, { target: { value: 'not-an-email' } });
    fireEvent.click(screen.getByRole('button', { name: /add participant/i }));
    await screen.findByText('invalid email');

    fireEvent.change(email, { target: { value: BOB.email } });
    fireEvent.click(screen.getByRole('button', { name: /add participant/i }));
    await screen.findByText(BOB.email);

    fireEvent.click(screen.getByRole('button', { name: `Remove ${BOB.email}` }));
    await waitFor(() => expect(screen.queryByText(BOB.email)).toBeNull());
    expect(fetchMock).toHaveBeenCalledWith(
      `${BASE}/participants/${BOB.id}`,
      expect.objectContaining({ method: 'DELETE' }),
    );
  });

  it('shows participants the owner and hides owner-only actions', async () => {
    render(<PortalTicketDetail ticketId={TICKET.id} onBack={vi.fn()} currentUserId={BOB_USER_ID} />);
    await screen.findByText('Shared with you by Alice Owner');
    expect(screen.queryByRole('button', { name: /cancel ticket/i })).toBeNull();
    expect(screen.queryByLabelText('Email address')).toBeNull();
  });
});
