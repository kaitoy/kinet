import { formatDetailOptionLabel, getDetailFieldOptions } from '../shared/ticketSchema';
import {
  TICKET_STATUSES,
  TICKET_TYPES,
  type TicketFieldDefinition,
  type TicketType,
  type UserGroupRecord,
  type UserRecord,
} from '../shared/types';

/** A value offered by a ticket field select; `''` means unset. */
export interface FieldSelectOption {
  /** Stored value (`''` for unset). */
  value: string;
  /** Visible option label. */
  label: string;
}

/**
 * Assignee select options: Unassigned, then the current assignee when they are
 * no longer an assignable operator, then the operators.
 */
export function buildAssigneeOptions(
  operators: readonly UserRecord[],
  usersById: Map<string, UserRecord>,
  currentId: string | null,
): FieldSelectOption[] {
  const formerAssignee =
    currentId && !operators.some((op) => op.id === currentId)
      ? [{ value: currentId, label: usersById.get(currentId)?.display_name ?? currentId }]
      : [];
  return [
    { value: '', label: 'Unassigned' },
    ...formerAssignee,
    ...operators.map((op) => ({ value: op.id, label: op.display_name })),
  ];
}

/** Group select options: No group, then active groups plus the current one (marked inactive). */
export function buildGroupOptions(
  groups: readonly UserGroupRecord[],
  currentId: string | null,
): FieldSelectOption[] {
  return [
    { value: '', label: 'No group' },
    ...groups
      .filter((g) => g.is_active || g.id === currentId)
      .map((g) => ({ value: g.id, label: g.is_active ? g.name : `${g.name} (Inactive)` })),
  ];
}

/**
 * Options for a `select` or `boolean` custom detail field: Not set, then Yes/No
 * or the field's active options plus the current value (marked inactive).
 */
export function buildDetailSelectOptions(
  field: TicketFieldDefinition,
  currentValue: string,
): FieldSelectOption[] {
  const values =
    field.field_kind === 'boolean'
      ? [
          { value: 'true', label: 'Yes' },
          { value: 'false', label: 'No' },
        ]
      : getDetailFieldOptions(field, currentValue ? [currentValue] : []).map((opt) => ({
          value: opt.option_key,
          label: formatDetailOptionLabel(field, opt.option_key, { markInactive: true }),
        }));
  return [{ value: '', label: 'Not set' }, ...values];
}

export interface DetailFieldSpec {
  key: string;
  label: string;
  kind: 'enum' | 'text' | 'textarea' | 'iso8601';
  options?: readonly string[];
  placeholder?: string;
}

export const TICKET_DETAIL_FIELDS: Record<TicketType, readonly DetailFieldSpec[]> = {
  incident: [
    {
      key: 'severity',
      label: 'Severity',
      kind: 'enum',
      options: ['sev1', 'sev2', 'sev3', 'sev4'],
    },
    {
      key: 'impact',
      label: 'Impact',
      kind: 'text',
      placeholder: 'Affected customer workflows or scope',
    },
    {
      key: 'affected_service',
      label: 'Affected Service',
      kind: 'text',
      placeholder: 'e.g. checkout-api',
    },
    {
      key: 'detected_at',
      label: 'Detected At',
      kind: 'iso8601',
      placeholder: '2026-12-05T09:00:00Z',
    },
    {
      key: 'mitigated_at',
      label: 'Mitigated At',
      kind: 'iso8601',
      placeholder: '2026-12-05T09:30:00Z',
    },
    {
      key: 'resolved_at',
      label: 'Resolved At',
      kind: 'iso8601',
      placeholder: '2026-12-05T10:00:00Z',
    },
  ],
  change_request: [
    {
      key: 'change_type',
      label: 'Change Type',
      kind: 'enum',
      options: ['standard', 'normal', 'emergency'],
    },
    {
      key: 'risk_level',
      label: 'Risk Level',
      kind: 'enum',
      options: ['low', 'medium', 'high'],
    },
    {
      key: 'planned_start_at',
      label: 'Planned Start At',
      kind: 'iso8601',
      placeholder: '2026-12-06T01:00:00Z',
    },
    {
      key: 'planned_end_at',
      label: 'Planned End At',
      kind: 'iso8601',
      placeholder: '2026-12-06T02:00:00Z',
    },
    {
      key: 'rollback_plan',
      label: 'Rollback Plan',
      kind: 'textarea',
      placeholder: 'Steps to safely revert if verification fails',
    },
  ],
  inquiry: [
    {
      key: 'category',
      label: 'Category',
      kind: 'text',
      placeholder: 'e.g. billing, access, vpn',
    },
    {
      key: 'channel',
      label: 'Channel',
      kind: 'enum',
      options: ['portal', 'email', 'chat', 'phone'],
    },
  ],
  problem: [
    {
      key: 'affected_service',
      label: 'Affected Service',
      kind: 'text',
      placeholder: 'e.g. auth-api',
    },
    {
      key: 'root_cause',
      label: 'Root Cause',
      kind: 'textarea',
      placeholder: 'Confirmed underlying cause',
    },
    {
      key: 'workaround',
      label: 'Workaround',
      kind: 'textarea',
      placeholder: 'Temporary mitigation for operators',
    },
  ],
  release: [
    {
      key: 'version_tag',
      label: 'Version Tag',
      kind: 'text',
      placeholder: 'e.g. v1.4.2',
    },
    {
      key: 'environment',
      label: 'Environment',
      kind: 'text',
      placeholder: 'e.g. production',
    },
    {
      key: 'planned_release_at',
      label: 'Planned Release At',
      kind: 'iso8601',
      placeholder: '2026-12-07T10:00:00Z',
    },
    {
      key: 'released_at',
      label: 'Released At',
      kind: 'iso8601',
      placeholder: '2026-12-07T10:15:00Z',
    },
    {
      key: 'release_notes',
      label: 'Release Notes',
      kind: 'textarea',
      placeholder: 'Summary of included changes and verification notes',
    },
  ],
  request: [
    {
      key: 'request_category',
      label: 'Request Category',
      kind: 'text',
      placeholder: 'e.g. access, hardware, account',
    },
    {
      key: 'target_system',
      label: 'Target System',
      kind: 'text',
      placeholder: 'e.g. github, okta, aws',
    },
    {
      key: 'requested_due_at',
      label: 'Requested Due At',
      kind: 'iso8601',
      placeholder: '2026-12-10',
    },
  ],
};

export const ALL_TICKET_STATUSES: readonly string[] = Array.from(
  new Set(TICKET_TYPES.flatMap((type) => TICKET_STATUSES[type])),
);

export function formatSnakeLabel(value: string): string {
  return value
    .split('_')
    .map((part) => (part.length > 0 ? part[0].toUpperCase() + part.slice(1) : part))
    .join(' ');
}

export function formatRelativeTime(isoTimestamp: string): string {
  const timestampMs = Date.parse(isoTimestamp);
  if (Number.isNaN(timestampMs)) {
    return isoTimestamp;
  }
  const diffSeconds = Math.max(0, Math.floor((Date.now() - timestampMs) / 1000));
  if (diffSeconds < 60) {
    return 'just now';
  }
  const diffMinutes = Math.floor(diffSeconds / 60);
  if (diffMinutes < 60) {
    return `${diffMinutes}m ago`;
  }
  const diffHours = Math.floor(diffMinutes / 60);
  if (diffHours < 24) {
    return `${diffHours}h ago`;
  }
  const diffDays = Math.floor(diffHours / 24);
  if (diffDays < 30) {
    return `${diffDays}d ago`;
  }
  return new Date(timestampMs).toISOString().slice(0, 10);
}

export function formatTimestamp(isoTimestamp: string | null | undefined): string {
  if (!isoTimestamp) {
    return '—';
  }
  const parsed = Date.parse(isoTimestamp);
  if (Number.isNaN(parsed)) {
    return isoTimestamp;
  }
  return new Date(parsed).toLocaleString();
}

const ISO8601_DATE_OR_DATETIME_RE =
  /^\d{4}-\d{2}-\d{2}(?:T\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:\d{2})?)?$/;

export function isValidIso8601Input(raw: string): boolean {
  if (!ISO8601_DATE_OR_DATETIME_RE.test(raw)) {
    return false;
  }
  const [year, month, day] = raw.slice(0, 10).split('-').map(Number);
  const calendarDate = new Date(Date.UTC(year, month - 1, day));
  if (
    calendarDate.getUTCFullYear() !== year ||
    calendarDate.getUTCMonth() !== month - 1 ||
    calendarDate.getUTCDate() !== day
  ) {
    return false;
  }
  return !Number.isNaN(Date.parse(raw));
}

export function buildDetailsDraft(
  ticketType: TicketType,
  details?: Record<string, unknown> | null,
): Record<string, string> {
  const draft: Record<string, string> = {};
  for (const field of TICKET_DETAIL_FIELDS[ticketType]) {
    const raw = details?.[field.key];
    draft[field.key] = typeof raw === 'string' ? raw : '';
  }
  return draft;
}

export function buildDetailsUpdatePatch(
  ticketType: TicketType,
  draft: Record<string, string>,
): { details: Record<string, string | null>; error: string | null } {
  const details: Record<string, string | null> = {};
  for (const field of TICKET_DETAIL_FIELDS[ticketType]) {
    const trimmed = (draft[field.key] ?? '').trim();
    if (!trimmed) {
      details[field.key] = null;
      continue;
    }
    if (field.kind === 'iso8601' && !isValidIso8601Input(trimmed)) {
      return {
        details: {},
        error: `${field.label} must be a valid ISO-8601 date or timestamp (e.g. 2026-12-05T09:00:00Z).`,
      };
    }
    details[field.key] = trimmed;
  }
  return { details, error: null };
}

export function buildDetailsCreatePayload(
  ticketType: TicketType,
  draft: Record<string, string>,
): { details: Record<string, string>; error: string | null } {
  const details: Record<string, string> = {};
  for (const field of TICKET_DETAIL_FIELDS[ticketType]) {
    const trimmed = (draft[field.key] ?? '').trim();
    if (!trimmed) {
      continue;
    }
    if (field.kind === 'iso8601' && !isValidIso8601Input(trimmed)) {
      return {
        details: {},
        error: `${field.label} must be a valid ISO-8601 date or timestamp (e.g. 2026-12-05T09:00:00Z).`,
      };
    }
    details[field.key] = trimmed;
  }
  return { details, error: null };
}

const MODAL_OVERLAY_SELECTOR = '[role="dialog"], [role="alertdialog"], dialog[open]';

const OPEN_MENU_OR_LISTBOX_SELECTOR = [
  '[role="listbox"]:not([data-state="closed"]):not([hidden])',
  '[role="menu"]:not([data-state="closed"]):not([hidden])',
  '[data-slot="select-content"]:not([data-state="closed"]):not([hidden])',
  '[data-slot="dropdown-menu-content"]:not([data-state="closed"]):not([hidden])',
].join(', ');

const EDITABLE_OR_OVERLAY_SELECTOR = [
  'dialog[open]',
  '[role="dialog"]',
  '[role="alertdialog"]',
  '[role="listbox"]',
  '[role="menu"]',
  '[data-slot="dialog-content"]',
  '[data-slot="select-content"]',
  '[data-slot="dropdown-menu-content"]',
].join(', ');

/**
 * Returns `true` when a modal dialog overlay (`[role="dialog"]`, `[role="alertdialog"]`,
 * or native `dialog[open]`) is currently mounted in the document so global single-key
 * workbench shortcuts remain suppressed even if focus lands on `document.body`.
 */
export function hasOpenModalOverlay(): boolean {
  if (typeof document === 'undefined') {
    return false;
  }
  return Boolean(document.querySelector(MODAL_OVERLAY_SELECTOR));
}

/**
 * Returns `true` when an open Radix listbox or menu overlay is mounted in the document
 * so single-key workbench navigation stays suppressed while dropdown menus or selects are open.
 */
export function hasOpenMenuOverlay(): boolean {
  if (typeof document === 'undefined') {
    return false;
  }
  return Boolean(document.querySelector(OPEN_MENU_OR_LISTBOX_SELECTOR));
}

/**
 * Returns `true` when a keyboard event originates from an editable form control
 * (`INPUT`, `TEXTAREA`, `SELECT`, `contentEditable`) or from inside an open modal,
 * listbox, or menu overlay so single-key workspace shortcuts do not misfire.
 */
export function isEditableKeyboardTarget(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) {
    return false;
  }
  if (target instanceof HTMLElement && target.isContentEditable) {
    return true;
  }
  const tag = target.tagName;
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') {
    return true;
  }
  return Boolean(target.closest(EDITABLE_OR_OVERLAY_SELECTOR));
}
