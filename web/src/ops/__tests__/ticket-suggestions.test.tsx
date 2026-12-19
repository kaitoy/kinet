import type { CommonPowerSyncDatabase } from '@powersync/web';
import { PowerSyncContext } from '@powersync/react';
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { applyAuthSession, clearAuthSession, setAccessToken } from '../../shared/api';
import type {
  AuthSessionResponse,
  LinkedTicketSuggestion,
  TicketLinkRecord,
  TicketRecord,
  TicketSuggestionsRequest,
  TicketSuggestionsResponse,
  UserRecord,
} from '../../shared/types';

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
import { formatConfidencePercent } from '../components/SuggestionChip';
import { TicketDetail } from '../components/TicketDetail';
import {
  resetDecisionSuggestionsCacheForTests,
  useTicketSuggestions,
} from '../hooks/useTicketSuggestions';

function makeIncidentTicket(
  overrides: Partial<TicketRecord<'incident'>> = {},
): TicketRecord<'incident'> {
  return {
    id: '01950000-0000-7000-8000-000000000101',
    ticket_key: 'INC-42',
    ticket_type: 'incident',
    title: 'Checkout API 502 spike',
    description: 'Elevated 502 responses from edge proxy',
    status: 'in_progress',
    priority: 'medium',
    requester_id: '01950000-0000-7000-8000-000000000020',
    requester_email: 'bob@example.com',
    requester_name: 'Bob Requester',
    assignee_id: '01950000-0000-7000-8000-000000000010',
    details: {
      severity: null,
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

function makeLink(overrides: Partial<TicketLinkRecord> = {}): TicketLinkRecord {
  return {
    id: '01950000-0000-7000-8000-000000000501',
    source_ticket_id: '01950000-0000-7000-8000-000000000101',
    target_ticket_id: '01950000-0000-7000-8000-000000000201',
    link_type: 'related_to',
    created_by: '01950000-0000-7000-8000-000000000010',
    is_archived: false,
    created_at: '2026-12-05T08:00:00Z',
    ...overrides,
  };
}

function makeLinkedSuggestion(
  overrides: Partial<LinkedTicketSuggestion> = {},
): LinkedTicketSuggestion {
  return {
    ticket_id: '01950000-0000-7000-8000-000000000202',
    ticket_key: 'CHG-18',
    title: 'Upgrade checkout TLS proxy',
    ticket_type: 'change_request',
    status: 'completed',
    link_type: 'caused_by',
    confidence: 0.84,
    ...overrides,
  };
}

function makeSuggestionsResponse(
  overrides: Partial<TicketSuggestionsResponse> = {},
): TicketSuggestionsResponse {
  return {
    enabled: true,
    priority: { value: 'urgent', confidence: 0.91 },
    detail_fields: [{ field: 'severity', value: 'sev1', confidence: 0.88 }],
    linked_tickets: [makeLinkedSuggestion()],
    ...overrides,
  };
}

function makeAuthSession(userId: string): AuthSessionResponse {
  return {
    access_token: `token-${userId}`,
    token_type: 'Bearer',
    expires_in: 900,
    user: {
      id: userId,
      display_name: 'Operator User',
      email: 'ops@kinet.local',
      role: 'operator',
      is_active: true,
    },
  };
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

interface DeferredFetchCall {
  url: string;
  body: TicketSuggestionsRequest;
  signal?: AbortSignal;
  resolve: (response: Response) => void;
  reject: (error: unknown) => void;
}

function createControlledFetch() {
  const calls: DeferredFetchCall[] = [];
  const fetchMock = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === 'string' ? input : input.toString();
    if (url === '/api/v1/attachments/settings') {
      return Promise.resolve(jsonResponse({ enabled: false, max_bytes: 0 }));
    }
    const rawBody = typeof init?.body === 'string' ? init.body : '{}';
    const body = JSON.parse(rawBody) as TicketSuggestionsRequest;
    const signal = init?.signal ?? undefined;

    return new Promise<Response>((resolve, reject) => {
      const call: DeferredFetchCall = {
        url,
        body,
        signal,
        resolve,
        reject,
      };
      calls.push(call);

      if (signal) {
        if (signal.aborted) {
          reject(new DOMException('The operation was aborted.', 'AbortError'));
          return;
        }
        signal.addEventListener(
          'abort',
          () => {
            reject(new DOMException('The operation was aborted.', 'AbortError'));
          },
          { once: true },
        );
      }
    });
  });

  return { fetchMock, calls };
}

describe('useTicketSuggestions hook', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.clearAllMocks();
    clearAuthSession();
    resetDecisionSuggestionsCacheForTests();
    setAccessToken('ops-token');
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    clearAuthSession();
    resetDecisionSuggestionsCacheForTests();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('fetches immediately on ticket open and encodes ticket id with encodeURIComponent', async () => {
    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const ticket = makeIncidentTicket({
      id: 'id with spaces/slash?x=1',
      priority: 'medium',
      details: { severity: null, affected_service: 'checkout-api' },
    });

    const { result, rerender } = renderHook(
      (props: {
        ticket: TicketRecord;
        titleDraft: string;
        descriptionDraft: string;
        detailsDraft: Record<string, string>;
        links: TicketLinkRecord[];
      }) => useTicketSuggestions(props),
      {
        initialProps: {
          ticket,
          titleDraft: ticket.title,
          descriptionDraft: ticket.description,
          detailsDraft: { severity: '', affected_service: 'checkout-api' },
          links: [],
        },
      },
    );

    expect(calls).toHaveLength(1);
    expect(calls[0].url).toBe('/api/v1/tickets/id%20with%20spaces%2Fslash%3Fx%3D1/suggestions');
    expect(calls[0].body).toEqual({
      ticket_type: 'incident',
      title: 'Checkout API 502 spike',
      description: 'Elevated 502 responses from edge proxy',
      priority: 'medium',
      details: { affected_service: 'checkout-api' },
      existing_linked_ticket_ids: [],
    });
    expect(result.current.isLoading).toBe(true);

    await act(async () => {
      calls[0].resolve(jsonResponse(makeSuggestionsResponse()));
    });

    await waitFor(() => {
      expect(result.current.isLoading).toBe(false);
    });

    expect(result.current.prioritySuggestion).toEqual({ value: 'urgent', confidence: 0.91 });
    expect(result.current.detailSuggestions).toEqual({
      severity: { value: 'sev1', confidence: 0.88 },
    });
    expect(result.current.linkedTicketSuggestions).toHaveLength(1);

    // Rerendering with whitespace-only draft change or unrelated field change skips duplicate fetch.
    rerender({
      ticket: { ...ticket, updated_at: '2026-12-05T08:45:00Z' },
      titleDraft: `  ${ticket.title}  `,
      descriptionDraft: `${ticket.description} `,
      detailsDraft: { severity: 'sev2', affected_service: 'checkout-api' },
      links: [],
    });

    expect(calls).toHaveLength(1);
  });

  it('debounces title and description edits by 600ms and aborts stale in-flight requests via AbortController', async () => {
    vi.useFakeTimers();
    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const ticket = makeIncidentTicket();

    const { result, rerender } = renderHook(
      (props: {
        ticket: TicketRecord;
        titleDraft: string;
        descriptionDraft: string;
        detailsDraft: Record<string, string>;
      }) =>
        useTicketSuggestions({
          ticket: props.ticket,
          titleDraft: props.titleDraft,
          descriptionDraft: props.descriptionDraft,
          detailsDraft: props.detailsDraft,
          links: [],
        }),
      {
        initialProps: {
          ticket,
          titleDraft: ticket.title,
          descriptionDraft: ticket.description,
          detailsDraft: { affected_service: 'checkout-api' },
        },
      },
    );

    expect(calls).toHaveLength(1);
    await act(async () => {
      calls[0].resolve(jsonResponse(makeSuggestionsResponse()));
      await Promise.resolve();
    });
    expect(result.current.isLoading).toBe(false);

    // Rapid edits within 600ms reset debounce window and do not trigger intermediate requests.
    rerender({
      ticket,
      titleDraft: 'Checkout API 504',
      descriptionDraft: ticket.description,
      detailsDraft: { affected_service: 'checkout-api' },
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(400);
    });
    expect(calls).toHaveLength(1);

    rerender({
      ticket,
      titleDraft: 'Checkout API 504 gateway timeout',
      descriptionDraft: 'Users seeing 504 on payment confirmation',
      detailsDraft: { affected_service: 'checkout-api' },
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(599);
    });
    expect(calls).toHaveLength(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(calls).toHaveLength(2);
    expect(calls[1].body.title).toBe('Checkout API 504 gateway timeout');
    expect(calls[1].body.description).toBe('Users seeing 504 on payment confirmation');
    expect(result.current.isLoading).toBe(true);

    // Edit while request 2 is still in-flight -> request 2 must be aborted cleanly.
    rerender({
      ticket,
      titleDraft: 'Checkout API 504 gateway timeout in EU',
      descriptionDraft: 'Users seeing 504 on payment confirmation',
      detailsDraft: { affected_service: 'checkout-api' },
    });

    await act(async () => {
      await Promise.resolve();
    });
    expect(calls[1].signal?.aborted).toBe(true);
    expect(result.current.isLoading).toBe(false);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(600);
    });
    expect(calls).toHaveLength(3);
    expect(calls[2].body.title).toBe('Checkout API 504 gateway timeout in EU');

    await act(async () => {
      calls[2].resolve(
        jsonResponse(
          makeSuggestionsResponse({
            priority: { value: 'high', confidence: 0.77 },
          }),
        ),
      );
      await Promise.resolve();
    });

    expect(result.current.isLoading).toBe(false);
    expect(result.current.prioritySuggestion).toEqual({ value: 'high', confidence: 0.77 });
  });

  it('aborts in-flight request when switching to another ticket', async () => {
    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const ticketA = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000101',
      ticket_key: 'INC-101',
      title: 'Ticket A outage',
    });
    const ticketB = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000102',
      ticket_key: 'INC-102',
      title: 'Ticket B latency',
    });

    const { result, rerender } = renderHook(
      (props: { ticket: TicketRecord }) =>
        useTicketSuggestions({
          ticket: props.ticket,
          titleDraft: props.ticket.title,
          descriptionDraft: props.ticket.description,
          detailsDraft: {},
          links: [],
        }),
      { initialProps: { ticket: ticketA } },
    );

    expect(calls).toHaveLength(1);
    expect(calls[0].url).toBe(`/api/v1/tickets/${ticketA.id}/suggestions`);
    expect(calls[0].signal?.aborted).toBe(false);

    // Switch to Ticket B before Ticket A finishes.
    rerender({ ticket: ticketB });

    expect(calls[0].signal?.aborted).toBe(true);
    expect(calls).toHaveLength(2);
    expect(calls[1].url).toBe(`/api/v1/tickets/${ticketB.id}/suggestions`);
    expect(result.current.prioritySuggestion).toBeNull();

    await act(async () => {
      calls[1].resolve(
        jsonResponse(
          makeSuggestionsResponse({
            priority: { value: 'low', confidence: 0.72 },
            detail_fields: [],
            linked_tickets: [],
          }),
        ),
      );
    });

    await waitFor(() => {
      expect(result.current.isLoading).toBe(false);
    });
    expect(result.current.prioritySuggestion).toEqual({ value: 'low', confidence: 0.72 });
  });

  it('skips fetching when readOnly is true or both title and description are blank', async () => {
    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const ticket = makeIncidentTicket();

    const { result, rerender } = renderHook(
      (props: {
        ticket: TicketRecord | null;
        titleDraft: string;
        descriptionDraft: string;
        readOnly: boolean;
      }) =>
        useTicketSuggestions({
          ticket: props.ticket,
          titleDraft: props.titleDraft,
          descriptionDraft: props.descriptionDraft,
          detailsDraft: {},
          links: [],
          readOnly: props.readOnly,
        }),
      {
        initialProps: {
          ticket: ticket as TicketRecord | null,
          titleDraft: ticket.title,
          descriptionDraft: ticket.description,
          readOnly: true,
        },
      },
    );

    expect(calls).toHaveLength(0);
    expect(result.current.isLoading).toBe(false);
    expect(result.current.prioritySuggestion).toBeNull();

    // Blank title + blank description with readOnly=false also skips fetching.
    rerender({
      ticket,
      titleDraft: '   ',
      descriptionDraft: '\n\t  ',
      readOnly: false,
    });
    expect(calls).toHaveLength(0);
    expect(result.current.isLoading).toBe(false);

    // Null ticket skips fetching.
    rerender({
      ticket: null,
      titleDraft: 'Some title',
      descriptionDraft: 'Some description',
      readOnly: false,
    });
    expect(calls).toHaveLength(0);

    // Enabling non-empty editable ticket fetches immediately.
    rerender({
      ticket,
      titleDraft: ticket.title,
      descriptionDraft: '',
      readOnly: false,
    });
    expect(calls).toHaveLength(1);

    await act(async () => {
      calls[0].resolve(jsonResponse(makeSuggestionsResponse()));
    });
    await waitFor(() => {
      expect(result.current.isLoading).toBe(false);
    });
    expect(result.current.prioritySuggestion).toEqual({ value: 'urgent', confidence: 0.91 });

    // Turning readOnly back on hides any active suggestions.
    rerender({
      ticket,
      titleDraft: ticket.title,
      descriptionDraft: '',
      readOnly: true,
    });
    expect(result.current.prioritySuggestion).toBeNull();
    expect(result.current.detailSuggestions).toEqual({});
    expect(result.current.linkedTicketSuggestions).toEqual([]);
  });

  it('caches enabled: false for the session and stops further requests, but does NOT disable on HTTP 502/network errors', async () => {
    vi.useFakeTimers();
    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const ticket1 = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000111',
      title: 'Initial outage',
    });
    const ticket2 = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000112',
      title: 'Second outage',
    });

    const { result, rerender } = renderHook(
      (props: { ticket: TicketRecord; titleDraft: string }) =>
        useTicketSuggestions({
          ticket: props.ticket,
          titleDraft: props.titleDraft,
          descriptionDraft: props.ticket.description,
          detailsDraft: {},
          links: [],
        }),
      {
        initialProps: {
          ticket: ticket1,
          titleDraft: ticket1.title,
        },
      },
    );

    // 1. HTTP 502 must clear loading silently and NOT set session disabled cache.
    expect(calls).toHaveLength(1);
    await act(async () => {
      calls[0].resolve(
        jsonResponse({ error: 'bad_gateway', message: 'Upstream failed' }, 502),
      );
      await Promise.resolve();
    });
    expect(result.current.isLoading).toBe(false);
    expect(result.current.prioritySuggestion).toBeNull();

    // Subsequent edit still issues a request after debounce.
    rerender({ ticket: ticket1, titleDraft: 'Initial outage updated' });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(600);
    });
    expect(calls).toHaveLength(2);

    // 2. HTTP 504 timeout and network rejection must NOT set session disabled cache either.
    await act(async () => {
      calls[1].resolve(
        jsonResponse({ error: 'gateway_timeout', message: 'Upstream timed out' }, 504),
      );
      await Promise.resolve();
    });
    expect(result.current.isLoading).toBe(false);

    rerender({ ticket: ticket1, titleDraft: 'Initial outage network check' });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(600);
    });
    expect(calls).toHaveLength(3);

    await act(async () => {
      calls[2].reject(new TypeError('Network failure'));
      await Promise.resolve();
    });
    expect(result.current.isLoading).toBe(false);

    // 3. Switching to ticket2 still issues a request, which returns enabled: false.
    rerender({ ticket: ticket2, titleDraft: ticket2.title });
    expect(calls).toHaveLength(4);
    await act(async () => {
      calls[3].resolve(
        jsonResponse({
          enabled: false,
          priority: null,
          detail_fields: [],
          linked_tickets: [],
        }),
      );
      await Promise.resolve();
    });
    expect(result.current.isLoading).toBe(false);

    // Once enabled: false is cached, edits and ticket switches make zero network calls.
    rerender({ ticket: ticket2, titleDraft: 'Second outage edited' });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(600);
    });
    rerender({ ticket: ticket1, titleDraft: 'Reopened ticket 1' });
    expect(calls).toHaveLength(4);

    // Auth session change via clearAuthSession / applyAuthSession resets the disabled cache.
    act(() => {
      clearAuthSession();
      applyAuthSession(makeAuthSession('01950000-0000-7000-8000-000000000099'));
    });

    rerender({ ticket: ticket2, titleDraft: ticket2.title });
    expect(calls).toHaveLength(5);

    await act(async () => {
      calls[4].resolve(jsonResponse(makeSuggestionsResponse()));
      await Promise.resolve();
    });
    expect(result.current.prioritySuggestion).toEqual({ value: 'urgent', confidence: 0.91 });
  });

  it('hides suggestions that match current ticket priority, details, or existing bidirectional links, and suppresses dismissed values per ticket', async () => {
    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const ticket1Id = '01950000-0000-7000-8000-000000000101';
    const ticket2Id = '01950000-0000-7000-8000-000000000102';
    const outgoingPeerId = '01950000-0000-7000-8000-000000000201';
    const incomingPeerId = '01950000-0000-7000-8000-000000000202';
    const unlinkedCandidateId = '01950000-0000-7000-8000-000000000203';
    const dynamicLinkPeerId = '01950000-0000-7000-8000-000000000204';

    const ticket1 = makeIncidentTicket({
      id: ticket1Id,
      priority: 'medium',
      details: { severity: 'sev2', affected_service: 'checkout-api' },
    });
    const ticket2 = makeIncidentTicket({
      id: ticket2Id,
      ticket_key: 'INC-43',
      title: 'Auth timeout',
      priority: 'low',
      details: { severity: null },
    });

    const initialLinks: TicketLinkRecord[] = [
      makeLink({
        id: '01950000-0000-7000-8000-000000000601',
        source_ticket_id: ticket1Id,
        target_ticket_id: outgoingPeerId,
        link_type: 'related_to',
      }),
      makeLink({
        id: '01950000-0000-7000-8000-000000000602',
        source_ticket_id: incomingPeerId,
        target_ticket_id: ticket1Id,
        link_type: 'caused_by',
      }),
    ];

    const { result, rerender } = renderHook(
      (props: { ticket: TicketRecord; links: TicketLinkRecord[] }) =>
        useTicketSuggestions({
          ticket: props.ticket,
          titleDraft: props.ticket.title,
          descriptionDraft: props.ticket.description,
          detailsDraft: {},
          links: props.links,
          debounceMs: 10,
        }),
      {
        initialProps: {
          ticket: ticket1,
          links: initialLinks,
        },
      },
    );

    expect(calls).toHaveLength(1);
    expect(calls[0].body.existing_linked_ticket_ids).toEqual([outgoingPeerId, incomingPeerId]);

    await act(async () => {
      calls[0].resolve(
        jsonResponse(
          makeSuggestionsResponse({
            priority: { value: 'urgent', confidence: 0.9 },
            detail_fields: [
              // Already matches ticket1.details.severity === 'sev2' -> hidden
              { field: 'severity', value: 'sev2', confidence: 0.95 },
              // Distinct value -> visible
              { field: 'change_type', value: 'emergency', confidence: 0.8 },
            ],
            linked_tickets: [
              makeLinkedSuggestion({ ticket_id: outgoingPeerId, ticket_key: 'OUT-1' }),
              makeLinkedSuggestion({ ticket_id: incomingPeerId, ticket_key: 'IN-1' }),
              makeLinkedSuggestion({
                ticket_id: unlinkedCandidateId,
                ticket_key: 'CHG-203',
                link_type: 'caused_by',
              }),
              makeLinkedSuggestion({
                ticket_id: dynamicLinkPeerId,
                ticket_key: 'PRB-204',
                link_type: 'related_to',
              }),
            ],
          }),
        ),
      );
    });

    await waitFor(() => {
      expect(result.current.isLoading).toBe(false);
    });

    expect(result.current.prioritySuggestion).toEqual({ value: 'urgent', confidence: 0.9 });
    expect(result.current.detailSuggestions).toEqual({
      change_type: { value: 'emergency', confidence: 0.8 },
    });
    // Outgoing & incoming already-linked peers are filtered client-side.
    expect(result.current.linkedTicketSuggestions.map((item) => item.ticket_id)).toEqual([
      unlinkedCandidateId,
      dynamicLinkPeerId,
    ]);

    // Live filtering when ticket.priority or links update without re-fetching.
    rerender({
      ticket: { ...ticket1, priority: 'urgent' },
      links: [
        ...initialLinks,
        makeLink({
          id: '01950000-0000-7000-8000-000000000603',
          source_ticket_id: dynamicLinkPeerId,
          target_ticket_id: ticket1Id,
          link_type: 'related_to',
        }),
      ],
    });
    expect(calls).toHaveLength(1);
    expect(result.current.prioritySuggestion).toBeNull();
    expect(result.current.linkedTicketSuggestions.map((item) => item.ticket_id)).toEqual([
      unlinkedCandidateId,
    ]);

    // Restore priority to 'medium' and test explicit dismissal per ticket.
    rerender({
      ticket: ticket1,
      links: initialLinks,
    });
    expect(result.current.prioritySuggestion).toEqual({ value: 'urgent', confidence: 0.9 });

    act(() => {
      result.current.dismissPriority('urgent');
      result.current.dismissDetailField('change_type', 'emergency');
      result.current.dismissLinkedTicket(unlinkedCandidateId, 'caused_by');
    });

    expect(result.current.prioritySuggestion).toBeNull();
    expect(result.current.detailSuggestions).toEqual({});
    expect(result.current.linkedTicketSuggestions.map((item) => item.ticket_id)).toEqual([
      dynamicLinkPeerId,
    ]);

    // Switching to ticket2 does NOT suppress 'urgent' on ticket2.
    rerender({ ticket: ticket2, links: [] });
    expect(calls).toHaveLength(2);

    await act(async () => {
      calls[1].resolve(
        jsonResponse(
          makeSuggestionsResponse({
            priority: { value: 'urgent', confidence: 0.87 },
            detail_fields: [],
            linked_tickets: [],
          }),
        ),
      );
    });
    await waitFor(() => {
      expect(result.current.isLoading).toBe(false);
    });
    expect(result.current.prioritySuggestion).toEqual({ value: 'urgent', confidence: 0.87 });

    // Switching back to ticket1 still remembers ticket1's dismissed 'urgent' priority.
    rerender({ ticket: ticket1, links: initialLinks });
    expect(calls).toHaveLength(3);

    await act(async () => {
      calls[2].resolve(
        jsonResponse(
          makeSuggestionsResponse({
            priority: { value: 'urgent', confidence: 0.93 },
            detail_fields: [],
            linked_tickets: [],
          }),
        ),
      );
    });
    await waitFor(() => {
      expect(result.current.isLoading).toBe(false);
    });
    expect(result.current.prioritySuggestion).toBeNull();

    // A different suggested priority ('high') for ticket1 is NOT suppressed by dismissing 'urgent'.
    rerender({
      ticket: { ...ticket1, title: 'Updated outage scope' },
      links: initialLinks,
    });
    await waitFor(() => {
      expect(calls).toHaveLength(4);
    });
    await act(async () => {
      calls[3].resolve(
        jsonResponse(
          makeSuggestionsResponse({
            priority: { value: 'high', confidence: 0.82 },
            detail_fields: [],
            linked_tickets: [],
          }),
        ),
      );
    });
    await waitFor(() => {
      expect(result.current.isLoading).toBe(false);
    });
    expect(result.current.prioritySuggestion).toEqual({ value: 'high', confidence: 0.82 });
  });

  it('debounces affected_service draft edits and aborts in-flight requests on unmount', async () => {
    vi.useFakeTimers();
    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const ticket = makeIncidentTicket({
      details: {
        severity: null,
        affected_service: 'checkout-api',
        impact: 'Checkout failures',
      },
    });

    const { rerender, unmount } = renderHook(
      (props: { detailsDraft: Record<string, string> }) =>
        useTicketSuggestions({
          ticket,
          titleDraft: ticket.title,
          descriptionDraft: ticket.description,
          detailsDraft: props.detailsDraft,
          links: [],
        }),
      {
        initialProps: {
          detailsDraft: { severity: '', affected_service: 'checkout-api' },
        },
      },
    );

    expect(calls).toHaveLength(1);
    await act(async () => {
      calls[0].resolve(jsonResponse(makeSuggestionsResponse()));
      await Promise.resolve();
    });

    // Editing non-signature detail fields does not trigger a re-fetch.
    rerender({ detailsDraft: { severity: 'sev1', affected_service: 'checkout-api' } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(600);
    });
    expect(calls).toHaveLength(1);

    // Editing affected_service triggers a debounced re-fetch with updated details.
    rerender({ detailsDraft: { severity: 'sev1', affected_service: 'payments-gateway' } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(600);
    });
    expect(calls).toHaveLength(2);
    expect(calls[1].body.details).toEqual({
      severity: 'sev1',
      affected_service: 'payments-gateway',
      impact: 'Checkout failures',
    });

    // Unmounting aborts the in-flight request cleanly with no React act() warnings.
    unmount();
    expect(calls[1].signal?.aborted).toBe(true);
  });
});

function selectRadixOption(label: RegExp | string, option: RegExp | string): void {
  const trigger = screen.getByRole('combobox', { name: label });
  fireEvent.click(trigger);
  const listbox = screen.getByRole('listbox');
  fireEvent.click(within(listbox).getByRole('option', { name: option }));
}

function makeMockDb() {
  const execute = vi.fn(async () => ({
    rowsAffected: 1,
    insertId: undefined,
    rows: { _array: [], length: 0, item: () => undefined },
  }));
  return {
    db: { execute } as unknown as CommonPowerSyncDatabase,
    execute,
  };
}

function makeOperatorUser(overrides: Partial<UserRecord> = {}): UserRecord {
  return {
    id: '01950000-0000-7000-8000-000000000010',
    display_name: 'Ops Alice',
    email: 'ops@kinet.local',
    role: 'operator',
    is_active: true,
    updated_at: '2026-12-05T08:00:00Z',
    ...overrides,
  };
}

describe('TicketDetail inline suggestions UI', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.clearAllMocks();
    clearAuthSession();
    resetDecisionSuggestionsCacheForTests();
    setAccessToken('ops-token');
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    resetDecisionSuggestionsCacheForTests();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('renders inline priority, incident severity, and linked ticket suggestions and applies them via optimistic mutations on Accept', async () => {
    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const { db } = makeMockDb();
    const operator = makeOperatorUser();
    const usersById = new Map([[operator.id, operator]]);
    const peerId = '01950000-0000-7000-8000-000000000212';
    const ticket = makeIncidentTicket({
      priority: 'medium',
      details: {
        severity: null,
        affected_service: 'checkout-api',
        impact: 'Checkout errors',
      },
    });

    const { rerender } = render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticket}
          comments={[]}
          links={[]}
          currentUserId={operator.id}
          operators={[operator]}
          usersById={usersById}
        />
      </PowerSyncContext.Provider>,
    );

    expect(calls).toHaveLength(1);
    await act(async () => {
      calls[0].resolve(
        jsonResponse(
          makeSuggestionsResponse({
            priority: { value: 'urgent', confidence: 0.92 },
            detail_fields: [{ field: 'severity', value: 'sev1', confidence: 0.88 }],
            linked_tickets: [
              makeLinkedSuggestion({
                ticket_id: peerId,
                ticket_key: 'CHG-12',
                title: 'Deploy proxy',
                ticket_type: 'change_request',
                status: 'completed',
                link_type: 'caused_by',
                confidence: 0.81,
              }),
            ],
          }),
        ),
      );
    });

    expect(await screen.findByText('92%')).toBeTruthy();
    expect(screen.getByText('88%')).toBeTruthy();
    expect(screen.getAllByText('Suggested:').length).toBeGreaterThanOrEqual(2);
    const acceptSeverityBtn = screen.getByRole('button', { name: 'Accept suggested Severity Sev1' });
    const suggestionCard = acceptSeverityBtn.closest('div')!.parentElement!;
    expect(suggestionCard.className).toContain('bg-[var(--color-accent-soft)]');
    expect(suggestionCard.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
    const suggestedLinksList = screen.getByRole('list', { name: 'Suggested Links' });
    expect(within(suggestedLinksList).getByText('81%')).toBeTruthy();
    expect(within(suggestedLinksList).getByText('CHG-12')).toBeTruthy();
    expect(within(suggestedLinksList).getByText('Deploy proxy')).toBeTruthy();
    expect(within(suggestedLinksList).getByText('Caused By')).toBeTruthy();
    expect(within(suggestedLinksList).getByText('Completed')).toBeTruthy();

    // Edit sibling detail field ('impact') before accepting 'severity' suggestion.
    const impactInput = screen.getByLabelText(/^impact$/i) as HTMLInputElement;
    fireEvent.change(impactInput, { target: { value: 'Checkout 503s' } });
    expect(impactInput.value).toBe('Checkout 503s');

    fireEvent.click(screen.getByRole('button', { name: 'Accept suggested Severity Sev1' }));

    await waitFor(() => {
      expect(mutations.updateTicketOptimistic).toHaveBeenCalledWith(db, ticket.id, {
        details: {
          severity: 'sev1',
          affected_service: 'checkout-api',
          impact: 'Checkout errors',
        },
      });
      expect(screen.getByRole('combobox', { name: /^severity$/i }).textContent).toContain('Sev1');
    });
    expect((screen.getByLabelText(/^impact$/i) as HTMLInputElement).value).toBe('Checkout 503s');

    // Simulate PowerSync re-emitting ticket.details with persisted severity='sev1' and old impact='Checkout errors':
    // unsaved sibling draft 'Checkout 503s' must still be preserved!
    rerender(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={{
            ...ticket,
            version: ticket.version + 1,
            updated_at: '2026-12-05T08:40:00Z',
            details: {
              severity: 'sev1',
              affected_service: 'checkout-api',
              impact: 'Checkout errors',
            },
          }}
          comments={[]}
          links={[]}
          currentUserId={operator.id}
          operators={[operator]}
          usersById={usersById}
        />
      </PowerSyncContext.Provider>,
    );

    expect((screen.getByLabelText(/^impact$/i) as HTMLInputElement).value).toBe('Checkout 503s');
    expect(screen.getByRole('combobox', { name: /^severity$/i }).textContent).toContain('Sev1');
    expect(screen.queryByRole('button', { name: 'Accept suggested Severity Sev1' })).toBeNull();

    // Accept Priority suggestion.
    fireEvent.click(screen.getByRole('button', { name: 'Accept suggested Priority Urgent' }));
    await waitFor(() => {
      expect(mutations.updateTicketOptimistic).toHaveBeenCalledWith(db, ticket.id, {
        priority: 'urgent',
      });
    });

    // Accept Linked Ticket suggestion.
    fireEvent.click(screen.getByRole('button', { name: 'Accept suggested Caused By link to CHG-12' }));
    await waitFor(() => {
      expect(mutations.addLinkOptimistic).toHaveBeenCalledWith(db, {
        source_ticket_id: ticket.id,
        target_ticket_id: peerId,
        link_type: 'caused_by',
        created_by: operator.id,
      });
    });
  });

  it('dismisses priority, detail, and linked ticket suggestions without mutating ticket', async () => {
    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const { db } = makeMockDb();
    const operator = makeOperatorUser();
    const usersById = new Map([[operator.id, operator]]);
    const peerId = '01950000-0000-7000-8000-000000000212';
    const ticket = makeIncidentTicket({
      priority: 'medium',
      details: { severity: null, affected_service: 'checkout-api' },
    });

    render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticket}
          comments={[]}
          links={[]}
          currentUserId={operator.id}
          operators={[operator]}
          usersById={usersById}
        />
      </PowerSyncContext.Provider>,
    );

    expect(calls).toHaveLength(1);
    await act(async () => {
      calls[0].resolve(
        jsonResponse(
          makeSuggestionsResponse({
            priority: { value: 'urgent', confidence: 0.92 },
            detail_fields: [{ field: 'severity', value: 'sev1', confidence: 0.88 }],
            linked_tickets: [
              makeLinkedSuggestion({
                ticket_id: peerId,
                ticket_key: 'CHG-12',
                title: 'Deploy proxy',
                link_type: 'caused_by',
                confidence: 0.81,
              }),
            ],
          }),
        ),
      );
    });

    const dismissPriorityBtn = await screen.findByRole('button', {
      name: 'Dismiss suggested Priority Urgent',
    });
    const dismissSeverityBtn = screen.getByRole('button', {
      name: 'Dismiss suggested Severity Sev1',
    });
    const dismissLinkBtn = screen.getByRole('button', {
      name: 'Dismiss suggested Caused By link to CHG-12',
    });

    fireEvent.click(dismissPriorityBtn);
    fireEvent.click(dismissSeverityBtn);
    fireEvent.click(dismissLinkBtn);

    expect(screen.queryByText('92%')).toBeNull();
    expect(screen.queryByText('88%')).toBeNull();
    expect(screen.queryByText('81%')).toBeNull();
    expect(screen.queryByText('Suggested Links')).toBeNull();
    expect(screen.queryByText('Suggested:')).toBeNull();
    expect(mutations.updateTicketOptimistic).not.toHaveBeenCalled();
    expect(mutations.addLinkOptimistic).not.toHaveBeenCalled();
  });

  it('renders no suggestion UI when disabled or readOnly, and keeps editing functional on upstream 502', async () => {
    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const { db } = makeMockDb();
    const operator = makeOperatorUser();
    const usersById = new Map([[operator.id, operator]]);
    const ticket = makeIncidentTicket({
      priority: 'medium',
      details: { severity: null, affected_service: 'checkout-api' },
    });

    // 1. readOnly=true triggers zero fetches and renders zero suggestion UI.
    const { unmount } = render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticket}
          comments={[]}
          links={[]}
          currentUserId={operator.id}
          operators={[operator]}
          usersById={usersById}
          readOnly={true}
        />
      </PowerSyncContext.Provider>,
    );

    expect(calls).toHaveLength(0);
    expect(screen.queryByText('Suggested:')).toBeNull();
    expect(screen.queryByText('Suggested Links')).toBeNull();
    unmount();

    // 2. Upstream 502 renders no suggestion UI and keeps editing functional.
    const view = render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticket}
          comments={[]}
          links={[]}
          currentUserId={operator.id}
          operators={[operator]}
          usersById={usersById}
        />
      </PowerSyncContext.Provider>,
    );

    expect(calls).toHaveLength(1);
    await act(async () => {
      calls[0].resolve(
        jsonResponse({ error: 'bad_gateway', message: 'Decision API request failed' }, 502),
      );
    });

    expect(screen.queryByText('Suggested:')).toBeNull();
    expect(screen.queryByText('Suggested Links')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();

    const titleInput = screen.getByLabelText(/ticket title/i) as HTMLInputElement;
    fireEvent.change(titleInput, { target: { value: 'Updated checkout outage title' } });
    fireEvent.click(screen.getByRole('button', { name: /save title/i }));

    await waitFor(() => {
      expect(mutations.updateTicketOptimistic).toHaveBeenCalledWith(db, ticket.id, {
        title: 'Updated checkout outage title',
      });
    });
    view.unmount();

    // 3. enabled: false renders zero suggestion UI and suppresses future fetches.
    const secondTicket = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000102',
      ticket_key: 'INC-43',
      title: 'Auth timeout',
    });
    const disabledView = render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={secondTicket}
          comments={[]}
          links={[]}
          currentUserId={operator.id}
          operators={[operator]}
          usersById={usersById}
        />
      </PowerSyncContext.Provider>,
    );

    expect(calls).toHaveLength(2);
    await act(async () => {
      calls[1].resolve(
        jsonResponse({
          enabled: false,
          priority: null,
          detail_fields: [],
          linked_tickets: [],
        }),
      );
    });

    expect(screen.queryByText('Suggested:')).toBeNull();
    expect(screen.queryByText('Suggested Links')).toBeNull();

    disabledView.rerender(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticket}
          comments={[]}
          links={[]}
          currentUserId={operator.id}
          operators={[operator]}
          usersById={usersById}
        />
      </PowerSyncContext.Provider>,
    );
    expect(calls).toHaveLength(2);
  });

  it('synchronizes drafts immediately when switching tickets without firing transient suggestions with previous ticket text', async () => {
    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const { db } = makeMockDb();
    const operator = makeOperatorUser();
    const usersById = new Map([[operator.id, operator]]);
    const ticketA = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000101',
      ticket_key: 'INC-101',
      title: 'Ticket A title',
      description: 'Ticket A description',
      details: { severity: 'sev2', affected_service: 'service-a', impact: 'Impact A' },
    });
    const ticketB = makeIncidentTicket({
      id: '01950000-0000-7000-8000-000000000102',
      ticket_key: 'INC-102',
      title: 'Ticket B title',
      description: 'Ticket B description',
      details: { severity: null, affected_service: 'service-b', impact: '' },
    });

    const { rerender } = render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticketA}
          comments={[]}
          links={[]}
          currentUserId={operator.id}
          operators={[operator]}
          usersById={usersById}
        />
      </PowerSyncContext.Provider>,
    );

    expect(calls).toHaveLength(1);
    expect(calls[0].body.title).toBe('Ticket A title');
    expect(calls[0].body.description).toBe('Ticket A description');
    expect(calls[0].body.details).toEqual({
      severity: 'sev2',
      affected_service: 'service-a',
      impact: 'Impact A',
    });

    // Edit Ticket A's drafts locally without saving, then switch directly to Ticket B.
    fireEvent.change(screen.getByLabelText(/ticket title/i), {
      target: { value: 'Unsaved Ticket A edit' },
    });
    fireEvent.change(screen.getByLabelText(/^impact$/i), {
      target: { value: 'Unsaved Impact A edit' },
    });

    rerender(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticketB}
          comments={[]}
          links={[]}
          currentUserId={operator.id}
          operators={[operator]}
          usersById={usersById}
        />
      </PowerSyncContext.Provider>,
    );

    // Exactly one new request for Ticket B, using Ticket B's own text and details (never Ticket A's!).
    expect(calls).toHaveLength(2);
    expect(calls[1].url).toBe(`/api/v1/tickets/${ticketB.id}/suggestions`);
    expect(calls[1].body.title).toBe('Ticket B title');
    expect(calls[1].body.description).toBe('Ticket B description');
    expect(calls[1].body.details).toEqual({ affected_service: 'service-b' });
    expect((screen.getByLabelText(/ticket title/i) as HTMLInputElement).value).toBe(
      'Ticket B title',
    );
    expect((screen.getByLabelText(/^impact$/i) as HTMLInputElement).value).toBe('');
  });

  it('merges rapid consecutive detail suggestion accepts on change_request without dropping earlier accepted fields', async () => {
    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const { db } = makeMockDb();
    const operator = makeOperatorUser();
    const usersById = new Map([[operator.id, operator]]);
    const changeTicket: TicketRecord<'change_request'> = {
      id: '01950000-0000-7000-8000-000000000301',
      ticket_key: 'CHG-301',
      ticket_type: 'change_request',
      title: 'Emergency TLS proxy upgrade',
      description: 'Roll out TLS fix to edge fleet',
      status: 'draft',
      priority: 'high',
      requester_id: operator.id,
      requester_email: operator.email,
      requester_name: operator.display_name,
      assignee_id: operator.id,
      details: {
        change_type: null,
        risk_level: null,
        rollback_plan: 'Initial plan',
      },
      version: 1,
      is_archived: false,
      created_at: '2026-12-05T07:00:00Z',
      updated_at: '2026-12-05T08:30:00Z',
      closed_at: null,
    };

    const deferredWrites: Array<{ resolve: () => void }> = [];
    const updateSpy = vi.mocked(mutations.updateTicketOptimistic);
    const previousImpl = updateSpy.getMockImplementation();
    updateSpy
      .mockImplementationOnce(
        () =>
          new Promise<void>((resolve) => {
            deferredWrites.push({ resolve });
          }),
      )
      .mockImplementationOnce(
        () =>
          new Promise<void>((resolve) => {
            deferredWrites.push({ resolve });
          }),
      );

    try {
      const { rerender } = render(
        <PowerSyncContext.Provider value={db}>
          <TicketDetail
            ticket={changeTicket}
            comments={[]}
            links={[]}
            currentUserId={operator.id}
            operators={[operator]}
            usersById={usersById}
          />
        </PowerSyncContext.Provider>,
      );

      expect(calls).toHaveLength(1);
      await act(async () => {
        calls[0].resolve(
          jsonResponse(
            makeSuggestionsResponse({
              priority: null,
              detail_fields: [
                { field: 'change_type', value: 'emergency', confidence: 0.91 },
                { field: 'risk_level', value: 'high', confidence: 0.85 },
              ],
              linked_tickets: [],
            }),
          ),
        );
      });

      const acceptChangeTypeBtn = await screen.findByRole('button', {
        name: 'Accept suggested Change Type Emergency',
      });
      const acceptRiskLevelBtn = screen.getByRole('button', {
        name: 'Accept suggested Risk Level High',
      });

      // Edit sibling detail field before rapid accepts.
      fireEvent.change(screen.getByLabelText(/^rollback plan$/i), {
        target: { value: 'Unsaved rollback draft' },
      });

      // Rapidly accept both enum suggestions before PowerSync re-emits ticket.details (or first write settles).
      fireEvent.click(acceptChangeTypeBtn);
      fireEvent.click(acceptRiskLevelBtn);

      expect(mutations.updateTicketOptimistic).toHaveBeenCalledTimes(2);
      expect(mutations.updateTicketOptimistic).toHaveBeenNthCalledWith(1, db, changeTicket.id, {
        details: {
          change_type: 'emergency',
          risk_level: null,
          rollback_plan: 'Initial plan',
        },
      });
      expect(mutations.updateTicketOptimistic).toHaveBeenNthCalledWith(2, db, changeTicket.id, {
        details: {
          change_type: 'emergency',
          risk_level: 'high',
          rollback_plan: 'Initial plan',
        },
      });

      await act(async () => {
        for (const write of deferredWrites) {
          write.resolve();
        }
        await Promise.resolve();
      });

      expect(screen.getByRole('combobox', { name: /^change type$/i }).textContent).toContain(
        'Emergency',
      );
      expect(screen.getByRole('combobox', { name: /^risk level$/i }).textContent).toContain('High');
      expect((screen.getByLabelText(/^rollback plan$/i) as HTMLTextAreaElement).value).toBe(
        'Unsaved rollback draft',
      );

      // Simulate PowerSync emitting persisted details; dirty sibling draft stays intact.
      rerender(
        <PowerSyncContext.Provider value={db}>
          <TicketDetail
            ticket={{
              ...changeTicket,
              version: 2,
              updated_at: '2026-12-05T08:40:00Z',
              details: {
                change_type: 'emergency',
                risk_level: 'high',
                rollback_plan: 'Initial plan',
              },
            }}
            comments={[]}
            links={[]}
            currentUserId={operator.id}
            operators={[operator]}
            usersById={usersById}
          />
        </PowerSyncContext.Provider>,
      );

      expect(screen.getByRole('combobox', { name: /^change type$/i }).textContent).toContain(
        'Emergency',
      );
      expect(screen.getByRole('combobox', { name: /^risk level$/i }).textContent).toContain('High');
      expect((screen.getByLabelText(/^rollback plan$/i) as HTMLTextAreaElement).value).toBe(
        'Unsaved rollback draft',
      );
      expect(screen.queryByRole('button', { name: 'Accept suggested Change Type Emergency' })).toBeNull();
      expect(screen.queryByRole('button', { name: 'Accept suggested Risk Level High' })).toBeNull();
    } finally {
      if (previousImpl) {
        updateSpy.mockImplementation(previousImpl);
      }
    }
  });

  it('leaves detailsDraft unchanged and displays actionError when updateTicketOptimistic rejects on detail suggestion accept', async () => {
    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const { db } = makeMockDb();
    const operator = makeOperatorUser();
    const usersById = new Map([[operator.id, operator]]);
    const ticket = makeIncidentTicket({
      priority: 'medium',
      details: {
        severity: null,
        affected_service: 'checkout-api',
        impact: 'Checkout errors',
      },
    });

    vi.mocked(mutations.updateTicketOptimistic)
      .mockRejectedValueOnce(new Error('SQLite disk full'))
      .mockResolvedValueOnce(undefined);

    render(
      <PowerSyncContext.Provider value={db}>
        <TicketDetail
          ticket={ticket}
          comments={[]}
          links={[]}
          currentUserId={operator.id}
          operators={[operator]}
          usersById={usersById}
        />
      </PowerSyncContext.Provider>,
    );

    expect(calls).toHaveLength(1);
    await act(async () => {
      calls[0].resolve(
        jsonResponse(
          makeSuggestionsResponse({
            priority: null,
            detail_fields: [{ field: 'severity', value: 'sev1', confidence: 0.88 }],
            linked_tickets: [],
          }),
        ),
      );
    });

    const acceptBtn = await screen.findByRole('button', {
      name: 'Accept suggested Severity Sev1',
    });
    fireEvent.click(acceptBtn);

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('SQLite disk full');
    expect(screen.getByRole('combobox', { name: /^severity$/i }).textContent).toContain('Not set');
    expect(
      screen.getByRole('button', { name: 'Accept suggested Severity Sev1' }),
    ).toBeTruthy();

    // Retrying succeeds cleanly without stale failed override corruption.
    fireEvent.click(screen.getByRole('button', { name: 'Accept suggested Severity Sev1' }));
    await waitFor(() => {
      expect(screen.getByRole('combobox', { name: /^severity$/i }).textContent).toContain('Sev1');
    });
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('prevents duplicate addLinkOptimistic calls on rapid double-click, stays suppressed until links refresh, and recovers on failure', async () => {
    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const { db } = makeMockDb();
    const operator = makeOperatorUser();
    const usersById = new Map([[operator.id, operator]]);
    const peerId = '01950000-0000-7000-8000-000000000212';
    const ticket = makeIncidentTicket({
      priority: 'medium',
      details: { severity: null, affected_service: 'checkout-api' },
    });

    const deferredLinks: Array<{
      resolve: (id: string) => void;
      reject: (error: Error) => void;
    }> = [];
    const addLinkSpy = vi.mocked(mutations.addLinkOptimistic);
    const previousImpl = addLinkSpy.getMockImplementation();
    addLinkSpy
      .mockImplementationOnce(
        () =>
          new Promise<string>((resolve, reject) => {
            deferredLinks.push({ resolve, reject });
          }),
      )
      .mockImplementationOnce(
        () =>
          new Promise<string>((resolve, reject) => {
            deferredLinks.push({ resolve, reject });
          }),
      );

    try {
      const { rerender } = render(
        <PowerSyncContext.Provider value={db}>
          <TicketDetail
            ticket={ticket}
            comments={[]}
            links={[]}
            currentUserId={operator.id}
            operators={[operator]}
            usersById={usersById}
          />
        </PowerSyncContext.Provider>,
      );

      expect(calls).toHaveLength(1);
      await act(async () => {
        calls[0].resolve(
          jsonResponse(
            makeSuggestionsResponse({
              priority: null,
              detail_fields: [],
              linked_tickets: [
                makeLinkedSuggestion({
                  ticket_id: peerId,
                  ticket_key: 'CHG-12',
                  title: 'Deploy proxy',
                  ticket_type: 'change_request',
                  status: 'completed',
                  link_type: 'caused_by',
                  confidence: 0.81,
                }),
              ],
            }),
          ),
        );
      });

      const acceptBtn = (await screen.findByRole('button', {
        name: 'Accept suggested Caused By link to CHG-12',
      })) as HTMLButtonElement;
      expect(acceptBtn.disabled).toBe(false);

      // Rapid double-click while the first write is pending must only invoke addLinkOptimistic once.
      fireEvent.click(acceptBtn);
      fireEvent.click(acceptBtn);
      expect(acceptBtn.disabled).toBe(true);
      expect(mutations.addLinkOptimistic).toHaveBeenCalledTimes(1);

      // Clicking again while disabled / in-flight still does nothing.
      fireEvent.click(acceptBtn);
      expect(mutations.addLinkOptimistic).toHaveBeenCalledTimes(1);

      // Rejecting the write displays the error and re-enables the Accept button for retry.
      await act(async () => {
        deferredLinks[0].reject(new Error('SQLite write locked'));
        await Promise.resolve();
      });

      const alert = await screen.findByRole('alert');
      expect(alert.textContent).toContain('SQLite write locked');
      expect(acceptBtn.disabled).toBe(false);

      // Retrying succeeds and stays disabled until `links` refreshes.
      fireEvent.click(acceptBtn);
      expect(acceptBtn.disabled).toBe(true);
      expect(mutations.addLinkOptimistic).toHaveBeenCalledTimes(2);

      await act(async () => {
        deferredLinks[1].resolve('01950000-0000-7000-8000-000000000999');
        await Promise.resolve();
      });

      expect(screen.queryByRole('alert')).toBeNull();
      expect(acceptBtn.disabled).toBe(true);
      fireEvent.click(acceptBtn);
      expect(mutations.addLinkOptimistic).toHaveBeenCalledTimes(2);

      // Once PowerSync emits the refreshed `links` prop, the suggestion is filtered out.
      rerender(
        <PowerSyncContext.Provider value={db}>
          <TicketDetail
            ticket={ticket}
            comments={[]}
            links={[
              makeLink({
                id: '01950000-0000-7000-8000-000000000999',
                source_ticket_id: ticket.id,
                target_ticket_id: peerId,
                link_type: 'caused_by',
              }),
            ]}
            currentUserId={operator.id}
            operators={[operator]}
            usersById={usersById}
          />
        </PowerSyncContext.Provider>,
      );

      expect(screen.queryByRole('button', { name: 'Accept suggested Caused By link to CHG-12' })).toBeNull();

      // If that link is later removed, the suggestion reappears with Accept re-enabled.
      rerender(
        <PowerSyncContext.Provider value={db}>
          <TicketDetail
            ticket={ticket}
            comments={[]}
            links={[]}
            currentUserId={operator.id}
            operators={[operator]}
            usersById={usersById}
          />
        </PowerSyncContext.Provider>,
      );

      const reappearedAcceptBtn = screen.getByRole('button', {
        name: 'Accept suggested Caused By link to CHG-12',
      }) as HTMLButtonElement;
      expect(reappearedAcceptBtn.disabled).toBe(false);
    } finally {
      if (previousImpl) {
        addLinkSpy.mockImplementation(previousImpl);
      }
    }
  });

  it('guards formatConfidencePercent, non-object array details, and manual detail edits while accept is awaiting', async () => {
    expect(formatConfidencePercent(0.846)).toBe('85%');
    expect(formatConfidencePercent(1.5)).toBe('100%');
    expect(formatConfidencePercent(-0.3)).toBe('0%');
    expect(formatConfidencePercent(Number.NaN)).toBe('0%');
    expect(formatConfidencePercent(Number.POSITIVE_INFINITY)).toBe('0%');

    const { fetchMock, calls } = createControlledFetch();
    globalThis.fetch = fetchMock as typeof fetch;

    const { db } = makeMockDb();
    const operator = makeOperatorUser();
    const usersById = new Map([[operator.id, operator]]);

    // Array-shaped details must not leak numeric array indices into suggestion requests.
    const malformedTicket = makeIncidentTicket({
      details: ['unexpected-array-entry'] as unknown as TicketRecord<'incident'>['details'],
    });

    let resolveWrite!: () => void;
    const updateSpy = vi.mocked(mutations.updateTicketOptimistic);
    const previousImpl = updateSpy.getMockImplementation();
    updateSpy.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          resolveWrite = resolve;
        }),
    );

    try {
      render(
        <PowerSyncContext.Provider value={db}>
          <TicketDetail
            ticket={malformedTicket}
            comments={[]}
            links={[]}
            currentUserId={operator.id}
            operators={[operator]}
            usersById={usersById}
          />
        </PowerSyncContext.Provider>,
      );

      expect(calls).toHaveLength(1);
      expect(calls[0].body.details).toEqual({});

      await act(async () => {
        calls[0].resolve(
          jsonResponse(
            makeSuggestionsResponse({
              priority: null,
              detail_fields: [{ field: 'severity', value: 'sev1', confidence: Number.NaN }],
              linked_tickets: [],
            }),
          ),
        );
      });

      expect(await screen.findByText('0%')).toBeTruthy();

      const acceptBtn = screen.getByRole('button', { name: 'Accept suggested Severity Sev1' });
      fireEvent.click(acceptBtn);

      // Operator manually chooses 'sev2' while accept write for 'sev1' is still awaiting.
      selectRadixOption(/^severity$/i, 'Sev2');
      const severityTrigger = screen.getByRole('combobox', { name: /^severity$/i });
      expect(severityTrigger.textContent).toContain('Sev2');

      await act(async () => {
        resolveWrite();
        await Promise.resolve();
      });

      // Manual edit must not be overwritten by the earlier pending accept resolving.
      expect(severityTrigger.textContent).toContain('Sev2');
    } finally {
      if (previousImpl) {
        updateSpy.mockImplementation(previousImpl);
      }
    }
  });
});
