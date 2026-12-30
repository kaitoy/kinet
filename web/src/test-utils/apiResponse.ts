import type { ApiEnvelope, ApiEnvelopeError, Page } from '@/shared/types';

/**
 * Builds a `kinet-api` `{ meta, data, error }` envelope: on 2xx `body` becomes `data`;
 * otherwise `body` is the `{ code, message, details? }` error object.
 */
export function apiEnvelope(body: unknown, status = 200): ApiEnvelope<unknown> {
  const ok = status >= 200 && status < 300;
  return {
    meta: {
      request_id: 'test-request-id',
      received_at: '2026-01-01T00:00:00Z',
      responded_at: '2026-01-01T00:00:00Z',
    },
    data: ok ? body : null,
    error: ok ? null : (body as ApiEnvelopeError),
  };
}

/** {@link apiEnvelope} as a JSON `Response` for `fetch` mocks (`204` yields an empty response). */
export function jsonResponse(body: unknown, status = 200): Response {
  if (status === 204) {
    return new Response(null, { status });
  }
  return new Response(JSON.stringify(apiEnvelope(body, status)), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

/** `data` of a list endpoint: `items` as the page at `offset` of `total` matching rows. */
export function pageOf<T>(items: T[], total = items.length, offset = 0, limit = 25): Page<T> {
  return { items, total, limit, offset };
}

/** Empty page for a GET of a ticket's comments, attachments, links, watchers or approvals, else `null`. */
export function emptyTicketList(url: string, init?: RequestInit): Response | null {
  return (init?.method ?? 'GET') === 'GET' &&
    /\/tickets\/[^/?]+\/(comments|attachments|links|watchers|approvals)\?/.test(url)
    ? jsonResponse(pageOf([]))
    : null;
}
