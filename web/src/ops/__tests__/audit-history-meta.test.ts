import { afterEach, describe, expect, it, vi } from 'vitest';
import { ApiClientError, apiFetch, setAccessToken } from '@/shared/api';
import { DEFAULT_TICKET_SCHEMA } from '@/shared/ticketSchema';
import type { TicketAuditLogRecord } from '@/shared/types';
import {
  buildAuditLogsPath,
  extractAuditReferenceIds,
  formatAuditActionLabel,
  formatAuditDiffValue,
  formatAuditFieldLabel,
} from '../auditHistoryMeta';

const originalFetch = globalThis.fetch;

afterEach(() => {
  globalThis.fetch = originalFetch;
  setAccessToken(null);
});

describe('auditHistoryMeta', () => {
  it('builds encoded audit log query paths with limit, offset, sort, action q, and field', () => {
    expect(
      buildAuditLogsPath('ticket/1', {
        limit: 20,
        offset: 40,
        sort: 'created_at',
        action: 'status_changed',
        field: 'details.severity',
      }),
    ).toBe(
      '/api/v1/tickets/ticket%2F1/audit-logs?limit=20&offset=40&s=created_at&q=action%3Aeq%3Astatus_changed&field=details.severity',
    );

    expect(buildAuditLogsPath('abc', { limit: 20, offset: 0 })).toBe(
      '/api/v1/tickets/abc/audit-logs?limit=20&offset=0',
    );
  });

  it('formats known audit actions and falls back to title case for unknown actions', () => {
    expect(formatAuditActionLabel('created')).toBe('Created');
    expect(formatAuditActionLabel('status_changed')).toBe('Status Changed');
    expect(formatAuditActionLabel('comment_added')).toBe('Comment Added');
    expect(formatAuditActionLabel('link_removed')).toBe('Link Removed');
    expect(formatAuditActionLabel('custom_event')).toBe('Custom Event');
  });

  it('resolves core and dynamic schema detail field labels', () => {
    expect(formatAuditFieldLabel('assignee_id', 'incident', DEFAULT_TICKET_SCHEMA)).toBe(
      'Assignee',
    );
    expect(formatAuditFieldLabel('target_ticket_id', 'incident', DEFAULT_TICKET_SCHEMA)).toBe(
      'Target Ticket',
    );
    expect(formatAuditFieldLabel('is_archived', 'incident', DEFAULT_TICKET_SCHEMA)).toBe(
      'Archived',
    );
    expect(formatAuditFieldLabel('details.severity', 'incident', DEFAULT_TICKET_SCHEMA)).toBe(
      'Severity',
    );
    expect(
      formatAuditFieldLabel('details.custom_region', 'incident', DEFAULT_TICKET_SCHEMA),
    ).toBe('Custom Region');
  });

  it('formats diff values using resolved users, resolved tickets, schema labels, and null fallbacks', () => {
    const userId = '01950000-0000-7000-8000-000000000001';
    const missingUserId = '01950000-0000-7000-8000-000000000099';
    const ticketId = '01950000-0000-7000-8000-000000000101';
    const ctx = {
      ticketType: 'incident' as const,
      schema: DEFAULT_TICKET_SCHEMA,
      userNames: new Map([[userId, 'Alice Ops']]),
      ticketNames: new Map([[ticketId, { id: ticketId, ticket_key: 'PRB-42', title: 'DB lock' }]]),
    };

    expect(formatAuditDiffValue('assignee_id', userId, ctx)).toBe('Alice Ops');
    expect(formatAuditDiffValue('assignee_id', missingUserId, ctx)).toBe(missingUserId);
    expect(formatAuditDiffValue('assignee_id', null, ctx)).toBe('—');
    expect(formatAuditDiffValue('target_ticket_id', ticketId, ctx)).toBe('PRB-42 — DB lock');
    expect(formatAuditDiffValue('status', 'in_progress', ctx)).toBe('In Progress');
    expect(formatAuditDiffValue('priority', 'urgent', ctx)).toBe('Urgent');
    expect(formatAuditDiffValue('link_type', 'caused_by', ctx)).toBe('Caused By');
    expect(formatAuditDiffValue('visibility', 'internal', ctx)).toBe('Internal');
    expect(formatAuditDiffValue('is_archived', true, ctx)).toBe('Yes');
    expect(formatAuditDiffValue('is_archived', false, ctx)).toBe('No');
  });

  it('extracts deduplicated user and ticket reference UUIDs from audit diffs', () => {
    const u1 = '01950000-0000-7000-8000-000000000001';
    const u2 = '01950000-0000-7000-8000-000000000002';
    const t1 = '01950000-0000-7000-8000-000000000101';
    const entries: TicketAuditLogRecord[] = [
      {
        id: '01950000-0000-7000-8000-000000000501',
        ticket_id: '01950000-0000-7000-8000-000000000100',
        actor_id: u1,
        actor_display_name: 'Alice',
        action: 'updated',
        diffs: {
          assignee_id: { before: u1, after: u2 },
          requester_id: { before: null, after: u1 },
        },
        request_id: null,
        created_at: '2026-12-05T08:00:00Z',
      },
      {
        id: '01950000-0000-7000-8000-000000000502',
        ticket_id: '01950000-0000-7000-8000-000000000100',
        actor_id: u1,
        actor_display_name: 'Alice',
        action: 'link_added',
        diffs: {
          target_ticket_id: { before: null, after: t1 },
        },
        request_id: null,
        created_at: '2026-12-05T08:05:00Z',
      },
    ];

    expect(extractAuditReferenceIds(entries)).toEqual({
      userIds: [u1, u2],
      ticketIds: [t1],
    });
  });

  it('parses enveloped { meta, data: null, error: { code, message } } errors in apiFetch', async () => {
    setAccessToken('ops-token');
    globalThis.fetch = vi.fn(async () => {
      return new Response(
        JSON.stringify({
          meta: {
            request_id: 'req-1',
            received_at: '2026-12-19T00:00:00Z',
            responded_at: '2026-12-19T00:00:01Z',
          },
          data: null,
          error: {
            code: 'validation_error',
            message: "unknown field 'bogus'",
          },
        }),
        { status: 400, headers: { 'Content-Type': 'application/json' } },
      );
    }) as typeof fetch;

    await expect(apiFetch('/api/v1/tickets/123/audit-logs?q=bogus:eq:1')).rejects.toMatchObject({
      name: 'ApiClientError',
      status: 400,
      code: 'validation_error',
      message: "unknown field 'bogus'",
    } satisfies Partial<ApiClientError>);
  });
});
