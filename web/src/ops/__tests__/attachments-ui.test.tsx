import type { CommonPowerSyncDatabase } from '@powersync/web';
import { PowerSyncContext } from '@powersync/react';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { applyAuthSession, clearAuthSession } from '../../shared/api';
import type { TicketAttachmentRecord, TicketRecord, UserRecord } from '../../shared/types';
import { TicketDetail } from '../components/TicketDetail';

const TICKET_ID = '01950000-0000-7000-8000-000000000101';

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

const ticket = {
  id: TICKET_ID,
  ticket_key: 'INC-42',
  ticket_type: 'incident',
  title: 'Checkout API 502 spike',
  description: 'Elevated 502 responses',
  status: 'in_progress',
  priority: 'medium',
  requester_id: null,
  requester_email: null,
  requester_name: null,
  assignee_id: null,
  details: {},
  version: 1,
  is_archived: false,
  created_at: '2026-12-05T07:00:00Z',
  updated_at: '2026-12-05T08:00:00Z',
  closed_at: null,
} as unknown as TicketRecord;

const operator: UserRecord = {
  id: '01950000-0000-7000-8000-000000000010',
  display_name: 'Ops Alice',
  email: 'ops@example.com',
  role: 'operator',
  is_active: true,
} as UserRecord;

function uploadedRecord(form: FormData, id: string): TicketAttachmentRecord {
  const file = form.get('file') as File;
  return {
    id,
    ticket_id: TICKET_ID,
    comment_id: (form.get('comment_id') as string | null) ?? null,
    uploaded_by: operator.id,
    visibility: form.get('visibility') as 'public' | 'internal',
    filename: file.name,
    content_type: file.type,
    size_bytes: file.size,
    sha256: 'hash',
    is_archived: false,
    created_at: '2026-12-05T09:00:00Z',
  };
}

let uploads: FormData[];

beforeEach(() => {
  uploads = [];
  applyAuthSession({
    access_token: 'ops-token',
    token_type: 'Bearer',
    expires_in: 900,
    user: { ...operator, role: 'operator' },
    attachments: {
      enabled: true,
      max_bytes: 1024 * 1024,
      part_bytes: 5 * 1024 * 1024,
      single_upload_max_bytes: 1024 * 1024,
    },
  });
  URL.createObjectURL = vi.fn(() => 'blob:mock-url');
  URL.revokeObjectURL = vi.fn();
  globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === 'string' ? input : input.toString();
    if (url === `/api/v1/tickets/${TICKET_ID}/attachments` && init?.method === 'POST') {
      const form = init.body as FormData;
      uploads.push(form);
      return jsonResponse(uploadedRecord(form, `att-${uploads.length}`), 201);
    }
    if (url.endsWith('/suggestions')) {
      return jsonResponse({ enabled: false, priority: null, detail_fields: [], linked_tickets: [] });
    }
    return new Response(new Blob(['bytes']));
  }) as typeof fetch;
});

afterEach(() => {
  cleanup();
  clearAuthSession();
  vi.restoreAllMocks();
});

function renderDetail(props: Partial<Parameters<typeof TicketDetail>[0]> = {}) {
  const execute = vi.fn(async () => ({
    rowsAffected: 1,
    insertId: undefined,
    rows: { _array: [], length: 0, item: () => undefined },
  }));
  const db = { execute } as unknown as CommonPowerSyncDatabase;
  render(
    <PowerSyncContext.Provider value={db}>
      <TicketDetail
        ticket={ticket}
        comments={[]}
        links={[]}
        currentUserId={operator.id}
        operators={[operator]}
        usersById={new Map([[operator.id, operator]])}
        {...props}
      />
    </PowerSyncContext.Provider>,
  );
  return { execute };
}

describe('TicketDetail attachments', () => {
  it('uploads pasted description screenshots as internal ticket attachments', async () => {
    renderDetail();
    const description = screen.getByLabelText('Description');
    await screen.findAllByLabelText('Attach files');

    await act(async () => {
      fireEvent.paste(description, {
        clipboardData: { files: [new File(['png'], 'image.png', { type: 'image/png' })] },
      });
    });

    await waitFor(() => expect(uploads).toHaveLength(1));
    expect(uploads[0].get('visibility')).toBe('internal');
    expect(uploads[0].get('comment_id')).toBeNull();
    const name = (uploads[0].get('file') as File).name;
    expect(name).toMatch(/^screenshot-.*\.png$/);
    // The REST result shows immediately, before PowerSync syncs the metadata row back.
    expect(await screen.findByText(name)).toBeTruthy();
  });

  it('hides upload controls when the session reports attachments disabled', () => {
    applyAuthSession({
      access_token: 'ops-token',
      token_type: 'Bearer',
      expires_in: 900,
      user: { ...operator, role: 'operator' },
      attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
    });
    renderDetail();
    expect(screen.queryByLabelText('Attach files')).toBeNull();
  });

  it('pastes rich clipboard content (text plus a rendered image) as text', async () => {
    renderDetail();
    await screen.findAllByLabelText('Attach files');
    const notPrevented = fireEvent.paste(screen.getByLabelText('Description'), {
      clipboardData: {
        types: ['text/plain', 'text/html', 'Files'],
        files: [new File(['png'], 'image.png', { type: 'image/png' })],
      },
    });
    expect(notPrevented).toBe(true);
    await act(async () => {
      await Promise.resolve();
    });
    expect(uploads).toHaveLength(0);
  });

  it('resets the ticket upload visibility to Internal when switching tickets', async () => {
    const db = { execute: vi.fn() } as unknown as CommonPowerSyncDatabase;
    const view = (current: TicketRecord) => (
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={current}
          comments={[]}
          links={[]}
          currentUserId={operator.id}
          operators={[operator]}
          usersById={new Map([[operator.id, operator]])}
        />
      </PowerSyncContext.Provider>
    );
    const { rerender } = render(view(ticket));
    const trigger = await screen.findByRole('combobox', { name: 'Attachment visibility' });
    fireEvent.click(trigger);
    fireEvent.click(within(screen.getByRole('listbox')).getByRole('option', { name: 'Public' }));
    expect(trigger.textContent).toContain('Public');

    rerender(view({ ...ticket, id: 'other-ticket', ticket_key: 'INC-43' } as TicketRecord));
    expect(
      screen.getByRole('combobox', { name: 'Attachment visibility' }).textContent,
    ).toContain('Internal');
  });

  it('uploads staged comment files with the new comment ID and visibility', async () => {
    const { execute } = renderDetail();
    const pickers = await screen.findAllByLabelText('Attach files');
    fireEvent.change(pickers[1], { target: { files: [new File(['log'], 'trace.log')] } });
    expect(within(screen.getByRole('list', { name: 'Files to attach' })).getByText('trace.log')).toBeTruthy();
    expect(uploads).toHaveLength(0);

    fireEvent.change(screen.getByLabelText('New Comment'), { target: { value: 'See trace' } });
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Post Comment' }));
    });

    await waitFor(() => expect(uploads).toHaveLength(1));
    const insertedCommentId = (execute.mock.calls[0] as unknown as [string, unknown[]])[1][0];
    expect(uploads[0].get('comment_id')).toBe(insertedCommentId);
    expect(uploads[0].get('visibility')).toBe('public');
    expect(screen.queryByRole('list', { name: 'Files to attach' })).toBeNull();
  });

  it('shows synced attachments under their comment and hides upload controls when read-only', async () => {
    const comment = {
      id: 'c1',
      ticket_id: TICKET_ID,
      author_id: operator.id,
      visibility: 'internal' as const,
      body: 'Internal note',
      is_archived: false,
      created_at: '2026-12-05T08:10:00Z',
      updated_at: '2026-12-05T08:10:00Z',
    };
    const attachment: TicketAttachmentRecord = {
      id: 'a1',
      ticket_id: TICKET_ID,
      comment_id: 'c1',
      uploaded_by: operator.id,
      visibility: 'internal',
      filename: 'heap.dump',
      content_type: 'application/octet-stream',
      size_bytes: 10,
      sha256: 'h',
      is_archived: true,
      created_at: '2026-12-05T08:11:00Z',
    };
    renderDetail({ comments: [comment], attachments: [attachment], readOnly: true });

    const item = screen.getByText('Internal note').closest('li')!;
    expect(within(item).getByText('heap.dump')).toBeTruthy();
    expect(within(item).queryByRole('button', { name: 'Remove heap.dump' })).toBeNull();
    expect(screen.queryByLabelText('Attach files')).toBeNull();
  });
});
