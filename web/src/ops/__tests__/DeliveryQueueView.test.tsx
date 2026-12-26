import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '@/shared/api';
import type { NotificationOutboxListResponse, NotificationOutboxRecord } from '@/shared/types';
import { jsonResponse } from '@/test-utils/apiResponse';
import { DeliveryQueueView } from '../components/DeliveryQueueView';
import { ReadOnlyProvider } from '../readOnly';

function makeOutboxRecord(
  overrides: Partial<NotificationOutboxRecord> = {},
): NotificationOutboxRecord {
  return {
    id: '01950000-0000-7000-8000-00000000a001',
    channel: 'email',
    notification_id: '01950000-0000-7000-8000-00000000b001',
    ticket_id: '01950000-0000-7000-8000-00000000c001',
    recipient_user_id: '01950000-0000-7000-8000-000000000010',
    notification_type: 'ticket_assigned',
    recipient: 'ops-alice@kinet.local',
    subject: '[INC-101] Assigned: Checkout API 502 spike',
    payload: {
      body: 'Hello Alice,\n\nTicket INC-101 has been assigned to you.',
      message_id: '<notif-101@kinet.local>',
      in_reply_to: '<ticket-101@kinet.local>',
      references: ['<ticket-101@kinet.local>'],
      deep_link: 'https://kinet.local/ops/tickets/01950000-0000-7000-8000-00000000c001',
    },
    status: 'failed',
    attempts: 5,
    max_attempts: 5,
    next_attempt_at: '2026-12-25T12:00:00Z',
    lease_expires_at: null,
    last_error: '550 5.1.1 Mailbox unavailable',
    sent_at: null,
    created_at: '2026-12-25T11:00:00Z',
    updated_at: '2026-12-25T11:45:00Z',
    ...overrides,
  };
}

describe('DeliveryQueueView', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.clearAllMocks();
    clearAuthSession();
    setAccessToken('admin-token');
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('lists_filters_inspects_retries_and_deletes_outbox_deliveries', async () => {
    const failedRow = makeOutboxRecord();
    const sentRow = makeOutboxRecord({
      id: '01950000-0000-7000-8000-00000000a002',
      notification_type: 'public_comment_added',
      recipient: 'requester@example.com',
      subject: '[INC-101] New public reply',
      payload: {
        body: 'We are looking into the issue.',
        message_id: '<notif-102@kinet.local>',
      },
      status: 'sent',
      attempts: 1,
      last_error: null,
      sent_at: '2026-12-25T11:30:00Z',
    });

    const requestedUrls: string[] = [];
    const retriedIds: string[] = [];
    const deletedIds: string[] = [];
    let shouldFailRetryConflict = false;

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = (init?.method ?? 'GET').toUpperCase();
      requestedUrls.push(`${method} ${url}`);

      if (url.startsWith('/api/v1/admin/notifications/outbox') && method === 'GET') {
        const parsed = new URL(url, 'http://localhost');
        const qFilters = parsed.searchParams.getAll('q');
        const onlyFailed = qFilters.includes('status:eq:failed');
        const items = onlyFailed ? [failedRow] : [failedRow, sentRow];
        const response: NotificationOutboxListResponse = {
          items,
          total: items.length,
          pending_count: 3,
          sending_count: 1,
          sent_count: 1,
          failed_count: 1,
          limit: 20,
          offset: Number(parsed.searchParams.get('offset') ?? 0),
        };
        return jsonResponse(response);
      }

      const retryMatch = url.match(/^\/api\/v1\/admin\/notifications\/outbox\/([^/?]+)\/retry$/);
      if (retryMatch && method === 'POST') {
        const id = decodeURIComponent(retryMatch[1]);
        retriedIds.push(id);
        if (shouldFailRetryConflict) {
          return jsonResponse(
            {
              code: 'conflict',
              message: 'recipient is no longer eligible to receive this notification',
            },
            409,
          );
        }
        return jsonResponse({ ...failedRow, status: 'pending', attempts: 0, last_error: null });
      }

      const deleteMatch = url.match(/^\/api\/v1\/admin\/notifications\/outbox\/([^/?]+)$/);
      if (deleteMatch && method === 'DELETE') {
        deletedIds.push(decodeURIComponent(deleteMatch[1]));
        return jsonResponse(undefined, 204);
      }

      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    const onBack = vi.fn();
    render(<DeliveryQueueView onBack={onBack} />);

    const table = await screen.findByRole('table', { name: /delivery queue/i });
    expect(within(table).getByText('ops-alice@kinet.local')).toBeTruthy();
    expect(within(table).getByText('requester@example.com')).toBeTruthy();

    // Status summary filter pills show live counts (All = 3+1+1+1 = 6).
    expect(screen.getByRole('button', { name: /^all\s*6$/i })).toBeTruthy();
    expect(screen.getByRole('button', { name: /^failed\s*1$/i })).toBeTruthy();
    expect(screen.getByRole('button', { name: /^pending\s*3$/i })).toBeTruthy();
    expect(screen.getByRole('button', { name: /^sending\s*1$/i })).toBeTruthy();
    expect(screen.getByRole('button', { name: /^sent\s*1$/i })).toBeTruthy();

    // Click Failed filter pill -> issues q=status:eq:failed.
    fireEvent.click(screen.getByRole('button', { name: /^failed\s*1$/i }));
    await waitFor(() => {
      expect(
        requestedUrls.some(
          (entry) =>
            entry.startsWith('GET /api/v1/admin/notifications/outbox?') &&
            entry.includes('q=status%3Aeq%3Afailed'),
        ),
      ).toBe(true);
    });
    await waitFor(() => {
      expect(within(table).queryByText('requester@example.com')).toBeNull();
    });

    // Open Inspect dialog -> shows last_error, threading headers, and plain-text body.
    const failedTr = within(table).getAllByTestId('data-table-row')[0];
    fireEvent.click(within(failedTr).getByRole('button', { name: /inspect/i }));

    const inspectDialog = await screen.findByRole('dialog');
    expect(within(inspectDialog).getByText(/550 5\.1\.1 Mailbox unavailable/)).toBeTruthy();
    expect(within(inspectDialog).getByText(/Ticket INC-101 has been assigned to you\./)).toBeTruthy();
    expect(within(inspectDialog).getByText('<notif-101@kinet.local>')).toBeTruthy();
    expect(within(inspectDialog).getAllByText('<ticket-101@kinet.local>')).toHaveLength(2);

    // Close inspect dialog.
    fireEvent.click(within(inspectDialog).getByRole('button', { name: /^close$/i }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).toBeNull();
    });

    // Click Retry -> POST .../retry.
    fireEvent.click(within(failedTr).getByRole('button', { name: /retry/i }));
    await waitFor(() => {
      expect(retriedIds).toEqual([failedRow.id]);
    });
    expect(await screen.findByRole('status')).toBeTruthy();

    // Retry conflict surfaces destructive alert.
    shouldFailRetryConflict = true;
    fireEvent.click(within(failedTr).getByRole('button', { name: /retry/i }));
    await waitFor(() => {
      expect(retriedIds).toEqual([failedRow.id, failedRow.id]);
    });
    const conflictAlert = await screen.findByRole('alert');
    expect(conflictAlert.textContent).toContain(
      'recipient is no longer eligible to receive this notification',
    );

    // Click Delete -> AlertDialog confirmation -> DELETE .../{id}.
    fireEvent.click(within(failedTr).getByRole('button', { name: /delete/i }));
    const confirmDialog = await screen.findByRole('alertdialog');
    fireEvent.click(within(confirmDialog).getByRole('button', { name: /^delete$/i }));
    await waitFor(() => {
      expect(deletedIds).toEqual([failedRow.id]);
    });

    fireEvent.click(screen.getByRole('button', { name: /back to tickets/i }));
    expect(onBack).toHaveBeenCalledTimes(1);
  });

  it('offers only inspection while the workbench is read-only', async () => {
    globalThis.fetch = vi.fn(async () =>
      jsonResponse({
        items: [makeOutboxRecord()],
        total: 1,
        pending_count: 0,
        sending_count: 0,
        sent_count: 0,
        failed_count: 1,
        limit: 20,
        offset: 0,
      }),
    ) as typeof fetch;

    render(
      <ReadOnlyProvider value={true}>
        <DeliveryQueueView />
      </ReadOnlyProvider>,
    );

    expect(await screen.findByRole('button', { name: /inspect/i })).toBeTruthy();
    expect(screen.queryByRole('button', { name: /retry/i })).toBeNull();
    expect(screen.queryByRole('button', { name: /delete/i })).toBeNull();
  });
});
