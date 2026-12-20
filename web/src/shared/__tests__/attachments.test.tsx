import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { PortalTicketDetail } from '../../portal/PortalTicketDetail';
import {
  AttachmentDropzone,
  AttachmentList,
  filesFromClipboard,
  formatFileSize,
  uploadAttachments,
} from '../Attachments';
import { applyAuthSession, clearAuthSession } from '../api';
import type { TicketAttachmentRecord, TicketRecord } from '../types';

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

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
    user: { id: 'r1', display_name: 'Alice', email: 'alice@example.com', role: 'requester' },
    attachments: { enabled: true, max_bytes: 1024 },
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
        ? jsonResponse({ error: 'validation_error', message: 'blocked' }, 400)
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
      if (init?.method === 'POST') {
        return new Promise<Response>((resolve) => {
          finishUpload = resolve;
        });
      }
      const id = url.split('/').at(-1)!;
      return Promise.resolve(jsonResponse({ ticket: makeTicket(id), comments: [], attachments: [] }));
    }) as typeof fetch;

    const { rerender } = render(<PortalTicketDetail ticketId="t1" onBack={vi.fn()} />);
    fireEvent.change(await screen.findByLabelText('Attach files'), {
      target: { files: [new File(['a'], 'late.txt')] },
    });
    await waitFor(() => expect(finishUpload).not.toBeNull());

    rerender(<PortalTicketDetail ticketId="t2" onBack={vi.fn()} />);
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
      if (url === '/api/v1/portal/tickets/t1') {
        return jsonResponse({
          ticket,
          comments: [],
          // The server only ever returns public attachments to requesters.
          attachments: [makeAttachment({ filename: 'public.txt' })],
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

    render(<PortalTicketDetail ticketId="t1" onBack={vi.fn()} />);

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
});
