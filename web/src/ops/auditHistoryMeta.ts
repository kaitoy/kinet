import {
  formatPriorityLabel,
  formatStatusLabel,
  getDetailFields,
} from '@/shared/ticketSchema';
import {
  TICKET_TYPE_LABELS,
  type ResolvedTicketName,
  type TicketAuditLogRecord,
  type TicketSchemaBundle,
  type TicketType,
} from '@/shared/types';
import { formatSnakeLabel } from './ticketFieldMeta';

/** Query options used to construct `GET /api/v1/tickets/{id}/audit-logs` URLs. */
export interface AuditLogsPathParams {
  /** Page size (`1..=1000`). */
  limit: number;
  /** Zero-based offset (`>= 0`). */
  offset: number;
  /** Optional `s` sort parameter (e.g. `created_at` or `-created_at`). */
  sort?: string;
  /** Optional exact action filter mapped to `q=action:eq:<action>`. */
  action?: string;
  /** Optional JSONB diff key presence filter mapped to `field=<key>`. */
  field?: string;
}

/** Context required to format human-readable audit diff values. */
export interface AuditDiffFormatContext {
  /** Ticket type of the inspected ticket for status and detail-field option lookup. */
  ticketType: TicketType;
  /** Active dynamic ticket schema bundle. */
  schema: TicketSchemaBundle;
  /** Resolved user display names keyed by user UUID. */
  userNames: ReadonlyMap<string, string>;
  /** Resolved ticket summaries keyed by ticket UUID. */
  ticketNames: ReadonlyMap<string, ResolvedTicketName>;
  /** Known user group names keyed by group UUID. */
  groupNames?: ReadonlyMap<string, string>;
}

/** Selectable audit action filter options shown in the Audit History toolbar. */
export const AUDIT_ACTION_OPTIONS: readonly { value: string; label: string }[] = [
  { value: 'created', label: 'Created' },
  { value: 'updated', label: 'Updated' },
  { value: 'status_changed', label: 'Status Changed' },
  { value: 'reopened', label: 'Reopened' },
  { value: 'comment_added', label: 'Comment Added' },
  { value: 'comment_edited', label: 'Comment Edited' },
  { value: 'link_added', label: 'Link Added' },
  { value: 'link_removed', label: 'Link Removed' },
  { value: 'attachment_added', label: 'Attachment Added' },
  { value: 'attachment_removed', label: 'Attachment Removed' },
  { value: 'watcher_added', label: 'Watcher Added' },
  { value: 'watcher_removed', label: 'Watcher Removed' },
  { value: 'participant_added', label: 'Participant Added' },
  { value: 'participant_removed', label: 'Participant Removed' },
  { value: 'approval_requested', label: 'Approval Requested' },
  { value: 'approval_approved', label: 'Approved' },
  { value: 'approval_rejected', label: 'Rejected' },
  { value: 'approval_cancelled', label: 'Approval Cancelled' },
  { value: 'approval_overridden', label: 'Approval Overridden' },
  { value: 'approval_approvers_changed', label: 'Approvers Changed' },
];

const ACTION_LABELS: Readonly<Record<string, string>> = Object.fromEntries(
  AUDIT_ACTION_OPTIONS.map((item) => [item.value, item.label]),
);

const CORE_FIELD_LABELS: Readonly<Record<string, string>> = {
  ticket_key: 'Ticket Key',
  ticket_type: 'Ticket Type',
  title: 'Title',
  description: 'Description',
  status: 'Status',
  priority: 'Priority',
  assignee_id: 'Assignee',
  assignee_group_id: 'Group',
  requester_id: 'Requester',
  requester_email: 'Requester Email',
  requester_name: 'Requester Name',
  user_id: 'User',
  is_archived: 'Archived',
  details: 'Details',
  comment_id: 'Comment ID',
  visibility: 'Visibility',
  body: 'Comment Body',
  link_id: 'Link ID',
  target_ticket_id: 'Target Ticket',
  link_type: 'Link Type',
  attachment_id: 'Attachment ID',
  filename: 'File Name',
  content_type: 'Content Type',
  size_bytes: 'Size (bytes)',
  sha256: 'SHA-256',
  approver_ids: 'Approvers',
  required_count: 'Required Approvals',
};

const USER_REFERENCE_FIELDS = new Set(['assignee_id', 'requester_id', 'user_id', 'approver_ids']);
const TICKET_REFERENCE_FIELDS = new Set(['target_ticket_id']);
const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * Construct the encoded `GET /api/v1/tickets/{id}/audit-logs` path with `a2flow`-style
 * query parameters (`limit`, `offset`, `s`, `q`, `field`).
 */
export function buildAuditLogsPath(ticketId: string, params: AuditLogsPathParams): string {
  const qs = new URLSearchParams();
  qs.set('limit', String(params.limit));
  qs.set('offset', String(params.offset));
  if (params.sort?.trim()) {
    qs.set('s', params.sort.trim());
  }
  if (params.action?.trim()) {
    qs.append('q', `action:eq:${params.action.trim()}`);
  }
  if (params.field?.trim()) {
    qs.append('field', params.field.trim());
  }
  return `/api/v1/tickets/${encodeURIComponent(ticketId)}/audit-logs?${qs.toString()}`;
}

/** Format an audit action key (e.g. `status_changed`) into a readable label. */
export function formatAuditActionLabel(action: string): string {
  return ACTION_LABELS[action] ?? formatSnakeLabel(action);
}

/**
 * Format an audit diff field key into a readable label using core field mappings and the active
 * dynamic `TicketSchemaBundle` for `details.<key>` paths.
 */
export function formatAuditFieldLabel(
  field: string,
  ticketType: TicketType,
  schema: TicketSchemaBundle,
): string {
  if (field in CORE_FIELD_LABELS) {
    return CORE_FIELD_LABELS[field];
  }
  if (field.startsWith('details.')) {
    const detailKey = field.slice('details.'.length);
    const detailField = getDetailFields(schema, ticketType, { includeInactive: true }).find(
      (item) => item.field_key === detailKey,
    );
    return detailField?.label ?? formatSnakeLabel(detailKey);
  }
  return formatSnakeLabel(field);
}

/**
 * Format an audit diff value (`before` or `after`) into human-readable text using resolved user
 * display names, resolved ticket keys/titles, and dynamic schema option labels.
 */
export function formatAuditDiffValue(
  field: string,
  value: unknown,
  ctx: AuditDiffFormatContext,
): string {
  if (value === null || value === undefined || value === '') {
    return '—';
  }
  if (typeof value === 'boolean') {
    return value ? 'Yes' : 'No';
  }
  if (Array.isArray(value) && USER_REFERENCE_FIELDS.has(field)) {
    return value.map((item) => formatAuditDiffValue(field, item, ctx)).join(', ') || '—';
  }
  if (typeof value === 'string') {
    if (USER_REFERENCE_FIELDS.has(field)) {
      return ctx.userNames.get(value) ?? value;
    }
    if (field === 'assignee_group_id') {
      return ctx.groupNames?.get(value) ?? value;
    }
    if (TICKET_REFERENCE_FIELDS.has(field)) {
      const resolved = ctx.ticketNames.get(value);
      return resolved ? `${resolved.ticket_key} — ${resolved.title}` : value;
    }
    if (field === 'status') {
      return formatStatusLabel(ctx.schema, ctx.ticketType, value);
    }
    if (field === 'priority') {
      return formatPriorityLabel(ctx.schema, value);
    }
    if (field === 'ticket_type' && value in TICKET_TYPE_LABELS) {
      return TICKET_TYPE_LABELS[value as TicketType];
    }
    if (['link_type', 'visibility', 'approval_status', 'decision'].includes(field)) {
      return formatSnakeLabel(value);
    }
    if (field.startsWith('details.')) {
      const detailKey = field.slice('details.'.length);
      const detailField = getDetailFields(ctx.schema, ctx.ticketType, {
        includeInactive: true,
      }).find((item) => item.field_key === detailKey);
      const option = detailField?.options.find((opt) => opt.option_key === value);
      if (option) {
        return option.label;
      }
    }
    return value;
  }
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}

/**
 * Extract deduplicated user UUIDs (`assignee_id`, `requester_id`, `user_id`, `approver_ids`) and ticket UUIDs
 * (`target_ticket_id`) appearing across `before`/`after` values of audit log entries.
 */
export function extractAuditReferenceIds(entries: readonly TicketAuditLogRecord[]): {
  userIds: string[];
  ticketIds: string[];
} {
  const userIds = new Set<string>();
  const ticketIds = new Set<string>();

  for (const entry of entries) {
    for (const [field, diff] of Object.entries(entry.diffs ?? {})) {
      const candidates = [diff?.before, diff?.after].flat();
      if (USER_REFERENCE_FIELDS.has(field)) {
        for (const candidate of candidates) {
          if (typeof candidate === 'string' && UUID_RE.test(candidate)) {
            userIds.add(candidate);
          }
        }
      } else if (TICKET_REFERENCE_FIELDS.has(field)) {
        for (const candidate of candidates) {
          if (typeof candidate === 'string' && UUID_RE.test(candidate)) {
            ticketIds.add(candidate);
          }
        }
      }
    }
  }

  return {
    userIds: [...userIds],
    ticketIds: [...ticketIds],
  };
}
