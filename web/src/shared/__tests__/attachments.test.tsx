import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Progress } from '@/components/ui/progress';
import { PortalTicketDetail } from '../../portal/PortalTicketDetail';
import {
  AttachmentDropzone,
  AttachmentList,
  AttachmentUploadList,
  filesFromClipboard,
  formatFileSize,
  sanitizeDisplayFilename,
  uploadAttachments,
  useAttachmentUploadQueue,
} from '../Attachments';
import * as api from '../api';
import { applyAuthSession, clearAuthSession } from '../api';
import type {
  AttachmentSettings,
  TicketAttachmentRecord,
  TicketRecord,
  UploadSessionResponse,
} from '../types';
import { apiEnvelope, emptyTicketList, jsonResponse, pageOf } from '@/test-utils/apiResponse';

/** Signed-in requester who owns the fixture tickets. */
const REQUESTER_ID = 'r1';

function makeAttachment(overrides: Partial<TicketAttachmentRecord> = {}): TicketAttachmentRecord {
  return {
    id: '01950000-0000-7000-8000-00000000a001',
    ticket_id: '01950000-0000-7000-8000-000000000101',
    comment_id: null,
    uploaded_by: '01950000-0000-7000-8000-000000000010',
    visibility: 'public',
    filename: 'error.log',
    content_type: 'text/plain',
    size_bytes: 2048,
    sha256: 'abc',
    is_archived: false,
    created_at: '2026-12-05T08:00:00Z',
    ...overrides,
  };
}

function headerOf(init: RequestInit | undefined, name: string): string | null {
  return new Headers(init?.headers).get(name);
}

beforeEach(() => {
  applyAuthSession({
    access_token: 'test-token',
    token_type: 'Bearer',
    expires_in: 900,
    user: { id: 'r1', display_name: 'Alice', email: 'alice@example.com', role: 'requester', avatar_style: 'emblem' },
    attachments: { enabled: true, max_bytes: 1024, part_bytes: 512, single_upload_max_bytes: 1024 },
  });
  URL.createObjectURL = vi.fn(() => 'blob:mock-url');
  URL.revokeObjectURL = vi.fn();
});

afterEach(() => {
  cleanup();
  clearAuthSession();
  vi.restoreAllMocks();
});

describe('attachment helpers', () => {
  it('formats sizes and names clipboard screenshots', () => {
    expect(formatFileSize(512)).toBe('512 B');
    expect(formatFileSize(2048)).toBe('2.0 KB');
    expect(formatFileSize(25 * 1024 * 1024)).toBe('25 MB');

    const pasted = filesFromClipboard({
      clipboardData: {
        files: [new File(['x'], 'image.png', { type: 'image/png' }), new File(['y'], 'notes.txt')],
      },
    } as unknown as React.ClipboardEvent);
    expect(pasted[0].name).toMatch(/^screenshot-.*\.png$/);
    expect(pasted[0].type).toBe('image/png');
    expect(pasted[1].name).toBe('notes.txt');
  });

  it('strips Unicode bidirectional control characters from attachment filenames', () => {
    expect(sanitizeDisplayFilename('invoice\u202Efdp.docm')).toBe('invoicefdp.docm');
    expect(
      sanitizeDisplayFilename(
        'a\u061C\u200E\u200F\u202A\u202B\u202C\u202D\u202E\u2066\u2067\u2068\u2069b.txt',
      ),
    ).toBe('ab.txt');
    expect(sanitizeDisplayFilename('report-2026.pdf')).toBe('report-2026.pdf');
  });
});

describe('uploadAttachments', () => {
  it('skips oversized files, caps concurrency at 3, and reports per-file failures', async () => {
    let inFlight = 0;
    let maxInFlight = 0;
    globalThis.fetch = vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => {
      inFlight += 1;
      maxInFlight = Math.max(maxInFlight, inFlight);
      await new Promise((resolve) => setTimeout(resolve, 5));
      inFlight -= 1;
      const file = (init?.body as FormData).get('file') as File;
      return file.name === 'bad.txt'
        ? jsonResponse({ code: 'validation_error', message: 'blocked' }, 400)
        : jsonResponse(makeAttachment({ filename: file.name }), 201);
    }) as typeof fetch;
    const uploaded: string[] = [];
    const files = ['a', 'b', 'c', 'd', 'bad'].map((name) => new File(['x'], `${name}.txt`));

    const error = await uploadAttachments(
      '/api/v1/tickets/t1/attachments',
      [...files, new File(['abcdef'], 'big.bin')],
      3,
      { visibility: 'internal' },
      (record) => uploaded.push(record.filename),
    );

    expect(uploaded.sort()).toEqual(['a.txt', 'b.txt', 'c.txt', 'd.txt']);
    expect(maxInFlight).toBe(3);
    expect(error).toBe('big.bin exceeds the 3 B limit. Unable to upload bad.txt: blocked.');
  });
});

describe('AttachmentList', () => {
  it('renders badges, downloads with the bearer token, and confirms removal', async () => {
    const fetchMock = vi.fn(async (url: string) =>
      url.endsWith('/download-link')
        ? jsonResponse({ url: '/api/v1/attachments/download?token=dl-token' })
        : new Response(new Blob(['png-bytes'])),
    );
    globalThis.fetch = fetchMock as unknown as typeof fetch;
    const onRemove = vi.fn(async () => undefined);
    const attachments = [
      makeAttachment({ visibility: 'internal' }),
      makeAttachment({
        id: '01950000-0000-7000-8000-00000000a002',
        filename: 'shot.png',
        content_type: 'image/png',
      }),
    ];

    render(
      <AttachmentList
        attachments={attachments}
        downloadUrl={(item) => `/api/v1/attachments/${item.id}/download`}
        showVisibility={true}
        onRemove={onRemove}
      />,
    );

    const list = screen.getByRole('list', { name: 'Attachments' });
    expect(within(list).getByText('Internal')).toBeTruthy();
    expect(within(list).getByText('Public')).toBeTruthy();
    expect(within(list).getAllByText('2.0 KB')).toHaveLength(2);

    // The image thumbnail is fetched with the bearer token and shown through a blob URL.
    await waitFor(() => expect(list.querySelector('img')?.getAttribute('src')).toBe('blob:mock-url'));
    const [thumbUrl, thumbInit] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(thumbUrl).toBe('/api/v1/attachments/01950000-0000-7000-8000-00000000a002/download');
    expect(headerOf(thumbInit, 'Authorization')).toBe('Bearer test-token');

    const anchorClick = vi
      .spyOn(HTMLAnchorElement.prototype, 'click')
      .mockImplementation(function (this: HTMLAnchorElement) {
        expect(this.download).toBe('error.log');
        // The browser streams the file itself; no Blob of the whole file is built.
        expect(this.href).toMatch(/\/api\/v1\/attachments\/download\?token=dl-token$/);
      });
    fireEvent.click(screen.getByRole('button', { name: 'Download error.log' }));
    await waitFor(() => expect(anchorClick).toHaveBeenCalledTimes(1));
    const [linkUrl, linkInit] = fetchMock.mock.calls.at(-1) as unknown as [string, RequestInit];
    expect(linkUrl).toBe('/api/v1/attachments/01950000-0000-7000-8000-00000000a001/download-link');
    expect(linkInit.method).toBe('POST');
    expect(headerOf(linkInit, 'Authorization')).toBe('Bearer test-token');

    fireEvent.click(screen.getByRole('button', { name: 'Remove error.log' }));
    const dialog = await screen.findByRole('alertdialog');
    expect(within(dialog).getByText(/permanently deleted/)).toBeTruthy();
    await act(async () => {
      fireEvent.click(within(dialog).getByRole('button', { name: 'Remove' }));
    });
    expect(onRemove).toHaveBeenCalledWith(attachments[0]);
  });

  it('defers thumbnail fetches until an image attachment enters the viewport', async () => {
    const observed = new Set<Element>();
    let observerCallback: IntersectionObserverCallback | null = null;
    const disconnect = vi.fn();
    const originalIO = globalThis.IntersectionObserver;

    class MockIntersectionObserver implements IntersectionObserver {
      readonly root = null;
      readonly rootMargin = '0px';
      readonly thresholds = [0];

      constructor(cb: IntersectionObserverCallback) {
        observerCallback = cb;
      }

      observe(target: Element) {
        observed.add(target);
      }

      unobserve(target: Element) {
        observed.delete(target);
      }

      disconnect() {
        observed.clear();
        disconnect();
      }

      takeRecords(): IntersectionObserverEntry[] {
        return [];
      }
    }

    globalThis.IntersectionObserver = MockIntersectionObserver;
    try {
      const fetchMock = vi.fn(async () => new Response(new Blob(['png-bytes'])));
      globalThis.fetch = fetchMock as typeof fetch;
      const attachments = [
        makeAttachment({
          id: '01950000-0000-7000-8000-00000000a010',
          filename: 'visible.png',
          content_type: 'image/png',
        }),
        makeAttachment({
          id: '01950000-0000-7000-8000-00000000a011',
          filename: 'offscreen.png',
          content_type: 'image/png',
        }),
        makeAttachment({
          id: '01950000-0000-7000-8000-00000000a012',
          filename: 'notes.txt',
          content_type: 'text/plain',
        }),
      ];

      const { unmount } = render(
        <AttachmentList
          attachments={attachments}
          downloadUrl={(item) => `/api/v1/attachments/${item.id}/download`}
        />,
      );

      // Non-image rows are not observed, and neither off-screen image is fetched yet.
      expect(observed.size).toBe(2);
      expect(fetchMock).not.toHaveBeenCalled();

      const visibleRow = document.querySelector(
        '[data-attachment-id="01950000-0000-7000-8000-00000000a010"]',
      )!;
      const offscreenRow = document.querySelector(
        '[data-attachment-id="01950000-0000-7000-8000-00000000a011"]',
      )!;

      act(() => {
        observerCallback!(
          [
            { target: visibleRow, isIntersecting: true } as IntersectionObserverEntry,
            { target: offscreenRow, isIntersecting: false } as IntersectionObserverEntry,
          ],
          {} as IntersectionObserver,
        );
      });

      await waitFor(() => expect(visibleRow.querySelector('img')?.getAttribute('src')).toBe('blob:mock-url'));
      expect(fetchMock).toHaveBeenCalledTimes(1);
      expect(fetchMock).toHaveBeenCalledWith(
        '/api/v1/attachments/01950000-0000-7000-8000-00000000a010/download',
        expect.anything(),
      );
      expect(offscreenRow.querySelector('img')).toBeNull();
      expect(observed.has(visibleRow)).toBe(false);
      expect(observed.has(offscreenRow)).toBe(true);

      // Unmounting cleans up the remaining observer entry without fetching the offscreen image.
      unmount();
      expect(observed.size).toBe(0);
      expect(disconnect).toHaveBeenCalled();
      expect(fetchMock).toHaveBeenCalledTimes(1);
    } finally {
      globalThis.IntersectionObserver = originalIO;
    }
  });

  it('renders nothing for an empty list and hides visibility badges by default', () => {
    const { container } = render(
      <AttachmentList attachments={[]} downloadUrl={() => '/unused'} />,
    );
    expect(container.innerHTML).toBe('');

    render(<AttachmentList attachments={[makeAttachment()]} downloadUrl={() => '/x'} />);
    expect(screen.queryByText('Public')).toBeNull();
  });

  it('strips bidi control characters and wraps displayed filenames in <bdi>', async () => {
    globalThis.fetch = vi.fn(async () =>
      jsonResponse({ url: '/api/v1/attachments/download?token=dl-bidi' }),
    ) as unknown as typeof fetch;

    const spoofed = makeAttachment({
      id: '01950000-0000-7000-8000-00000000a099',
      filename: 'invoice\u202Efdp.docm',
      content_type: 'application/octet-stream',
    });
    const onRemove = vi.fn(async () => undefined);

    const { container } = render(
      <AttachmentList
        attachments={[spoofed]}
        downloadUrl={(item) => `/api/v1/attachments/${item.id}/download`}
        onRemove={onRemove}
      />,
    );

    const bdi = container.querySelector('bdi');
    expect(bdi).not.toBeNull();
    expect(bdi?.textContent).toBe('invoicefdp.docm');
    expect(bdi?.parentElement?.getAttribute('title')).toBe('invoicefdp.docm');

    const anchorClick = vi
      .spyOn(HTMLAnchorElement.prototype, 'click')
      .mockImplementation(function (this: HTMLAnchorElement) {
        expect(this.download).toBe('invoicefdp.docm');
      });
    fireEvent.click(screen.getByRole('button', { name: 'Download invoicefdp.docm' }));
    await waitFor(() => expect(anchorClick).toHaveBeenCalledTimes(1));

    fireEvent.click(screen.getByRole('button', { name: 'Remove invoicefdp.docm' }));
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog.querySelector('bdi')?.textContent).toBe('invoicefdp.docm');
  });
});

describe('AttachmentDropzone', () => {
  it('forwards picked and dropped files', () => {
    const onFiles = vi.fn();
    render(<AttachmentDropzone onFiles={onFiles} />);
    const file = new File(['a'], 'a.txt');

    fireEvent.change(screen.getByLabelText('Attach files'), { target: { files: [file] } });
    expect(onFiles).toHaveBeenLastCalledWith([file]);

    const zone = screen.getByText(/Drop files here/).parentElement!;
    fireEvent.drop(zone, { dataTransfer: { files: [file] } });
    expect(onFiles).toHaveBeenCalledTimes(2);
  });
});

describe('PortalTicketDetail attachments', () => {
  it('drops an upload that finishes after the requester opened another ticket', async () => {
    const makeTicket = (id: string) =>
      ({
        id,
        ticket_key: id.toUpperCase(),
        ticket_type: 'inquiry',
        title: `Ticket ${id}`,
        description: '',
        status: 'new',
        priority: 'medium',
        requester_id: 'r1',
        requester_email: 'alice@example.com',
        requester_name: 'Alice',
        assignee_id: null,
        details: {},
        version: 1,
        is_archived: false,
        created_at: '2026-12-05T08:00:00Z',
        updated_at: '2026-12-05T08:00:00Z',
        closed_at: null,
      }) as TicketRecord;
    let finishUpload: ((res: Response) => void) | null = null;
    globalThis.fetch = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return Promise.resolve(emptyList);
      if (init?.method === 'POST') {
        return new Promise<Response>((resolve) => {
          finishUpload = resolve;
        });
      }
      if (url.includes('/participants?')) {
        return Promise.resolve(jsonResponse({ items: [] }));
      }
      const id = url.split('/').at(-1)!;
      return Promise.resolve(jsonResponse({ ticket: makeTicket(id) }));
    }) as typeof fetch;

    const { rerender } = render(<PortalTicketDetail currentUserId={REQUESTER_ID} ticketId="t1" onBack={vi.fn()} />);
    fireEvent.change(await screen.findByLabelText('Attach files'), {
      target: { files: [new File(['a'], 'late.txt')] },
    });
    await waitFor(() => expect(finishUpload).not.toBeNull());

    rerender(<PortalTicketDetail currentUserId={REQUESTER_ID} ticketId="t2" onBack={vi.fn()} />);
    expect(await screen.findByText('Ticket t2')).toBeTruthy();
    await act(async () => {
      finishUpload!(jsonResponse(makeAttachment({ ticket_id: 't1', filename: 'late.txt' }), 201));
    });

    expect(screen.queryByText('late.txt')).toBeNull();
    expect(screen.getByRole('button', { name: 'Attach files' })).toHaveProperty('disabled', false);
  });

  it('lists attachments and uploads through the portal endpoint', async () => {
    const ticket: TicketRecord = {
      id: 't1',
      ticket_key: 'INQ-1',
      ticket_type: 'inquiry',
      title: 'VPN down',
      description: 'Cannot connect',
      status: 'new',
      priority: 'medium',
      requester_id: 'r1',
      requester_email: 'alice@example.com',
      requester_name: 'Alice',
      assignee_id: null,
      details: {},
      version: 1,
      is_archived: false,
      created_at: '2026-12-05T08:00:00Z',
      updated_at: '2026-12-05T08:00:00Z',
      closed_at: null,
    } as TicketRecord;
    const uploads: FormData[] = [];
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      // The server only ever returns public attachments to requesters.
      if (url.startsWith('/api/v1/portal/tickets/t1/attachments?')) {
        return jsonResponse(pageOf([makeAttachment({ filename: 'public.txt' })]));
      }
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      if (url === '/api/v1/portal/tickets/t1') {
        return jsonResponse({
          ticket,
        });
      }
      if (url === '/api/v1/portal/tickets/t1/attachments' && init?.method === 'POST') {
        uploads.push(init.body as FormData);
        return jsonResponse(
          makeAttachment({ id: 'new-1', ticket_id: 't1', filename: 'photo.jpg' }),
          201,
        );
      }
      return jsonResponse({}, 404);
    }) as typeof fetch;

    render(<PortalTicketDetail currentUserId={REQUESTER_ID} ticketId="t1" onBack={vi.fn()} />);

    expect(await screen.findByText('public.txt')).toBeTruthy();
    expect(screen.queryByText('Public')).toBeNull();

    const picker = await screen.findByLabelText('Attach files');
    await act(async () => {
      fireEvent.change(picker, {
        target: { files: [new File(['jpg'], 'photo.jpg', { type: 'image/jpeg' })] },
      });
    });

    expect(await screen.findByText('photo.jpg')).toBeTruthy();
    expect(uploads).toHaveLength(1);
    expect((uploads[0].get('file') as File).name).toBe('photo.jpg');
    expect(uploads[0].get('visibility')).toBeNull();

    // Oversized files are rejected client-side without a request.
    await act(async () => {
      fireEvent.change(picker, { target: { files: [new File(['x'.repeat(2048)], 'big.zip')] } });
    });
    expect(await screen.findByText('big.zip exceeds the 1.0 KB limit.')).toBeTruthy();
    expect(uploads).toHaveLength(1);
  });

  it('uploads large files via portal multipart endpoints, shows progress, and appends on completion', async () => {
    applyAuthSession({
      access_token: 'test-token',
      token_type: 'Bearer',
      expires_in: 900,
      user: { id: 'r1', display_name: 'Alice', email: 'alice@example.com', role: 'requester', avatar_style: 'emblem' },
      attachments: {
        enabled: true,
        max_bytes: 500,
        part_bytes: 100,
        single_upload_max_bytes: 100,
      },
    });
    const ticket: TicketRecord = {
      id: 't1',
      ticket_key: 'INQ-1',
      ticket_type: 'inquiry',
      title: 'VPN down',
      description: 'Cannot connect',
      status: 'new',
      priority: 'medium',
      requester_id: 'r1',
      requester_email: 'alice@example.com',
      requester_name: 'Alice',
      assignee_id: null,
      details: {},
      version: 1,
      is_archived: false,
      created_at: '2026-12-05T08:00:00Z',
      updated_at: '2026-12-05T08:00:00Z',
      closed_at: null,
    } as TicketRecord;
    const calls: string[] = [];
    const partDeferreds: Array<() => void> = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const emptyList = emptyTicketList(url, init);
      if (emptyList) return emptyList;
      const method = init?.method ?? 'GET';
      calls.push(`${method} ${url}`);

      if (method === 'GET' && url === '/api/v1/portal/tickets/t1') {
        return jsonResponse({ ticket });
      }
      if (method === 'GET' && url === '/api/v1/portal/tickets/t1/participants?limit=1000&offset=0') {
        return jsonResponse({ items: [] });
      }
      if (method === 'POST' && url === '/api/v1/portal/tickets/t1/attachments/uploads') {
        expect(JSON.parse(String(init?.body))).toEqual({
          filename: 'bundle.tar.gz',
          content_type: 'application/gzip',
          size_bytes: 250,
        });
        return jsonResponse(
          makeUploadSession({
            upload_id: 'portal-upload-1',
            ticket_id: 't1',
            filename: 'bundle.tar.gz',
            content_type: 'application/gzip',
            size_bytes: 250,
            part_size_bytes: 100,
            total_parts: 3,
            next_part_number: 1,
            uploaded_bytes: 0,
          }),
          201,
        );
      }
      const partMatch = url.match(/\/api\/v1\/portal\/attachments\/uploads\/portal-upload-1\/parts\/(\d+)$/);
      if (method === 'PUT' && partMatch) {
        const partNumber = Number(partMatch[1]);
        await new Promise<void>((resolve) => {
          partDeferreds.push(resolve);
        });
        return jsonResponse(
          makeUploadSession({
            upload_id: 'portal-upload-1',
            ticket_id: 't1',
            filename: 'bundle.tar.gz',
            content_type: 'application/gzip',
            size_bytes: 250,
            part_size_bytes: 100,
            total_parts: 3,
            next_part_number: partNumber + 1,
            uploaded_bytes: Math.min(partNumber * 100, 250),
          }),
        );
      }
      if (method === 'POST' && url === '/api/v1/portal/attachments/uploads/portal-upload-1/complete') {
        return jsonResponse(
          makeAttachment({
            id: 'portal-att-1',
            ticket_id: 't1',
            filename: 'bundle.tar.gz',
            content_type: 'application/gzip',
            size_bytes: 250,
          }),
          201,
        );
      }
      return jsonResponse({}, 404);
    }) as typeof fetch;

    render(<PortalTicketDetail currentUserId={REQUESTER_ID} ticketId="t1" onBack={vi.fn()} />);

    const picker = await screen.findByLabelText('Attach files');
    fireEvent.change(picker, {
      target: {
        files: [new File([new Uint8Array(250)], 'bundle.tar.gz', { type: 'application/gzip' })],
      },
    });

    await waitFor(() => expect(partDeferreds).toHaveLength(1));
    const queueList = screen.getByRole('list', { name: 'Attachment uploads' });
    expect(within(queueList).getByText('bundle.tar.gz')).toBeTruthy();
    expect(within(queueList).getByText('0 B / 250 B')).toBeTruthy();

    await act(async () => {
      partDeferreds[0]();
    });
    await waitFor(() => expect(partDeferreds).toHaveLength(2));
    expect(within(queueList).getByText('100 B / 250 B')).toBeTruthy();
    expect(within(queueList).getByRole('progressbar').getAttribute('aria-valuenow')).toBe('40');

    await act(async () => {
      partDeferreds[1]();
    });
    await waitFor(() => expect(partDeferreds).toHaveLength(3));
    expect(within(queueList).getByText('200 B / 250 B')).toBeTruthy();
    expect(within(queueList).getByRole('progressbar').getAttribute('aria-valuenow')).toBe('80');

    await act(async () => {
      partDeferreds[2]();
    });

    const attachmentsList = await screen.findByRole('list', { name: 'Attachments' });
    expect(within(attachmentsList).getByText('bundle.tar.gz')).toBeTruthy();
    expect(screen.queryByRole('list', { name: 'Attachment uploads' })).toBeNull();
    expect(calls).toEqual([
      'GET /api/v1/portal/tickets/t1',
      'GET /api/v1/portal/tickets/t1/participants?limit=1000&offset=0',
      'POST /api/v1/portal/tickets/t1/attachments/uploads',
      'PUT /api/v1/portal/attachments/uploads/portal-upload-1/parts/1',
      'PUT /api/v1/portal/attachments/uploads/portal-upload-1/parts/2',
      'PUT /api/v1/portal/attachments/uploads/portal-upload-1/parts/3',
      'POST /api/v1/portal/attachments/uploads/portal-upload-1/complete',
    ]);
  });
});

function makeUploadSession(overrides: Partial<UploadSessionResponse> = {}): UploadSessionResponse {
  return {
    upload_id: 'upload-1',
    ticket_id: 't1',
    filename: 'bundle.tar.gz',
    content_type: 'application/gzip',
    size_bytes: 250,
    part_size_bytes: 100,
    total_parts: 3,
    next_part_number: 1,
    uploaded_bytes: 0,
    expires_at: '2026-12-19T17:00:00Z',
    ...overrides,
  };
}

interface UploadQueueHarnessProps {
  workspace?: 'ops' | 'portal';
  ticketId?: string | null;
  settings?: AttachmentSettings | null;
  onUploaded?: (record: TicketAttachmentRecord) => void;
  retryDelaysMs?: number[];
}

function UploadQueueHarness({
  workspace = 'ops',
  ticketId = 't1',
  settings = { enabled: true, max_bytes: 500, part_bytes: 100, single_upload_max_bytes: 100 },
  onUploaded = vi.fn(),
  retryDelaysMs = [0, 0],
}: UploadQueueHarnessProps) {
  const queue = useAttachmentUploadQueue({
    workspace,
    ticketId,
    settings,
    onUploaded,
    retryDelaysMs,
  });

  return (
    <div>
      <button
        type="button"
        onClick={() => {
          const message = queue.enqueue([new File([new Uint8Array(250)], 'bundle.tar.gz', { type: 'application/gzip' })], {
            visibility: 'internal',
          });
          if (message) {
            const el = document.getElementById('enqueue-error');
            if (el) el.textContent = message;
          }
        }}
      >
        Enqueue large
      </button>
      <button
        type="button"
        onClick={() => {
          const message = queue.enqueue(
            [
              new File(['ok'], 'small.txt', { type: 'text/plain' }),
              new File([], 'empty.txt', { type: 'text/plain' }),
              new File([new Uint8Array(600)], 'huge.bin', { type: 'application/octet-stream' }),
            ],
            { visibility: 'public' },
          );
          if (message) {
            const el = document.getElementById('enqueue-error');
            if (el) el.textContent = message;
          }
        }}
      >
        Enqueue mixed
      </button>
      <button
        type="button"
        onClick={() => {
          const message = queue.enqueue([
            new File([], 'empty.txt', { type: 'text/plain' }),
            new File([new Uint8Array(600)], 'huge.bin', { type: 'application/octet-stream' }),
          ]);
          if (message) {
            const el = document.getElementById('enqueue-error');
            if (el) el.textContent = message;
          }
        }}
      >
        Enqueue invalid
      </button>
      <div id="enqueue-error" data-testid="enqueue-error" />
      <div data-testid="uploading-flag">{String(queue.isUploading)}</div>
      <AttachmentUploadList
        tasks={queue.tasks}
        onResume={queue.resume}
        onCancel={queue.cancel}
      />
    </div>
  );
}

describe('Progress', () => {
  it('renders role="progressbar" with clamped aria-valuenow and no native progress element', () => {
    const { container, rerender } = render(<Progress value={42} aria-label="Upload progress" />);
    const bar = screen.getByRole('progressbar', { name: 'Upload progress' });
    expect(bar.getAttribute('aria-valuemin')).toBe('0');
    expect(bar.getAttribute('aria-valuemax')).toBe('100');
    expect(bar.getAttribute('aria-valuenow')).toBe('42');
    expect(container.querySelector('progress')).toBeNull();

    rerender(<Progress value={-15} aria-label="Upload progress" />);
    expect(screen.getByRole('progressbar').getAttribute('aria-valuenow')).toBe('0');

    rerender(<Progress value={140} aria-label="Upload progress" />);
    expect(screen.getByRole('progressbar').getAttribute('aria-valuenow')).toBe('100');
  });
});

describe('useAttachmentUploadQueue and AttachmentUploadList', () => {
  it('routes small files to single-POST and rejects zero-byte and oversized files with zero fetch calls', async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/tickets/t1/attachments' && init?.method === 'POST') {
        return jsonResponse(makeAttachment({ id: 'small-1', ticket_id: 't1', filename: 'small.txt', size_bytes: 2 }), 201);
      }
      return jsonResponse({}, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;
    const onUploaded = vi.fn();

    render(<UploadQueueHarness onUploaded={onUploaded} />);

    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Enqueue invalid' }));
    });
    expect(screen.getByTestId('enqueue-error').textContent).toContain('empty.txt');
    expect(screen.getByTestId('enqueue-error').textContent).toContain('huge.bin');
    expect(fetchMock).not.toHaveBeenCalled();

    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Enqueue mixed' }));
    });
    await waitFor(() => expect(onUploaded).toHaveBeenCalledTimes(1));
    expect(onUploaded.mock.calls[0][0].filename).toBe('small.txt');
    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/v1/tickets/t1/attachments');
    expect(init?.method).toBe('POST');
    expect(init?.body).toBeInstanceOf(FormData);
    expect(screen.queryByRole('list', { name: 'Attachment uploads' })).toBeNull();
  });

  it('uploads large files sequentially in multipart chunks, refreshes token per part, updates progress, and clears on complete', async () => {
    const ensureTokenSpy = vi.spyOn(api, 'ensureFreshToken');
    const calls: string[] = [];
    const partSizes: number[] = [];
    let partInFlight = 0;
    let maxPartInFlight = 0;
    const partDeferreds: Array<() => void> = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      calls.push(`${method} ${url}`);

      if (method === 'POST' && url === '/api/v1/tickets/t1/attachments/uploads') {
        expect(JSON.parse(String(init?.body))).toEqual({
          filename: 'bundle.tar.gz',
          content_type: 'application/gzip',
          size_bytes: 250,
          visibility: 'internal',
          comment_id: null,
        });
        return jsonResponse(makeUploadSession(), 201);
      }

      const partMatch = url.match(/\/api\/v1\/attachments\/uploads\/upload-1\/parts\/(\d+)$/);
      if (method === 'PUT' && partMatch) {
        const partNumber = Number(partMatch[1]);
        expect(headerOf(init, 'Content-Type')).toBe('application/octet-stream');
        expect(headerOf(init, 'Authorization')).toBe('Bearer test-token');
        const body = init?.body as Blob;
        partSizes.push(body.size);
        partInFlight += 1;
        maxPartInFlight = Math.max(maxPartInFlight, partInFlight);
        await new Promise<void>((resolve) => {
          partDeferreds.push(resolve);
        });
        partInFlight -= 1;
        const uploadedBytes = Math.min(partNumber * 100, 250);
        return jsonResponse(
          makeUploadSession({ next_part_number: partNumber + 1, uploaded_bytes: uploadedBytes }),
        );
      }

      if (method === 'POST' && url === '/api/v1/attachments/uploads/upload-1/complete') {
        return jsonResponse(
          makeAttachment({ id: 'upload-1', ticket_id: 't1', filename: 'bundle.tar.gz', size_bytes: 250 }),
          201,
        );
      }

      return jsonResponse({}, 404);
    }) as typeof fetch;

    const onUploaded = vi.fn();
    render(<UploadQueueHarness onUploaded={onUploaded} />);

    fireEvent.click(screen.getByRole('button', { name: 'Enqueue large' }));
    await waitFor(() => expect(partDeferreds).toHaveLength(1));
    expect(screen.getByTestId('uploading-flag').textContent).toBe('true');
    expect(screen.getByText('0 B / 250 B')).toBeTruthy();

    await act(async () => {
      partDeferreds[0]();
    });
    await waitFor(() => expect(partDeferreds).toHaveLength(2));
    expect(screen.getByText('100 B / 250 B')).toBeTruthy();
    expect(screen.getByRole('progressbar').getAttribute('aria-valuenow')).toBe('40');

    await act(async () => {
      partDeferreds[1]();
    });
    await waitFor(() => expect(partDeferreds).toHaveLength(3));
    expect(screen.getByText('200 B / 250 B')).toBeTruthy();
    expect(screen.getByRole('progressbar').getAttribute('aria-valuenow')).toBe('80');

    await act(async () => {
      partDeferreds[2]();
    });
    await waitFor(() => expect(onUploaded).toHaveBeenCalledTimes(1));
    expect(onUploaded.mock.calls[0][0].filename).toBe('bundle.tar.gz');
    expect(screen.queryByRole('list', { name: 'Attachment uploads' })).toBeNull();
    expect(screen.getByTestId('uploading-flag').textContent).toBe('false');
    expect(maxPartInFlight).toBe(1);
    expect(partSizes).toEqual([100, 100, 50]);
    expect(ensureTokenSpy).toHaveBeenCalledTimes(3);
    expect(calls).toEqual([
      'POST /api/v1/tickets/t1/attachments/uploads',
      'PUT /api/v1/attachments/uploads/upload-1/parts/1',
      'PUT /api/v1/attachments/uploads/upload-1/parts/2',
      'PUT /api/v1/attachments/uploads/upload-1/parts/3',
      'POST /api/v1/attachments/uploads/upload-1/complete',
    ]);
  });

  it('auto-retries transient failures, resyncs via GET, and skips already-committed part 2', async () => {
    const calls: string[] = [];
    let part2Attempts = 0;

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      calls.push(`${method} ${url}`);

      if (method === 'POST' && url === '/api/v1/tickets/t1/attachments/uploads') {
        return jsonResponse(makeUploadSession(), 201);
      }
      if (method === 'PUT' && url === '/api/v1/attachments/uploads/upload-1/parts/1') {
        return jsonResponse(makeUploadSession({ next_part_number: 2, uploaded_bytes: 100 }));
      }
      if (method === 'PUT' && url === '/api/v1/attachments/uploads/upload-1/parts/2') {
        part2Attempts += 1;
        return jsonResponse({ code: 'service_unavailable', message: 'busy' }, 503);
      }
      if (method === 'GET' && url === '/api/v1/attachments/uploads/upload-1') {
        return jsonResponse(makeUploadSession({ next_part_number: 3, uploaded_bytes: 200 }));
      }
      if (method === 'PUT' && url === '/api/v1/attachments/uploads/upload-1/parts/3') {
        return jsonResponse(makeUploadSession({ next_part_number: 4, uploaded_bytes: 250 }));
      }
      if (method === 'POST' && url === '/api/v1/attachments/uploads/upload-1/complete') {
        return jsonResponse(makeAttachment({ id: 'upload-1', ticket_id: 't1', filename: 'bundle.tar.gz', size_bytes: 250 }), 201);
      }
      return jsonResponse({}, 404);
    }) as typeof fetch;

    const onUploaded = vi.fn();
    render(<UploadQueueHarness onUploaded={onUploaded} retryDelaysMs={[0, 0]} />);

    fireEvent.click(screen.getByRole('button', { name: 'Enqueue large' }));
    await waitFor(() => expect(onUploaded).toHaveBeenCalledTimes(1));

    expect(part2Attempts).toBe(1);
    expect(calls).toEqual([
      'POST /api/v1/tickets/t1/attachments/uploads',
      'PUT /api/v1/attachments/uploads/upload-1/parts/1',
      'PUT /api/v1/attachments/uploads/upload-1/parts/2',
      'GET /api/v1/attachments/uploads/upload-1',
      'PUT /api/v1/attachments/uploads/upload-1/parts/3',
      'POST /api/v1/attachments/uploads/upload-1/complete',
    ]);
  });

  it('pauses after exhausting auto-retries without DELETE, then resumes via GET', async () => {
    const calls: string[] = [];
    let failPart2 = true;

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      calls.push(`${method} ${url}`);

      if (method === 'POST' && url === '/api/v1/tickets/t1/attachments/uploads') {
        return jsonResponse(makeUploadSession(), 201);
      }
      if (method === 'PUT' && url === '/api/v1/attachments/uploads/upload-1/parts/1') {
        return jsonResponse(makeUploadSession({ next_part_number: 2, uploaded_bytes: 100 }));
      }
      if (method === 'PUT' && url === '/api/v1/attachments/uploads/upload-1/parts/2') {
        if (failPart2) {
          throw new TypeError('Network dropped');
        }
        return jsonResponse(makeUploadSession({ next_part_number: 3, uploaded_bytes: 200 }));
      }
      if (method === 'GET' && url === '/api/v1/attachments/uploads/upload-1') {
        return jsonResponse(makeUploadSession({ next_part_number: 2, uploaded_bytes: 100 }));
      }
      if (method === 'PUT' && url === '/api/v1/attachments/uploads/upload-1/parts/3') {
        return jsonResponse(makeUploadSession({ next_part_number: 4, uploaded_bytes: 250 }));
      }
      if (method === 'POST' && url === '/api/v1/attachments/uploads/upload-1/complete') {
        return jsonResponse(makeAttachment({ id: 'upload-1', ticket_id: 't1', filename: 'bundle.tar.gz', size_bytes: 250 }), 201);
      }
      return jsonResponse({}, 404);
    }) as typeof fetch;

    const onUploaded = vi.fn();
    render(<UploadQueueHarness onUploaded={onUploaded} retryDelaysMs={[0, 0]} />);

    fireEvent.click(screen.getByRole('button', { name: 'Enqueue large' }));

    const resumeButton = await screen.findByRole('button', { name: /Resume/i });
    expect(screen.getByRole('button', { name: /Cancel/i })).toBeTruthy();
    expect(screen.getByRole('alert').textContent).toContain('Network dropped');
    expect(calls.some((call) => call.startsWith('DELETE '))).toBe(false);
    expect(calls.filter((call) => call.endsWith('/parts/2'))).toHaveLength(3);

    failPart2 = false;
    fireEvent.click(resumeButton);
    await waitFor(() => expect(onUploaded).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole('list', { name: 'Attachment uploads' })).toBeNull();
  });

  it('restarts transparently from part 1 when GET returns 404 on Resume', async () => {
    let sessionCount = 0;
    let failFirstSession = true;
    const calls: string[] = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      calls.push(`${method} ${url}`);

      if (method === 'POST' && url === '/api/v1/tickets/t1/attachments/uploads') {
        sessionCount += 1;
        return jsonResponse(makeUploadSession({ upload_id: `upload-${sessionCount}` }), 201);
      }
      if (method === 'GET' && url === '/api/v1/attachments/uploads/upload-1') {
        return jsonResponse({ code: 'not_found', message: 'expired' }, 404);
      }
      const partMatch = url.match(/\/api\/v1\/attachments\/uploads\/(upload-\d+)\/parts\/(\d+)$/);
      if (method === 'PUT' && partMatch) {
        const uploadId = partMatch[1];
        const partNumber = Number(partMatch[2]);
        if (uploadId === 'upload-1' && failFirstSession) {
          return jsonResponse({ code: 'service_unavailable', message: 'offline' }, 503);
        }
        return jsonResponse(
          makeUploadSession({
            upload_id: uploadId,
            next_part_number: partNumber + 1,
            uploaded_bytes: Math.min(partNumber * 100, 250),
          }),
        );
      }
      if (method === 'POST' && url === '/api/v1/attachments/uploads/upload-2/complete') {
        return jsonResponse(makeAttachment({ id: 'upload-2', ticket_id: 't1', filename: 'bundle.tar.gz', size_bytes: 250 }), 201);
      }
      return jsonResponse({}, 404);
    }) as typeof fetch;

    const onUploaded = vi.fn();
    render(<UploadQueueHarness onUploaded={onUploaded} retryDelaysMs={[]} />);

    fireEvent.click(screen.getByRole('button', { name: 'Enqueue large' }));
    const resumeButton = await screen.findByRole('button', { name: /Resume/i });

    failFirstSession = false;
    fireEvent.click(resumeButton);
    await waitFor(() => expect(onUploaded).toHaveBeenCalledTimes(1));

    expect(calls).toEqual([
      'POST /api/v1/tickets/t1/attachments/uploads',
      'PUT /api/v1/attachments/uploads/upload-1/parts/1',
      'GET /api/v1/attachments/uploads/upload-1',
      'POST /api/v1/tickets/t1/attachments/uploads',
      'PUT /api/v1/attachments/uploads/upload-2/parts/1',
      'PUT /api/v1/attachments/uploads/upload-2/parts/2',
      'PUT /api/v1/attachments/uploads/upload-2/parts/3',
      'POST /api/v1/attachments/uploads/upload-2/complete',
    ]);
  });

  it('retries POST /complete directly on 503 without calling GET or creating a new session', async () => {
    const calls: string[] = [];
    let completeAttempts = 0;

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      calls.push(`${method} ${url}`);

      if (method === 'POST' && url === '/api/v1/tickets/t1/attachments/uploads') {
        return jsonResponse(makeUploadSession(), 201);
      }
      const partMatch = url.match(/\/api\/v1\/attachments\/uploads\/upload-1\/parts\/(\d+)$/);
      if (method === 'PUT' && partMatch) {
        const partNumber = Number(partMatch[1]);
        return jsonResponse(
          makeUploadSession({
            next_part_number: partNumber + 1,
            uploaded_bytes: Math.min(partNumber * 100, 250),
          }),
        );
      }
      if (method === 'POST' && url === '/api/v1/attachments/uploads/upload-1/complete') {
        completeAttempts += 1;
        if (completeAttempts === 1) {
          return jsonResponse({ code: 'service_unavailable', message: 'busy' }, 503);
        }
        return jsonResponse(
          makeAttachment({ id: 'upload-1', ticket_id: 't1', filename: 'bundle.tar.gz', size_bytes: 250 }),
          201,
        );
      }
      return jsonResponse({}, 404);
    }) as typeof fetch;

    const onUploaded = vi.fn();
    render(<UploadQueueHarness onUploaded={onUploaded} retryDelaysMs={[0, 0]} />);

    fireEvent.click(screen.getByRole('button', { name: 'Enqueue large' }));
    await waitFor(() => expect(onUploaded).toHaveBeenCalledTimes(1));

    expect(completeAttempts).toBe(2);
    expect(calls.some((call) => call.startsWith('GET '))).toBe(false);
    expect(calls.filter((call) => call === 'POST /api/v1/tickets/t1/attachments/uploads')).toHaveLength(1);
    expect(calls).toEqual([
      'POST /api/v1/tickets/t1/attachments/uploads',
      'PUT /api/v1/attachments/uploads/upload-1/parts/1',
      'PUT /api/v1/attachments/uploads/upload-1/parts/2',
      'PUT /api/v1/attachments/uploads/upload-1/parts/3',
      'POST /api/v1/attachments/uploads/upload-1/complete',
      'POST /api/v1/attachments/uploads/upload-1/complete',
    ]);
  });

  it('calls POST /complete directly on manual Resume after complete exhausts auto-retries', async () => {
    const calls: string[] = [];
    let failComplete = true;

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      calls.push(`${method} ${url}`);

      if (method === 'POST' && url === '/api/v1/tickets/t1/attachments/uploads') {
        return jsonResponse(makeUploadSession(), 201);
      }
      const partMatch = url.match(/\/api\/v1\/attachments\/uploads\/upload-1\/parts\/(\d+)$/);
      if (method === 'PUT' && partMatch) {
        const partNumber = Number(partMatch[1]);
        return jsonResponse(
          makeUploadSession({
            next_part_number: partNumber + 1,
            uploaded_bytes: Math.min(partNumber * 100, 250),
          }),
        );
      }
      if (method === 'POST' && url === '/api/v1/attachments/uploads/upload-1/complete') {
        if (failComplete) {
          return jsonResponse({ code: 'service_unavailable', message: 'gateway timeout' }, 503);
        }
        return jsonResponse(
          makeAttachment({ id: 'upload-1', ticket_id: 't1', filename: 'bundle.tar.gz', size_bytes: 250 }),
          201,
        );
      }
      return jsonResponse({}, 404);
    }) as typeof fetch;

    const onUploaded = vi.fn();
    render(<UploadQueueHarness onUploaded={onUploaded} retryDelaysMs={[0]} />);

    fireEvent.click(screen.getByRole('button', { name: 'Enqueue large' }));
    const resumeButton = await screen.findByRole('button', { name: /Resume/i });
    expect(calls.some((call) => call.startsWith('DELETE '))).toBe(false);
    expect(calls.some((call) => call.startsWith('GET '))).toBe(false);

    failComplete = false;
    fireEvent.click(resumeButton);
    await waitFor(() => expect(onUploaded).toHaveBeenCalledTimes(1));

    expect(calls.some((call) => call.startsWith('GET '))).toBe(false);
    expect(calls.filter((call) => call === 'POST /api/v1/tickets/t1/attachments/uploads')).toHaveLength(1);
    expect(calls).toEqual([
      'POST /api/v1/tickets/t1/attachments/uploads',
      'PUT /api/v1/attachments/uploads/upload-1/parts/1',
      'PUT /api/v1/attachments/uploads/upload-1/parts/2',
      'PUT /api/v1/attachments/uploads/upload-1/parts/3',
      'POST /api/v1/attachments/uploads/upload-1/complete',
      'POST /api/v1/attachments/uploads/upload-1/complete',
      'POST /api/v1/attachments/uploads/upload-1/complete',
    ]);
  });

  it('restarts from part 1 when POST /complete returns 404', async () => {
    let sessionCount = 0;
    const calls: string[] = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      calls.push(`${method} ${url}`);

      if (method === 'POST' && url === '/api/v1/tickets/t1/attachments/uploads') {
        sessionCount += 1;
        return jsonResponse(makeUploadSession({ upload_id: `upload-${sessionCount}` }), 201);
      }
      const partMatch = url.match(/\/api\/v1\/attachments\/uploads\/(upload-\d+)\/parts\/(\d+)$/);
      if (method === 'PUT' && partMatch) {
        const uploadId = partMatch[1];
        const partNumber = Number(partMatch[2]);
        return jsonResponse(
          makeUploadSession({
            upload_id: uploadId,
            next_part_number: partNumber + 1,
            uploaded_bytes: Math.min(partNumber * 100, 250),
          }),
        );
      }
      if (method === 'POST' && url === '/api/v1/attachments/uploads/upload-1/complete') {
        return jsonResponse({ code: 'not_found', message: 'expired' }, 404);
      }
      if (method === 'POST' && url === '/api/v1/attachments/uploads/upload-2/complete') {
        return jsonResponse(
          makeAttachment({ id: 'upload-2', ticket_id: 't1', filename: 'bundle.tar.gz', size_bytes: 250 }),
          201,
        );
      }
      return jsonResponse({}, 404);
    }) as typeof fetch;

    const onUploaded = vi.fn();
    render(<UploadQueueHarness onUploaded={onUploaded} retryDelaysMs={[0, 0]} />);

    fireEvent.click(screen.getByRole('button', { name: 'Enqueue large' }));
    await waitFor(() => expect(onUploaded).toHaveBeenCalledTimes(1));

    expect(calls.some((call) => call.startsWith('GET '))).toBe(false);
    expect(calls.filter((call) => call === 'POST /api/v1/tickets/t1/attachments/uploads')).toHaveLength(2);
    expect(onUploaded.mock.calls[0][0].id).toBe('upload-2');
  });

  it('caps automatic 404 session restarts and pauses the task as resumable', async () => {
    let sessionCount = 0;
    const calls: string[] = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      calls.push(`${method} ${url}`);

      if (method === 'POST' && url === '/api/v1/tickets/t1/attachments/uploads') {
        sessionCount += 1;
        return jsonResponse(makeUploadSession({ upload_id: `upload-${sessionCount}` }), 201);
      }
      if (method === 'PUT' && url.includes('/parts/1')) {
        return jsonResponse({ code: 'service_unavailable', message: 'offline' }, 503);
      }
      if (method === 'GET' && url.startsWith('/api/v1/attachments/uploads/')) {
        return jsonResponse({ code: 'not_found', message: 'expired' }, 404);
      }
      return jsonResponse({}, 404);
    }) as typeof fetch;

    const onUploaded = vi.fn();
    render(<UploadQueueHarness onUploaded={onUploaded} retryDelaysMs={[0, 0]} />);

    fireEvent.click(screen.getByRole('button', { name: 'Enqueue large' }));

    const resumeButton = await screen.findByRole('button', { name: /Resume/i });
    expect(resumeButton).toBeTruthy();
    expect(screen.getByRole('alert').textContent).toContain('upload session expired repeatedly');
    // 1 initial session + MAX_SESSION_RESTARTS (2) restarts = 3 total sessions.
    expect(sessionCount).toBe(3);
    expect(calls.filter((call) => call === 'POST /api/v1/tickets/t1/attachments/uploads')).toHaveLength(3);
    expect(calls.filter((call) => call.startsWith('GET '))).toHaveLength(3);
    expect(onUploaded).not.toHaveBeenCalled();
    expect(screen.getByTestId('uploading-flag').textContent).toBe('false');
  });

  it('aborts the active AbortSignal, sends DELETE, and removes the task on Cancel', async () => {
    let partSignal: AbortSignal | undefined;
    let deleteCalled = false;

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';

      if (method === 'POST' && url === '/api/v1/tickets/t1/attachments/uploads') {
        return jsonResponse(makeUploadSession(), 201);
      }
      if (method === 'PUT' && url === '/api/v1/attachments/uploads/upload-1/parts/1') {
        partSignal = init?.signal ?? undefined;
        return new Promise<Response>((_resolve, reject) => {
          partSignal?.addEventListener(
            'abort',
            () => reject(new DOMException('The operation was aborted.', 'AbortError')),
            { once: true },
          );
        });
      }
      if (method === 'DELETE' && url === '/api/v1/attachments/uploads/upload-1') {
        deleteCalled = true;
        return new Response(null, { status: 204 });
      }
      return jsonResponse({}, 404);
    }) as typeof fetch;

    render(<UploadQueueHarness />);
    fireEvent.click(screen.getByRole('button', { name: 'Enqueue large' }));
    await waitFor(() => expect(partSignal).toBeDefined());

    fireEvent.click(screen.getByRole('button', { name: /Cancel/i }));

    expect(partSignal?.aborted).toBe(true);
    await waitFor(() => expect(deleteCalled).toBe(true));
    expect(screen.queryByRole('list', { name: 'Attachment uploads' })).toBeNull();
  });

  it('fails immediately without retrying on non-retryable 400 errors', async () => {
    const calls: string[] = [];
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      calls.push(`${method} ${url}`);

      if (method === 'POST' && url === '/api/v1/tickets/t1/attachments/uploads') {
        return jsonResponse(makeUploadSession(), 201);
      }
      if (method === 'PUT' && url === '/api/v1/attachments/uploads/upload-1/parts/1') {
        return jsonResponse({ code: 'validation_error', message: 'blocked file type' }, 400);
      }
      if (method === 'DELETE' && url === '/api/v1/attachments/uploads/upload-1') {
        return new Response(null, { status: 204 });
      }
      return jsonResponse({}, 404);
    }) as typeof fetch;

    render(<UploadQueueHarness retryDelaysMs={[0, 0]} />);
    fireEvent.click(screen.getByRole('button', { name: 'Enqueue large' }));

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('blocked file type');
    expect(screen.queryByRole('button', { name: /Resume/i })).toBeNull();
    expect(screen.getByRole('button', { name: /Cancel/i })).toBeTruthy();
    expect(calls).toEqual([
      'POST /api/v1/tickets/t1/attachments/uploads',
      'PUT /api/v1/attachments/uploads/upload-1/parts/1',
      'DELETE /api/v1/attachments/uploads/upload-1',
    ]);
  });

  it('aborts and sends best-effort DELETE when ticketId changes or component unmounts', async () => {
    let partSignal: AbortSignal | undefined;
    const deleted: string[] = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';

      if (method === 'POST' && url === '/api/v1/tickets/t1/attachments/uploads') {
        return jsonResponse(makeUploadSession(), 201);
      }
      if (method === 'PUT' && url === '/api/v1/attachments/uploads/upload-1/parts/1') {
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
        deleted.push(url);
        return new Response(null, { status: 204 });
      }
      return jsonResponse({}, 404);
    }) as typeof fetch;

    const { rerender } = render(<UploadQueueHarness ticketId="t1" />);
    fireEvent.click(screen.getByRole('button', { name: 'Enqueue large' }));
    await waitFor(() => expect(partSignal).toBeDefined());

    rerender(<UploadQueueHarness ticketId="t2" />);
    expect(partSignal?.aborted).toBe(true);
    await waitFor(() => expect(deleted).toEqual(['/api/v1/attachments/uploads/upload-1']));
    expect(screen.queryByRole('list', { name: 'Attachment uploads' })).toBeNull();
  });

  it('does not deliver a t1 upload completion to t2 onUploaded during a ticketId switch', async () => {
    let resolveSingle!: (res: Response) => void;
    let resolveComplete!: (res: Response) => void;

    // Synchronous-body stand-in for `jsonResponse` so resolution stays within a few microtasks.
    const fastJsonResponse = (body: unknown, status = 200): Response => {
      const envelope = apiEnvelope(body, status);
      return {
        ok: status >= 200 && status < 300,
        status,
        statusText: '',
        headers: new Headers({ 'Content-Type': 'application/json' }),
        text: () => Promise.resolve(JSON.stringify(envelope)),
        json: () => Promise.resolve(envelope),
      } as unknown as Response;
    };

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';

      if (method === 'POST' && url === '/api/v1/tickets/t1/attachments') {
        return new Promise<Response>((resolve) => {
          resolveSingle = resolve;
        });
      }
      if (method === 'POST' && url === '/api/v1/tickets/t1/attachments/uploads') {
        return fastJsonResponse(makeUploadSession(), 201);
      }
      if (method === 'PUT' && url === '/api/v1/attachments/uploads/upload-1/parts/1') {
        return fastJsonResponse(makeUploadSession({ total_parts: 1, next_part_number: 2, uploaded_bytes: 250 }));
      }
      if (method === 'POST' && url === '/api/v1/attachments/uploads/upload-1/complete') {
        return new Promise<Response>((resolve) => {
          resolveComplete = resolve;
        });
      }
      if (method === 'DELETE') {
        return new Response(null, { status: 204 });
      }
      return fastJsonResponse({}, 404);
    }) as typeof fetch;

    const drainMicrotasks = async () => {
      for (let i = 0; i < 30; i += 1) {
        await Promise.resolve();
      }
    };

    const runSwitchRace = async (
      settings: AttachmentSettings,
      waitReady: () => boolean,
      resolvePending: () => void,
    ) => {
      const container = document.createElement('div');
      document.body.appendChild(container);
      const root = createRoot(container);
      const onUploadedT1 = vi.fn();
      const onUploadedT2 = vi.fn();
      try {
        await act(async () => {
          root.render(<UploadQueueHarness ticketId="t1" settings={settings} onUploaded={onUploadedT1} />);
        });
        const enqueueButton = within(container).getByRole('button', { name: 'Enqueue large' });
        await act(async () => {
          fireEvent.click(enqueueButton);
        });
        await waitFor(() => expect(waitReady()).toBe(true));

        // Trigger a normal (non-flushSync) t2 render so t2 commits on React's render turn and
        // schedules passive useEffect cleanup for a later macrotask turn. Wait for t2's render
        // function to run, then resolve t1's fetch in microtasks before passive effects flush.
        const prevActEnv = (globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT;
        (globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = false;
        try {
          let t2RenderedResolve!: () => void;
          const t2Rendered = new Promise<void>((resolve) => {
            t2RenderedResolve = resolve;
          });
          function RenderSignal() {
            t2RenderedResolve();
            return null;
          }
          root.render(
            <>
              <UploadQueueHarness ticketId="t2" settings={settings} onUploaded={onUploadedT2} />
              <RenderSignal />
            </>,
          );
          await t2Rendered;
          resolvePending();
          await drainMicrotasks();
          expect(onUploadedT2).not.toHaveBeenCalled();
          expect(onUploadedT1).toHaveBeenCalledTimes(1);
        } finally {
          (globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = prevActEnv;
        }
      } finally {
        await act(async () => {
          root.unmount();
        });
        container.remove();
      }
    };

    // 1. Single-POST completion racing a ticket switch.
    await runSwitchRace(
      { enabled: true, max_bytes: 500, part_bytes: 500, single_upload_max_bytes: 500 },
      () => resolveSingle !== undefined,
      () => resolveSingle(fastJsonResponse(makeAttachment({ id: 'single-1', ticket_id: 't1' }), 201)),
    );

    // 2. Multipart /complete resolution racing a ticket switch.
    await runSwitchRace(
      { enabled: true, max_bytes: 500, part_bytes: 100, single_upload_max_bytes: 100 },
      () => resolveComplete !== undefined,
      () => resolveComplete(fastJsonResponse(makeAttachment({ id: 'upload-1', ticket_id: 't1' }), 201)),
    );
  });
});
