import {
  mergeDetailsForSizeCheck,
  validateDetailTextLength,
  validateDetailsJsonSize,
} from './ticketTextLimits';
import {
  CLOSED_STATUSES,
  DEFAULT_INITIAL_STATUS,
  OPEN_STATUSES,
  PRIORITIES,
  REOPEN_TARGET_STATUS,
  TICKET_TYPES,
  type FieldKind,
  type FieldScope,
  type TicketFieldDefinition,
  type TicketFieldOption,
  type TicketSchemaBundle,
  type TicketType,
} from './types';

/** Draft form value for a single dynamic detail field (`multi_select` uses `string[]`; `boolean` uses `'' | 'true' | 'false'`). */
export type DetailDraftValue = string | string[];

/** Format a snake_case or slug identifier into Title Case words. */
export function formatSchemaSnakeLabel(value: string): string {
  return value
    .split(/[_-]/)
    .map((part) => (part.length > 0 ? part[0].toUpperCase() + part.slice(1) : part))
    .join(' ');
}

const ISO8601_DATE_OR_DATETIME_RE =
  /^\d{4}-\d{2}-\d{2}(?:T\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:\d{2})?)?$/;

/** Validate whether `raw` is a valid ISO-8601 date (`YYYY-MM-DD`) or datetime string. */
export function isValidSchemaIso8601(raw: string): boolean {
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

function makeDefaultOption(
  fieldId: string,
  key: string,
  order: number,
  flags: Partial<Pick<TicketFieldOption, 'is_closed' | 'is_initial' | 'is_reopen_target' | 'label'>> = {},
): TicketFieldOption {
  return {
    id: `${fieldId}-opt-${key}`,
    field_definition_id: fieldId,
    option_key: key,
    label: flags.label ?? formatSchemaSnakeLabel(key),
    description: null,
    display_order: order,
    is_active: true,
    is_closed: flags.is_closed ?? false,
    is_initial: flags.is_initial ?? false,
    is_reopen_target: flags.is_reopen_target ?? false,
  };
}

function makeDefaultDetailField(
  scope: FieldScope,
  key: string,
  label: string,
  fieldKind: FieldKind,
  displayOrder: number,
  opts: {
    placeholder?: string | null;
    requesterVisible?: boolean;
    optionKeys?: readonly string[];
  } = {},
): TicketFieldDefinition {
  const id = `default-${scope}-${key}`;
  return {
    id,
    field_key: key,
    label,
    scope,
    field_kind: fieldKind,
    storage_kind: 'detail',
    is_system: false,
    is_required: false,
    default_value: null,
    placeholder: opts.placeholder ?? null,
    display_order: displayOrder,
    requester_visible: opts.requesterVisible ?? false,
    is_active: true,
    options: (opts.optionKeys ?? []).map((optKey, index) => makeDefaultOption(id, optKey, index)),
  };
}

function buildDefaultSchema(): TicketSchemaBundle {
  const priorityFieldId = 'default-global-priority';
  const priorityField: TicketFieldDefinition = {
    id: priorityFieldId,
    field_key: 'priority',
    label: 'Priority',
    scope: 'global',
    field_kind: 'select',
    storage_kind: 'priority',
    is_system: true,
    is_required: true,
    default_value: 'medium',
    placeholder: null,
    display_order: 0,
    requester_visible: true,
    is_active: true,
    options: PRIORITIES.map((key, index) => makeDefaultOption(priorityFieldId, key, index)),
  };

  const statusFields: TicketFieldDefinition[] = TICKET_TYPES.map((ticketType) => {
    const fieldId = `default-${ticketType}-status`;
    const open = OPEN_STATUSES[ticketType];
    const closed = CLOSED_STATUSES[ticketType];
    const initialKey = DEFAULT_INITIAL_STATUS[ticketType];
    const reopenKey = REOPEN_TARGET_STATUS[ticketType];
    const options: TicketFieldOption[] = [
      ...open.map((key, idx) =>
        makeDefaultOption(fieldId, key, idx, {
          is_closed: false,
          is_initial: key === initialKey,
          is_reopen_target: key === reopenKey,
        }),
      ),
      ...closed.map((key, idx) =>
        makeDefaultOption(fieldId, key, open.length + idx, {
          is_closed: true,
          is_initial: false,
          is_reopen_target: false,
        }),
      ),
    ];
    return {
      id: fieldId,
      field_key: 'status',
      label: 'Status',
      scope: ticketType,
      field_kind: 'select',
      storage_kind: 'status',
      is_system: true,
      is_required: true,
      default_value: null,
      placeholder: null,
      display_order: 0,
      requester_visible: ticketType === 'inquiry' || ticketType === 'request',
      is_active: true,
      options,
    };
  });

  const detailFields: TicketFieldDefinition[] = [
    // Incident (6)
    makeDefaultDetailField('incident', 'severity', 'Severity', 'select', 1, {
      optionKeys: ['sev1', 'sev2', 'sev3', 'sev4'],
    }),
    makeDefaultDetailField('incident', 'impact', 'Impact', 'text', 2, {
      placeholder: 'Affected customer workflows or scope',
    }),
    makeDefaultDetailField('incident', 'affected_service', 'Affected Service', 'text', 3, {
      placeholder: 'e.g. checkout-api',
    }),
    makeDefaultDetailField('incident', 'detected_at', 'Detected At', 'datetime', 4, {
      placeholder: '2026-12-05T09:00:00Z',
    }),
    makeDefaultDetailField('incident', 'mitigated_at', 'Mitigated At', 'datetime', 5, {
      placeholder: '2026-12-05T09:30:00Z',
    }),
    makeDefaultDetailField('incident', 'resolved_at', 'Resolved At', 'datetime', 6, {
      placeholder: '2026-12-05T10:00:00Z',
    }),
    // Change Request (5)
    makeDefaultDetailField('change_request', 'change_type', 'Change Type', 'select', 1, {
      optionKeys: ['standard', 'normal', 'emergency'],
    }),
    makeDefaultDetailField('change_request', 'risk_level', 'Risk Level', 'select', 2, {
      optionKeys: ['low', 'medium', 'high'],
    }),
    makeDefaultDetailField('change_request', 'planned_start_at', 'Planned Start At', 'datetime', 3, {
      placeholder: '2026-12-06T01:00:00Z',
    }),
    makeDefaultDetailField('change_request', 'planned_end_at', 'Planned End At', 'datetime', 4, {
      placeholder: '2026-12-06T02:00:00Z',
    }),
    makeDefaultDetailField('change_request', 'rollback_plan', 'Rollback Plan', 'textarea', 5, {
      placeholder: 'Steps to safely revert if verification fails',
    }),
    // Inquiry (2)
    makeDefaultDetailField('inquiry', 'category', 'Category', 'text', 1, {
      placeholder: 'e.g. billing, access, vpn',
      requesterVisible: true,
    }),
    makeDefaultDetailField('inquiry', 'channel', 'Channel', 'select', 2, {
      requesterVisible: true,
      optionKeys: ['portal', 'email', 'chat', 'phone'],
    }),
    // Problem (3)
    makeDefaultDetailField('problem', 'affected_service', 'Affected Service', 'text', 1, {
      placeholder: 'e.g. auth-api',
    }),
    makeDefaultDetailField('problem', 'root_cause', 'Root Cause', 'textarea', 2, {
      placeholder: 'Confirmed underlying cause',
    }),
    makeDefaultDetailField('problem', 'workaround', 'Workaround', 'textarea', 3, {
      placeholder: 'Temporary mitigation for operators',
    }),
    // Release (5)
    makeDefaultDetailField('release', 'version_tag', 'Version Tag', 'text', 1, {
      placeholder: 'e.g. v1.4.2',
    }),
    makeDefaultDetailField('release', 'environment', 'Environment', 'text', 2, {
      placeholder: 'e.g. production',
    }),
    makeDefaultDetailField('release', 'planned_release_at', 'Planned Release At', 'datetime', 3, {
      placeholder: '2026-12-07T10:00:00Z',
    }),
    makeDefaultDetailField('release', 'released_at', 'Released At', 'datetime', 4, {
      placeholder: '2026-12-07T10:15:00Z',
    }),
    makeDefaultDetailField('release', 'release_notes', 'Release Notes', 'textarea', 5, {
      placeholder: 'Summary of included changes and verification notes',
    }),
    // Request (3)
    makeDefaultDetailField('request', 'request_category', 'Request Category', 'text', 1, {
      placeholder: 'e.g. access, hardware, account',
      requesterVisible: true,
    }),
    makeDefaultDetailField('request', 'target_system', 'Target System', 'text', 2, {
      placeholder: 'e.g. github, okta, aws',
      requesterVisible: true,
    }),
    makeDefaultDetailField('request', 'requested_due_at', 'Requested Due At', 'datetime', 3, {
      placeholder: '2026-12-10',
      requesterVisible: true,
    }),
  ];

  return {
    fields: [priorityField, ...statusFields, ...detailFields],
  };
}

/** Static fallback schema matching the database-seeded built-in definitions. */
export const DEFAULT_TICKET_SCHEMA: TicketSchemaBundle = buildDefaultSchema();

function sortByOrder<T extends { display_order: number; id: string }>(items: readonly T[]): T[] {
  return [...items].sort(
    (a, b) => a.display_order - b.display_order || a.id.localeCompare(b.id),
  );
}

/** Look up the global `priority` field definition in `schema`. */
export function getPriorityField(schema: TicketSchemaBundle): TicketFieldDefinition | undefined {
  return (
    schema.fields.find((f) => f.storage_kind === 'priority') ??
    DEFAULT_TICKET_SCHEMA.fields.find((f) => f.storage_kind === 'priority')
  );
}

/** Look up the `status` field definition for `ticketType` in `schema`. */
export function getStatusField(
  schema: TicketSchemaBundle,
  ticketType: TicketType,
): TicketFieldDefinition | undefined {
  return (
    schema.fields.find((f) => f.storage_kind === 'status' && f.scope === ticketType) ??
    DEFAULT_TICKET_SCHEMA.fields.find((f) => f.storage_kind === 'status' && f.scope === ticketType)
  );
}

function selectOptionsWithCurrent(
  options: readonly TicketFieldOption[],
  opts: { includeInactive?: boolean; includeCurrentKey?: string | null } = {},
): TicketFieldOption[] {
  const ordered = sortByOrder(options);
  const filtered = opts.includeInactive
    ? ordered
    : [
        ...ordered.filter((opt) => opt.is_active),
        ...ordered.filter((opt) => !opt.is_active && opt.option_key === opts.includeCurrentKey),
      ];
  if (
    opts.includeCurrentKey &&
    !filtered.some((opt) => opt.option_key === opts.includeCurrentKey)
  ) {
    filtered.push({
      id: `historical-${opts.includeCurrentKey}`,
      field_definition_id: options[0]?.field_definition_id ?? 'historical',
      option_key: opts.includeCurrentKey,
      label: formatSchemaSnakeLabel(opts.includeCurrentKey),
      description: null,
      display_order: 9999,
      is_active: false,
      is_closed: false,
      is_initial: false,
      is_reopen_target: false,
    });
  }
  return filtered;
}

/** Return ordered priority options from `schema`. */
export function getPriorityOptions(
  schema: TicketSchemaBundle,
  opts?: { includeInactive?: boolean; includeCurrentKey?: string | null },
): TicketFieldOption[] {
  const field = getPriorityField(schema);
  return field ? selectOptionsWithCurrent(field.options, opts) : [];
}

/** Return ordered status options for `ticketType` from `schema`. */
export function getStatusOptions(
  schema: TicketSchemaBundle,
  ticketType: TicketType,
  opts?: { includeInactive?: boolean; includeCurrentKey?: string | null },
): TicketFieldOption[] {
  const field = getStatusField(schema, ticketType);
  return field ? selectOptionsWithCurrent(field.options, opts) : [];
}

/** Return deduplicated status options across `ticketTypes`, by default all ("All Tickets" filters). */
export function getAllStatusOptions(
  schema: TicketSchemaBundle,
  opts?: { includeInactive?: boolean },
  ticketTypes: readonly TicketType[] = TICKET_TYPES,
): TicketFieldOption[] {
  const seen = new Set<string>();
  const result: TicketFieldOption[] = [];
  for (const ticketType of ticketTypes) {
    for (const opt of getStatusOptions(schema, ticketType, opts)) {
      if (!seen.has(opt.option_key)) {
        seen.add(opt.option_key);
        result.push(opt);
      }
    }
  }
  return result;
}

/** Return the active default priority key from `schema`. */
export function getDefaultPriority(schema: TicketSchemaBundle): string {
  const field = getPriorityField(schema);
  if (field) {
    const active = sortByOrder(field.options).filter((o) => o.is_active);
    if (typeof field.default_value === 'string') {
      const match = active.find((o) => o.option_key === field.default_value);
      if (match) {
        return match.option_key;
      }
    }
    if (active[0]) {
      return active[0].option_key;
    }
  }
  return 'medium';
}

/** Return the active `is_initial = true` status key for `ticketType`. */
export function getInitialStatus(schema: TicketSchemaBundle, ticketType: TicketType): string {
  const field = getStatusField(schema, ticketType);
  if (field) {
    const ordered = sortByOrder(field.options);
    const initial = ordered.find((o) => o.is_active && o.is_initial);
    if (initial) {
      return initial.option_key;
    }
    const firstOpen = ordered.find((o) => o.is_active && !o.is_closed);
    if (firstOpen) {
      return firstOpen.option_key;
    }
  }
  return DEFAULT_INITIAL_STATUS[ticketType];
}

/** Return the active `is_reopen_target = true` status key for `ticketType`. */
export function getReopenTargetStatus(schema: TicketSchemaBundle, ticketType: TicketType): string {
  const field = getStatusField(schema, ticketType);
  if (field) {
    const ordered = sortByOrder(field.options);
    const target = ordered.find((o) => o.is_active && o.is_reopen_target);
    if (target) {
      return target.option_key;
    }
    const firstOpen = ordered.find((o) => o.is_active && !o.is_closed);
    if (firstOpen) {
      return firstOpen.option_key;
    }
  }
  return REOPEN_TARGET_STATUS[ticketType];
}

/** Return whether `status` is a closed status (`is_closed = true`) for `ticketType`, including inactive options. */
export function isClosedStatusFromSchema(
  schema: TicketSchemaBundle,
  ticketType: TicketType,
  status: string,
): boolean {
  const field = getStatusField(schema, ticketType);
  const opt = field?.options.find((o) => o.option_key === status);
  if (opt) {
    return opt.is_closed;
  }
  return (CLOSED_STATUSES[ticketType] as readonly string[]).includes(status);
}

/** Return whether `status` is the active `is_initial = true` status for `ticketType`. */
export function isInitialStatusFromSchema(
  schema: TicketSchemaBundle,
  ticketType: TicketType,
  status: string,
): boolean {
  const field = getStatusField(schema, ticketType);
  const opt = field?.options.find((o) => o.option_key === status);
  if (opt) {
    return opt.is_active && opt.is_initial;
  }
  return status === DEFAULT_INITIAL_STATUS[ticketType];
}

/** Semantic visual slot for a ticket lifecycle status pill. */
export type StatusSemanticSlot = 'closed' | 'initial' | 'waiting' | 'resolved' | 'active';

/** Non-color monochrome glyphs paired with each {@link StatusSemanticSlot}. */
export const STATUS_SLOT_GLYPHS: Record<StatusSemanticSlot, string> = {
  closed: '⊘',
  initial: '○',
  waiting: '⏸\uFE0E',
  resolved: '✓',
  active: '◐',
};

const RESOLVED_STATUS_KEYS = new Set([
  'mitigated',
  'resolved',
  'completed',
  'answered',
  'fulfilled',
  'deployed',
]);

const WAITING_STATUS_RE = /^(?:waiting|awaiting|on_hold|blocked)(?:_|$)/i;

/**
 * Resolve the DESIGN.md semantic slot for a ticket lifecycle status in strict
 * precedence order: `closed` -> `initial` -> `waiting` -> `resolved` -> `active`.
 */
export function resolveStatusSemanticSlot(
  schema: TicketSchemaBundle,
  ticketType: TicketType,
  status: string,
): StatusSemanticSlot {
  const field = getStatusField(schema, ticketType);
  const opt = field?.options.find((o) => o.option_key === status);

  // 1. Closed (seeded, custom closed, or deleted historical closed fallback)
  if (opt ? opt.is_closed === true : (CLOSED_STATUSES[ticketType] as readonly string[]).includes(status)) {
    return 'closed';
  }

  // 2. Initial (evaluated BEFORE is_reopen_target so draft/planned map to initial)
  if (opt ? opt.is_initial === true : status === DEFAULT_INITIAL_STATUS[ticketType]) {
    return 'initial';
  }

  // 3. Waiting (open status indicating external hold)
  const normalized = status.trim().toLowerCase();
  if (normalized === 'waiting_on_requester' || WAITING_STATUS_RE.test(normalized)) {
    return 'waiting';
  }

  // 4. Resolved / completion statuses awaiting closure
  if (RESOLVED_STATUS_KEYS.has(normalized)) {
    return 'resolved';
  }

  // 5. Active fallback (all remaining open & custom statuses)
  return 'active';
}

/** Semantic visual tier for priority, incident severity, and change-risk badges. */
export type PrioritySemanticTier = 'critical' | 'high' | 'medium' | 'low' | 'custom';

/** Non-color geometric glyphs paired with each {@link PrioritySemanticTier}. */
export const PRIORITY_TIER_GLYPHS: Record<PrioritySemanticTier, string> = {
  critical: '◆',
  high: '▲',
  medium: '━',
  low: '▼',
  custom: '•',
};

/**
 * Resolve the DESIGN.md semantic tier for a priority, severity, or risk option key,
 * falling back to quiet neutral `'custom'` for unmapped admin-created options.
 */
export function resolvePrioritySemanticTier(key: string): PrioritySemanticTier {
  switch (key.trim().toLowerCase()) {
    case 'urgent':
    case 'sev1':
    case 'emergency':
      return 'critical';
    case 'high':
    case 'sev2':
      return 'high';
    case 'medium':
    case 'sev3':
    case 'normal':
      return 'medium';
    case 'low':
    case 'sev4':
    case 'standard':
      return 'low';
    default:
      return 'custom';
  }
}

/** Return ordered `detail` fields for `ticketType` (global fields first, then type-specific fields). */
export function getDetailFields(
  schema: TicketSchemaBundle,
  ticketType: TicketType,
  opts: {
    requesterOnly?: boolean;
    includeInactive?: boolean;
    existingDetails?: Record<string, unknown> | null;
  } = {},
): TicketFieldDefinition[] {
  const matching = schema.fields.filter((field) => {
    if (field.storage_kind !== 'detail') {
      return false;
    }
    if (field.scope !== 'global' && field.scope !== ticketType) {
      return false;
    }
    if (opts.requesterOnly && !field.requester_visible) {
      return false;
    }
    if (!field.is_active && !opts.includeInactive) {
      const existingVal = opts.existingDetails?.[field.field_key];
      return existingVal !== undefined && existingVal !== null;
    }
    return true;
  });

  return matching.sort((a, b) => {
    const aRank = a.scope === 'global' ? 0 : 1;
    const bRank = b.scope === 'global' ? 0 : 1;
    return aRank - bRank || a.display_order - b.display_order || a.id.localeCompare(b.id);
  });
}

/** Format a priority key using its configured label (optionally marking inactive options). */
export function formatPriorityLabel(
  schema: TicketSchemaBundle,
  key: string,
  opts?: { markInactive?: boolean },
): string {
  const opt = getPriorityField(schema)?.options.find((o) => o.option_key === key);
  if (!opt) {
    return formatSchemaSnakeLabel(key);
  }
  return opts?.markInactive && !opt.is_active ? `${opt.label} (Inactive)` : opt.label;
}

/** Format a status key for `ticketType` using its configured label (optionally marking inactive options). */
export function formatStatusLabel(
  schema: TicketSchemaBundle,
  ticketType: TicketType,
  key: string,
  opts?: { markInactive?: boolean },
): string {
  const opt = getStatusField(schema, ticketType)?.options.find((o) => o.option_key === key);
  if (!opt) {
    return formatSchemaSnakeLabel(key);
  }
  return opts?.markInactive && !opt.is_active ? `${opt.label} (Inactive)` : opt.label;
}

/** Format an option key on a `select` or `multi_select` detail field using its configured label. */
export function formatDetailOptionLabel(
  field: TicketFieldDefinition,
  key: string,
  opts?: { markInactive?: boolean },
): string {
  const opt = field.options.find((o) => o.option_key === key);
  if (!opt) {
    return formatSchemaSnakeLabel(key);
  }
  return opts?.markInactive && !opt.is_active ? `${opt.label} (Inactive)` : opt.label;
}

/** Return selectable options for a `select` / `multi_select` detail field, retaining historical inactive values. */
export function getDetailFieldOptions(
  field: TicketFieldDefinition,
  currentValues: readonly string[] = [],
): TicketFieldOption[] {
  const ordered = sortByOrder(field.options);
  const currentSet = new Set(currentValues.filter(Boolean));
  const result = ordered.filter((opt) => opt.is_active || currentSet.has(opt.option_key));
  for (const val of currentSet) {
    if (!result.some((opt) => opt.option_key === val)) {
      result.push({
        id: `historical-${field.id}-${val}`,
        field_definition_id: field.id,
        option_key: val,
        label: formatSchemaSnakeLabel(val),
        description: null,
        display_order: 9999,
        is_active: false,
        is_closed: false,
        is_initial: false,
        is_reopen_target: false,
      });
    }
  }
  return result;
}

/** Format a stored `details` value into a human-readable string for read-only views (or `null` when unset). */
export function formatDetailDisplayValue(
  field: TicketFieldDefinition,
  value: unknown,
): string | null {
  if (value === null || value === undefined) {
    return null;
  }
  switch (field.field_kind) {
    case 'boolean':
      return typeof value === 'boolean' ? (value ? 'Yes' : 'No') : String(value);
    case 'select':
      return typeof value === 'string' && value.trim()
        ? formatDetailOptionLabel(field, value)
        : null;
    case 'multi_select':
      if (!Array.isArray(value) || value.length === 0) {
        return null;
      }
      return value
        .filter((item): item is string => typeof item === 'string' && item.length > 0)
        .map((item) => formatDetailOptionLabel(field, item))
        .join(', ');
    case 'number':
      return typeof value === 'number' && Number.isFinite(value) ? String(value) : null;
    case 'text':
    case 'textarea':
    case 'datetime':
      return typeof value === 'string' && value.trim() ? value : null;
  }
}

function rawValueToDraft(field: TicketFieldDefinition, raw: unknown): DetailDraftValue {
  switch (field.field_kind) {
    case 'multi_select':
      if (Array.isArray(raw)) {
        return raw.filter((item): item is string => typeof item === 'string');
      }
      return [];
    case 'boolean':
      if (raw === true) {
        return 'true';
      }
      if (raw === false) {
        return 'false';
      }
      return '';
    case 'number':
      if (typeof raw === 'number' && Number.isFinite(raw)) {
        return String(raw);
      }
      return typeof raw === 'string' ? raw : '';
    case 'text':
    case 'textarea':
    case 'select':
    case 'datetime':
      return typeof raw === 'string' ? raw : '';
  }
}

/** Build a form draft object keyed by `field_key` from existing details or configured defaults. */
export function buildDynamicDetailsDraft(
  fields: readonly TicketFieldDefinition[],
  existingDetails?: Record<string, unknown> | null,
  opts: { applyDefaults?: boolean } = {},
): Record<string, DetailDraftValue> {
  const draft: Record<string, DetailDraftValue> = {};
  for (const field of fields) {
    const existing = existingDetails?.[field.field_key];
    if (existing !== undefined && existing !== null) {
      draft[field.field_key] = rawValueToDraft(field, existing);
    } else if (opts.applyDefaults && field.is_active && field.default_value !== undefined && field.default_value !== null) {
      draft[field.field_key] = rawValueToDraft(field, field.default_value);
    } else {
      draft[field.field_key] = field.field_kind === 'multi_select' ? [] : '';
    }
  }
  return draft;
}

function isSameDetailValue(a: unknown, b: unknown): boolean {
  if ((a === undefined || a === null) && (b === undefined || b === null)) {
    return true;
  }
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((item, idx) => item === b[idx]);
  }
  return a === b;
}

/**
 * Validate and serialize dynamic detail field drafts into a typed JSON object for ticket create
 * or update payloads, respecting tri-state booleans, required fields, and PATCH grandfathering.
 */
export function buildDynamicDetailsPayload(
  fields: readonly TicketFieldDefinition[],
  draft: Record<string, DetailDraftValue>,
  opts: { mode: 'create' | 'update'; existingDetails?: Record<string, unknown> | null },
): { details: Record<string, unknown>; error: string | null } {
  const details: Record<string, unknown> = {};
  let hasChanged = false;

  for (const field of fields) {
    const rawDraft = draft[field.field_key];
    const existingVal = opts.existingDetails?.[field.field_key];
    const hadExisting = existingVal !== undefined && existingVal !== null;

    let parsed: unknown = null;

    switch (field.field_kind) {
      case 'text':
      case 'textarea':
      case 'select': {
        const trimmed = typeof rawDraft === 'string' ? rawDraft.trim() : '';
        parsed = trimmed.length > 0 ? trimmed : null;
        break;
      }
      case 'datetime': {
        const trimmed = typeof rawDraft === 'string' ? rawDraft.trim() : '';
        if (trimmed.length > 0) {
          if (!isValidSchemaIso8601(trimmed)) {
            return {
              details: {},
              error: `${field.label} must be a valid ISO-8601 date or timestamp (e.g. 2026-12-05T09:00:00Z).`,
            };
          }
          parsed = trimmed;
        }
        break;
      }
      case 'number': {
        const trimmed = typeof rawDraft === 'string' ? rawDraft.trim() : '';
        if (trimmed.length > 0) {
          const num = Number(trimmed);
          if (!Number.isFinite(num)) {
            return {
              details: {},
              error: `${field.label} must be a valid number.`,
            };
          }
          parsed = num;
        }
        break;
      }
      case 'boolean': {
        if (rawDraft === 'true') {
          parsed = true;
        } else if (rawDraft === 'false') {
          parsed = false;
        } else {
          parsed = null;
        }
        break;
      }
      case 'multi_select': {
        const list = Array.isArray(rawDraft) ? rawDraft.filter((item) => item.trim().length > 0) : [];
        parsed = list.length > 0 ? Array.from(new Set(list)) : null;
        break;
      }
    }

    if (opts.mode === 'create') {
      if (field.is_active && field.is_required && parsed === null) {
        return {
          details: {},
          error: `${field.label} is required.`,
        };
      }
      if (
        typeof parsed === 'string' &&
        (field.field_kind === 'text' || field.field_kind === 'textarea')
      ) {
        const lengthError = validateDetailTextLength(field.label, field.field_kind, parsed);
        if (lengthError) {
          return { details: {}, error: lengthError };
        }
      }
      if (parsed !== null) {
        details[field.field_key] = parsed;
      }
    } else {
      const unchanged = isSameDetailValue(existingVal, parsed);
      if (!field.is_active) {
        if (!unchanged && parsed !== null) {
          return {
            details: {},
            error: `${field.label} is inactive and cannot be set to a new value.`,
          };
        }
        if (!unchanged) {
          hasChanged = true;
        }
        if (parsed === null && hadExisting) {
          details[field.field_key] = null;
        } else if (parsed !== null) {
          details[field.field_key] = parsed;
        }
        continue;
      }

      if (!unchanged) {
        hasChanged = true;
      }

      if (field.is_required && parsed === null && hadExisting) {
        return {
          details: {},
          error: `${field.label} is required and cannot be cleared.`,
        };
      }

      if (
        !unchanged &&
        typeof parsed === 'string' &&
        (field.field_kind === 'text' || field.field_kind === 'textarea')
      ) {
        const lengthError = validateDetailTextLength(field.label, field.field_kind, parsed);
        if (lengthError) {
          return { details: {}, error: lengthError };
        }
      }

      if (parsed === null) {
        if (hadExisting || existingVal !== undefined) {
          details[field.field_key] = null;
        }
      } else {
        details[field.field_key] = parsed;
      }
    }
  }

  if (opts.mode === 'create') {
    const sizeError = validateDetailsJsonSize(details);
    if (sizeError) {
      return { details: {}, error: sizeError };
    }
  } else if (hasChanged) {
    const sizeError = validateDetailsJsonSize(
      mergeDetailsForSizeCheck(opts.existingDetails, details),
    );
    if (sizeError) {
      return { details: {}, error: sizeError };
    }
  }

  return { details, error: null };
}
