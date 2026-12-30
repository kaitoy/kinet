import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { jsonResponse, pageOf } from '@/test-utils/apiResponse';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import type { PortalApprovalRecord } from '../../shared/types';
import { PortalApprovals } from '../PortalApprovals';

const ITEM: PortalApprovalRecord = {
  id: 'step-1',
  title: 'CAB',
  status: 'pending',
  decision: 'pending',
  comment: null,
  decided_at: null,
  actionable: true,
  created_at: '2026-12-05T09:00:00Z',
  ticket_key: 'CHG-1',
  ticket_type: 'change_request',
  ticket_title: 'Upgrade database',
  ticket_description: 'Tonight',
  ticket_status_label: 'Submitted',
  requester_name: 'Carol',
  fields: [{ label: 'Risk Level', value: 'High' }],
};

describe('PortalApprovals', () => {
  const originalFetch = globalThis.fetch;
  const fetchMock = vi.fn();

  beforeEach(() => {
    clearAuthSession();
    setAccessToken('token');
    fetchMock.mockReset();
    globalThis.fetch = fetchMock as unknown as typeof fetch;
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
  });

  it('shows the ticket and records a rejection with its comment', async () => {
    let decided = false;
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) => {
      if (init?.method === 'POST') {
        decided = true;
        return jsonResponse(null, 204);
      }
      return jsonResponse(pageOf(decided ? [] : [ITEM]));
    });
    render(<PortalApprovals onBack={() => undefined} />);
    expect(await screen.findByText('Upgrade database')).toBeTruthy();
    expect(String(fetchMock.mock.calls[0][0])).toContain('q=actionable%3Aeq%3Atrue');
    expect(screen.getByText('High')).toBeTruthy();

    const reject = screen.getByRole<HTMLButtonElement>('button', { name: 'Reject' });
    expect(reject.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText(/Comment/), { target: { value: 'Not tonight' } });
    fireEvent.click(reject);

    expect(await screen.findByText('You rejected CHG-1.')).toBeTruthy();
    expect(await screen.findByText('Nothing is waiting for your approval.')).toBeTruthy();
    const post = (fetchMock.mock.calls as [string, RequestInit][]).find(
      ([, init]) => init?.method === 'POST',
    )!;
    expect(post[0]).toBe('/api/v1/portal/approvals/step-1/decide');
    expect(JSON.parse(String(post[1].body))).toEqual({
      decision: 'reject',
      comment: 'Not tonight',
    });
  });

  it('keeps the card and explains a refused decision', async () => {
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) =>
      init?.method === 'POST'
        ? jsonResponse({ code: 'conflict', message: 'this approval is no longer pending' }, 409)
        : jsonResponse(pageOf([ITEM])),
    );
    render(<PortalApprovals onBack={() => undefined} />);
    fireEvent.click(await screen.findByRole('button', { name: 'Approve' }));
    expect(await screen.findByText('this approval is no longer pending')).toBeTruthy();
    expect(screen.getByText('Upgrade database')).toBeTruthy();
  });

  it('lists past and waiting approvals without vote controls', async () => {
    fetchMock.mockImplementation(async () =>
      jsonResponse(
        pageOf([
          { ...ITEM, actionable: false },
          {
            ...ITEM,
            id: 'step-2',
            actionable: false,
            status: 'approved',
            decision: 'approved',
            comment: 'Fine',
          },
        ]),
      ),
    );
    render(<PortalApprovals onBack={() => undefined} />);
    fireEvent.click(screen.getByRole('button', { name: 'Show all' }));
    await waitFor(() =>
      expect(String(fetchMock.mock.lastCall?.[0])).not.toContain('actionable'),
    );
    expect(await screen.findByText('Waiting for an earlier approval step.')).toBeTruthy();
    expect(screen.getByText('You approved this: Fine. Approval: Approved.')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull();
  });
});
