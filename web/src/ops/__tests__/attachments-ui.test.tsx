import type { CommonPowerSyncDatabase } from '@powersync/web';
import { PowerSyncContext } from '@powersync/react';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { applyAuthSession, clearAuthSession } from '../../shared/api';
import type {
  TicketAttachmentRecord,
  TicketRecord,
  UploadSessionResponse,
  UserRecord,
} from '../../shared/types';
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

  it('uploads a large file via multipart endpoints, offers Resume after retry exhaustion, and appends it on completion', async () => {
    applyAuthSession({
      access_token: 'ops-token',
      token_type: 'Bearer',
      expires_in: 900,
      user: { ...operator, role: 'operator' },
      attachments: {
        enabled: true,
        max_bytes: 500,
        part_bytes: 100,
        single_upload_max_bytes: 100,
      },
    });
    const calls: string[] = [];
    let failPart2 = true;
    const makeSession = (overrides: Partial<UploadSessionResponse> = {}): UploadSessionResponse => ({
      upload_id: 'ops-upload-1',
      ticket_id: TICKET_ID,
      filename: 'archive.tar.gz',
      content_type: 'application/gzip',
      size_bytes: 250,
      part_size_bytes: 100,
      total_parts: 3,
      next_part_number: 1,
      uploaded_bytes: 0,
      expires_at: '2026-12-19T17:00:00Z',
      ...overrides,
    });

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      if (url.endsWith('/suggestions')) {
        return jsonResponse({ enabled: false, priority: null, detail_fields: [], linked_tickets: [] });
      }
      calls.push(`${method} ${url}`);
      if (method === 'POST' && url === `/api/v1/tickets/${TICKET_ID}/attachments/uploads`) {
        expect(JSON.parse(String(init?.body))).toEqual({
          filename: 'archive.tar.gz',
          content_type: 'application/gzip',
          size_bytes: 250,
          visibility: 'internal',
          comment_id: null,
        });
        return jsonResponse(makeSession(), 201);
      }
      if (method === 'PUT' && url === '/api/v1/attachments/uploads/ops-upload-1/parts/1') {
        return jsonResponse(makeSession({ next_part_number: 2, uploaded_bytes: 100 }));
      }
      if (method === 'PUT' && url === '/api/v1/attachments/uploads/ops-upload-1/parts/2') {
        if (failPart2) {
          return jsonResponse({ error: 'service_unavailable', message: 'storage busy' }, 503);
        }
        return jsonResponse(makeSession({ next_part_number: 3, uploaded_bytes: 200 }));
      }
      if (method === 'GET' && url === '/api/v1/attachments/uploads/ops-upload-1') {
        return jsonResponse(makeSession({ next_part_number: 2, uploaded_bytes: 100 }));
      }
      if (method === 'PUT' && url === '/api/v1/attachments/uploads/ops-upload-1/parts/3') {
        return jsonResponse(makeSession({ next_part_number: 4, uploaded_bytes: 250 }));
      }
      if (method === 'POST' && url === '/api/v1/attachments/uploads/ops-upload-1/complete') {
        return jsonResponse(
          {
            id: 'ops-att-1',
            ticket_id: TICKET_ID,
            comment_id: null,
            uploaded_by: operator.id,
            visibility: 'internal',
            filename: 'archive.tar.gz',
            content_type: 'application/gzip',
            size_bytes: 250,
            sha256: 'hash',
            is_archived: false,
            created_at: '2026-12-19T16:00:00Z',
          } satisfies TicketAttachmentRecord,
          201,
        );
      }
      return jsonResponse({}, 404);
    }) as typeof fetch;

    vi.useFakeTimers();
    try {
      renderDetail();
      const ticketZone = screen.getAllByText(/Drop files here/)[0].parentElement!;
      const largeFile = new File([new Uint8Array(250)], 'archive.tar.gz', {
        type: 'application/gzip',
      });

      await act(async () => {
        fireEvent.drop(ticketZone, { dataTransfer: { files: [largeFile] } });
        await Promise.resolve();
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });

      const queueList = screen.getByRole('list', { name: 'Attachment uploads' });
      expect(within(queueList).getByText('archive.tar.gz')).toBeTruthy();
      expect(within(queueList).getByText('100 B / 250 B')).toBeTruthy();
      expect(within(queueList).getByRole('progressbar').getAttribute('aria-valuenow')).toBe('40');

      for (const stepMs of [1500, 2500, 5000, 10_000, 20_000]) {
        await act(async () => {
          await vi.advanceTimersByTimeAsync(stepMs);
        });
      }

      const resumeButton = within(queueList).getByRole('button', { name: 'Resume archive.tar.gz' });
      expect(within(queueList).getByRole('alert').textContent).toContain('storage busy');
      expect(calls.some((call) => call.startsWith('DELETE '))).toBe(false);
      expect(
        calls.filter((call) => call === 'PUT /api/v1/attachments/uploads/ops-upload-1/parts/2'),
      ).toHaveLength(6);

      failPart2 = false;
      await act(async () => {
        fireEvent.click(resumeButton);
        await vi.advanceTimersByTimeAsync(0);
      });

      const attachmentsList = screen.getByRole('list', { name: 'Attachments' });
      expect(within(attachmentsList).getByText('archive.tar.gz')).toBeTruthy();
      expect(screen.queryByRole('list', { name: 'Attachment uploads' })).toBeNull();
      expect(calls.at(-1)).toBe('POST /api/v1/attachments/uploads/ops-upload-1/complete');
    } finally {
      vi.useRealTimers();
    }
  });

  it('aborts an in-flight multipart upload with DELETE when switching tickets', async () => {
    applyAuthSession({
      access_token: 'ops-token',
      token_type: 'Bearer',
      expires_in: 900,
      user: { ...operator, role: 'operator' },
      attachments: {
        enabled: true,
        max_bytes: 500,
        part_bytes: 100,
        single_upload_max_bytes: 100,
      },
    });
    let partSignal: AbortSignal | undefined;
    const deletedUrls: string[] = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      if (url.endsWith('/suggestions')) {
        return jsonResponse({ enabled: false, priority: null, detail_fields: [], linked_tickets: [] });
      }
      if (method === 'POST' && url === `/api/v1/tickets/${TICKET_ID}/attachments/uploads`) {
        return jsonResponse(
          {
            upload_id: 'ops-upload-2',
            ticket_id: TICKET_ID,
            filename: 'stale.bin',
            content_type: 'application/octet-stream',
            size_bytes: 250,
            part_size_bytes: 100,
            total_parts: 3,
            next_part_number: 1,
            uploaded_bytes: 0,
            expires_at: '2026-12-19T17:00:00Z',
          } satisfies UploadSessionResponse,
          201,
        );
      }
      if (method === 'PUT' && url === '/api/v1/attachments/uploads/ops-upload-2/parts/1') {
        partSignal = init?.signal ?? undefined;
        return new Promise<Response>((_resolve, reject) => {
          partSignal?.addEventListener(
            'abort',
            () => reject(new DOMException('The operation was aborted.', 'AbortError')),
            { once: true },
          );
        });
      }
      if (method === 'DELETE') {
        deletedUrls.push(url);
        return new Response(null, { status: 204 });
      }
      return jsonResponse({}, 404);
    }) as typeof fetch;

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
    const ticketZone = screen.getAllByText(/Drop files here/)[0].parentElement!;
    fireEvent.drop(ticketZone, {
      dataTransfer: {
        files: [new File([new Uint8Array(250)], 'stale.bin', { type: 'application/octet-stream' })],
      },
    });
    await waitFor(() => expect(partSignal).toBeDefined());

    rerender(view({ ...ticket, id: 'other-ticket', ticket_key: 'INC-43' } as TicketRecord));
    expect(partSignal?.aborted).toBe(true);
    await waitFor(() => expect(deletedUrls).toEqual(['/api/v1/attachments/uploads/ops-upload-2']));
    expect(screen.queryByRole('list', { name: 'Attachment uploads' })).toBeNull();
    expect(screen.queryByText('stale.bin')).toBeNull();
  });

  it('reports validation errors returned by enqueue when dropping empty or oversized files', async () => {
    renderDetail();
    const ticketZone = (await screen.findAllByText(/Drop files here/))[0].parentElement!;
    fireEvent.drop(ticketZone, {
      dataTransfer: {
        files: [
          new File([], 'empty.txt', { type: 'text/plain' }),
          new File([new Uint8Array(1024 * 1024 + 1)], 'too-big.bin'),
        ],
      },
    });

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('empty.txt');
    expect(alert.textContent).toContain('too-big.bin');
    expect(uploads).toHaveLength(0);
  });

  it('does not enqueue staged comment files or clear the next ticket draft when switching tickets while posting a comment', async () => {
    let resolveExecute!: () => void;
    const execute = vi.fn(
      () =>
        new Promise<{
          rowsAffected: number;
          insertId: undefined;
          rows: { _array: unknown[]; length: number; item: () => undefined };
        }>((resolve) => {
          resolveExecute = () =>
            resolve({
              rowsAffected: 1,
              insertId: undefined,
              rows: { _array: [], length: 0, item: () => undefined },
            });
        }),
    );
    const db = { execute } as unknown as CommonPowerSyncDatabase;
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
    const pickers = await screen.findAllByLabelText('Attach files');
    fireEvent.change(pickers[1], {
      target: { files: [new File(['secret'], 'secret.log', { type: 'text/plain' })] },
    });
    fireEvent.change(screen.getByLabelText('New Comment'), { target: { value: 'Ticket A note' } });
    fireEvent.click(screen.getByRole('button', { name: 'Post Comment' }));

    await waitFor(() => expect(execute).toHaveBeenCalledTimes(1));

    rerender(view({ ...ticket, id: 'other-ticket', ticket_key: 'INC-43' } as TicketRecord));
    const nextPickers = await screen.findAllByLabelText('Attach files');
    fireEvent.change(nextPickers[1], {
      target: { files: [new File(['other'], 'other.log', { type: 'text/plain' })] },
    });
    fireEvent.change(screen.getByLabelText('New Comment'), { target: { value: 'Ticket B draft' } });

    await act(async () => {
      resolveExecute();
      await Promise.resolve();
    });

    expect(uploads).toHaveLength(0);
    expect((globalThis.fetch as ReturnType<typeof vi.fn>).mock.calls.some(([input]) => {
      const url = typeof input === 'string' ? input : input.toString();
      return url.includes('/attachments');
    })).toBe(false);
    expect((screen.getByLabelText('New Comment') as HTMLTextAreaElement).value).toBe('Ticket B draft');
    const stagedList = screen.getByRole('list', { name: 'Files to attach' });
    expect(within(stagedList).getByText('other.log')).toBeTruthy();
    expect(within(stagedList).queryByText('secret.log')).toBeNull();
  });
});
