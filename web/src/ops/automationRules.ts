import type {
  AppliedAction,
  AutomationAction,
  AutomationCondition,
  AutomationRuleRequest,
  AutomationRuleResponse,
  AutomationTrigger,
  ConditionOp,
  LinkedComment,
} from '@/generated/api/types.gen';
import { BOOL_FILTER_OPTIONS } from '@/components/ui/data-table';
import type { TableHeaderFilterOption } from '@/components/ui/table-header-menu';
import { getAllStatusOptions, getDetailFields, getPriorityOptions } from '@/shared/ticketSchema';
import {
  TICKET_TYPE_LABELS,
  TICKET_TYPES,
  type CommentVisibility,
  type FieldKind,
  type LinkType,
  type TicketSchemaBundle,
  type TicketType,
  type UserGroupRecord,
  type UserRecord,
} from '@/shared/types';
import { toOption } from './components/ticketColumns';
import { formatSnakeLabel } from './ticketFieldMeta';

/** What sets a rule off, as a clause after "When". */
export const TRIGGER_LABELS: Record<AutomationTrigger, string> = {
  ticket_created: 'A ticket is created',
  ticket_updated: 'A ticket is changed',
  status_changed: 'The status changes',
  comment_added: 'A comment is added',
  link_added: 'A link is added',
  status_idle: 'A ticket stays in a status',
};

/** Longest time in hours that a ticket can stay in a status before a rule runs: a year. */
export const MAX_IDLE_HOURS = 8760;

/** What sets a rule off, in words. */
export function describeTrigger(rule: Pick<AutomationRuleResponse, 'trigger_type' | 'idle_hours'>): string {
  const label = TRIGGER_LABELS[rule.trigger_type];
  const clause = `When ${label.charAt(0).toLowerCase()}${label.slice(1)}`;
  const hours = rule.idle_hours;
  return hours ? `${clause} for ${hours} ${hours === 1 ? 'hour' : 'hours'}` : clause;
}

/** How conditions compare, as a verb after the name of the field. */
export const CONDITION_OP_LABELS: Record<ConditionOp, string> = {
  is: 'is',
  is_not: 'is not',
  contains: 'contains',
  is_empty: 'is empty',
  is_not_empty: 'is not empty',
};

/** Who can see a comment, as choices. */
export const VISIBILITY_OPTIONS: readonly TableHeaderFilterOption[] = [
  { value: 'internal', label: 'Internal' },
  { value: 'public', label: 'Public' },
];

/** Ticket types, as choices. */
export const TICKET_TYPE_OPTIONS: readonly TableHeaderFilterOption[] = TICKET_TYPES.map((type) => ({
  value: type,
  label: TICKET_TYPE_LABELS[type],
}));

/** Users, as choices. */
export function userOptions(users: readonly UserRecord[]): TableHeaderFilterOption[] {
  return users.map((user) => ({ value: user.id, label: user.display_name }));
}

/** User groups, as choices. */
export function groupOptions(groups: readonly UserGroupRecord[]): TableHeaderFilterOption[] {
  return groups.map((group) => ({ value: group.id, label: group.name }));
}

/** Whether conditions with this comparison have values. */
export function opHasValues(op: ConditionOp): boolean {
  return op !== 'is_empty' && op !== 'is_not_empty';
}

/** Ticket field that rules can look at or change. */
export interface RuleField {
  /** Name in the API, such as `status` or `details.severity`. */
  key: string;
  label: string;
  /** Kind of value, which decides the input. */
  kind: FieldKind;
  /** Values to choose from; none for fields with free values. Includes inactive ones. */
  options: readonly TableHeaderFilterOption[];
  /** Whether conditions can search the text of the field. */
  searchable: boolean;
  /** Whether rules can change the field. */
  writable: boolean;
  /** Whether rules can remove the value. */
  clearable: boolean;
}

/** What {@link ruleFields} needs to know about the tenant. */
export interface RuleFieldSources {
  schema: TicketSchemaBundle;
  operators: readonly UserRecord[];
  groups: readonly UserGroupRecord[];
}

function merge(
  existing: readonly TableHeaderFilterOption[],
  more: readonly TableHeaderFilterOption[],
): TableHeaderFilterOption[] {
  const known = new Set(existing.map((o) => o.value));
  return [...existing, ...more.filter((o) => !known.has(o.value))];
}

/** Statuses that tickets of any of `ticketTypes` can have. */
export function statusChoices(
  schema: TicketSchemaBundle,
  ticketTypes: readonly TicketType[],
): TableHeaderFilterOption[] {
  return getAllStatusOptions(schema, { includeInactive: true }, ticketTypes).map(toOption);
}

/** Fields that rules for tickets of `ticketTypes` can use. */
export function ruleFields(
  { schema, operators, groups }: RuleFieldSources,
  ticketTypes: readonly TicketType[] = TICKET_TYPES,
): RuleField[] {
  const select = { kind: 'select' as const, searchable: false, writable: true, clearable: false };
  const text = { kind: 'text' as const, options: [], searchable: true, writable: false, clearable: false };
  const details = new Map<string, RuleField>();
  for (const type of ticketTypes) {
    for (const field of getDetailFields(schema, type)) {
      const key = `details.${field.field_key}`;
      const options =
        field.field_kind === 'boolean' ? BOOL_FILTER_OPTIONS : field.options.map(toOption);
      const known = details.get(key);
      if (known) {
        known.options = merge(known.options, options);
        continue;
      }
      details.set(key, {
        key,
        label: field.label,
        kind: field.field_kind,
        options,
        searchable: options.length === 0,
        // The same date for every ticket makes no sense.
        writable: field.field_kind !== 'datetime',
        clearable: !field.is_required,
      });
    }
  }
  return [
    {
      ...select,
      key: 'ticket_type',
      label: 'Ticket type',
      writable: false,
      options: TICKET_TYPE_OPTIONS,
    },
    { ...select, key: 'status', label: 'Status', options: statusChoices(schema, ticketTypes) },
    {
      ...select,
      key: 'priority',
      label: 'Priority',
      options: getPriorityOptions(schema, { includeInactive: true }).map(toOption),
    },
    {
      ...select,
      key: 'assignee_id',
      label: 'Assignee',
      clearable: true,
      options: userOptions(operators),
    },
    {
      ...select,
      key: 'assignee_group_id',
      label: 'Group',
      clearable: true,
      options: groupOptions(groups),
    },
    { ...text, key: 'requester_email_domain', label: 'Requester email domain' },
    { ...text, key: 'title', label: 'Title' },
    { ...text, key: 'description', label: 'Description' },
    {
      ...select,
      key: 'comment_author',
      label: 'Comment author',
      writable: false,
      options: [
        { value: 'requester', label: 'Requester' },
        { value: 'staff', label: 'Staff' },
      ],
    },
    {
      ...select,
      key: 'comment_visibility',
      label: 'Comment visibility',
      writable: false,
      options: VISIBILITY_OPTIONS,
    },
    ...details.values(),
  ];
}

/** Ticket types that conditions leave open. */
export function matchingTicketTypes(
  conditions: readonly Pick<AutomationCondition, 'field' | 'op' | 'values'>[],
): TicketType[] {
  const types = TICKET_TYPES.filter((type) =>
    conditions.every(({ field, op, values = [] }) => {
      if (field !== 'ticket_type' || values.length === 0) {
        return true;
      }
      return op === 'is_not' ? !values.includes(type) : values.includes(type);
    }),
  );
  return types.length > 0 ? types : [...TICKET_TYPES];
}

/** Label of a field, or its name in the API if the tenant no longer has it. */
export function ruleFieldLabel(fields: readonly RuleField[], key: string): string {
  return fields.find((field) => field.key === key)?.label ?? key;
}

function valueLabel(fields: readonly RuleField[], key: string, value: unknown): string {
  if (value === null || value === undefined || value === '') {
    return 'nothing';
  }
  if (Array.isArray(value)) {
    return value.map((item) => valueLabel(fields, key, item)).join(', ');
  }
  if (typeof value === 'boolean') {
    return value ? 'Yes' : 'No';
  }
  const text = String(value);
  const field = fields.find((candidate) => candidate.key === key);
  return field?.options.find((option) => option.value === text)?.label ?? text;
}

/** One condition in words. */
export function describeCondition(
  fields: readonly RuleField[],
  { field, op, values = [] }: AutomationCondition,
): string {
  const labels = values.map((value) => valueLabel(fields, field, value)).join(' or ');
  return `${ruleFieldLabel(fields, field)} ${CONDITION_OP_LABELS[op]} ${labels}`.trim();
}

function describeComment({ visibility, body }: LinkedComment): string {
  return `${visibility === 'internal' ? 'an internal' : 'a public'} comment: ${body}`;
}

/** One action in words. `fields` have to be those of all ticket types, as linked tickets differ. */
export function describeAction(fields: readonly RuleField[], action: AutomationAction): string {
  switch (action.type) {
    case 'add_comment':
      return `Add ${describeComment(action)}`;
    case 'set_field': {
      const label = ruleFieldLabel(fields, action.field);
      return action.value === null
        ? `Clear ${label}`
        : `Set ${label} to ${valueLabel(fields, action.field, action.value)}`;
    }
    case 'update_linked_tickets': {
      const types = (action.ticket_types ?? []).map((type) => TICKET_TYPE_LABELS[type]);
      const links = (action.link_types ?? []).map(formatSnakeLabel);
      const target = [
        'On linked',
        types.join(' or '),
        'tickets',
        links.length > 0 && `(${links.join(' or ')})`,
      ];
      const changes = [
        action.status && `set Status to ${valueLabel(fields, 'status', action.status)}`,
        action.comment && `add ${describeComment(action.comment)}`,
      ];
      return `${target.filter(Boolean).join(' ')}: ${changes.filter(Boolean).join(', ')}`;
    }
    case 'notify': {
      const names = [
        ...(action.group_ids ?? []).map((id) => valueLabel(fields, 'assignee_group_id', id)),
        ...(action.user_ids ?? []).map((id) => valueLabel(fields, 'assignee_id', id)),
      ];
      return `Notify ${names.join(', ')}: ${action.message}`;
    }
  }
}

/** Something that a rule did, in words. `fields` are the same as for {@link describeAction}. */
export function describeApplied(fields: readonly RuleField[], applied: AppliedAction): string {
  const change = (key: string, before: unknown, after: unknown) =>
    `${ruleFieldLabel(fields, key)}: ${valueLabel(fields, key, before)} → ${valueLabel(fields, key, after)}`;
  switch (applied.type) {
    case 'add_comment':
      return `${applied.visibility === 'internal' ? 'Internal' : 'Public'} comment: ${applied.body}`;
    case 'set_field':
      return change(applied.field, applied.before, applied.after);
    case 'update_linked_ticket': {
      const changes = [
        applied.error && `not changed, ${applied.error}`,
        applied.status && change('status', applied.status.before, applied.status.after),
        applied.comment && `Comment: ${applied.comment}`,
      ];
      return `${applied.ticket_key} - ${changes.filter(Boolean).join(', ')}`;
    }
    case 'notify':
      return `Notified ${applied.recipients} ${applied.recipients === 1 ? 'user' : 'users'}: ${applied.message}`;
  }
}

/** Condition being edited. `key` identifies the row; texts are kept as typed, one value per line. */
export interface ConditionDraft {
  key: number;
  field: string;
  op: ConditionOp;
  values: string[];
}

/** What an action being edited does. Field values are texts, or lists for `multi_select` fields. */
export type ActionFields =
  | { type: 'set_field'; field: string; value: string | string[] }
  | { type: 'add_comment'; visibility: CommentVisibility; body: string }
  | {
      type: 'update_linked_tickets';
      ticket_types: TicketType[];
      link_types: LinkType[];
      /** `''` keeps the status. */
      status: string;
      visibility: CommentVisibility;
      /** `''` adds no comment. */
      body: string;
    }
  | { type: 'notify'; user_ids: string[]; group_ids: string[]; message: string };

/** Action being edited. `key` identifies the row. */
export type ActionDraft = { key: number } & ActionFields;

/** Form state of a rule. */
export interface RuleDraft {
  name: string;
  description: string;
  enabled: boolean;
  trigger_type: AutomationTrigger;
  /** Used by `status_idle` only. */
  idle_hours: string;
  conditions: ConditionDraft[];
  actions: ActionDraft[];
  /** Version of the existing rule that is being edited. */
  updated_at?: string;
}

/** Form state of a new rule. */
export const EMPTY_RULE: RuleDraft = {
  name: '',
  description: '',
  enabled: true,
  trigger_type: 'ticket_created',
  idle_hours: '48',
  conditions: [],
  actions: [],
};

/** Form state of an existing rule. */
export function draftFromRule(rule: AutomationRuleResponse): RuleDraft {
  return {
    name: rule.name,
    description: rule.description,
    enabled: rule.enabled,
    trigger_type: rule.trigger_type,
    idle_hours: String(rule.idle_hours ?? EMPTY_RULE.idle_hours),
    conditions: rule.conditions.map((condition, key) => ({
      key,
      field: condition.field,
      op: condition.op,
      values: condition.values ?? [],
    })),
    actions: rule.actions.map((action, key): ActionDraft => {
      switch (action.type) {
        case 'add_comment':
          return { key, type: action.type, visibility: action.visibility, body: action.body };
        case 'set_field': {
          const value = Array.isArray(action.value)
            ? action.value.map(String)
            : String(action.value ?? '');
          return { key, type: action.type, field: action.field, value };
        }
        case 'update_linked_tickets':
          return {
            key,
            type: action.type,
            ticket_types: action.ticket_types ?? [],
            link_types: action.link_types ?? [],
            status: action.status ?? '',
            visibility: action.comment?.visibility ?? 'internal',
            body: action.comment?.body ?? '',
          };
        case 'notify':
          return {
            key,
            type: action.type,
            user_ids: action.user_ids ?? [],
            group_ids: action.group_ids ?? [],
            message: action.message,
          };
      }
    }),
    updated_at: rule.updated_at,
  };
}

function toFieldValue(field: RuleField | undefined, value: string | string[]): unknown {
  if (value.length === 0) {
    return null;
  }
  switch (field?.kind) {
    case 'number':
      return Number(value);
    case 'boolean':
      return value === 'true';
    default:
      return value;
  }
}

/** Request body for a rule being edited. */
export function draftToRequest(
  draft: RuleDraft,
  fields: readonly RuleField[],
): AutomationRuleRequest {
  return {
    name: draft.name,
    description: draft.description,
    enabled: draft.enabled,
    trigger_type: draft.trigger_type,
    idle_hours: draft.trigger_type === 'status_idle' ? Number(draft.idle_hours) : null,
    conditions: draft.conditions.map(({ field, op, values }) => ({
      field,
      op,
      values: opHasValues(op) ? values.map((v) => v.trim()).filter(Boolean) : [],
    })),
    actions: draft.actions.map((action): AutomationAction => {
      switch (action.type) {
        case 'add_comment':
          return { type: action.type, visibility: action.visibility, body: action.body };
        case 'set_field': {
          const field = fields.find((candidate) => candidate.key === action.field);
          return {
            type: action.type,
            field: action.field,
            value: toFieldValue(field, action.value),
          };
        }
        case 'update_linked_tickets':
          return {
            type: action.type,
            ticket_types: action.ticket_types,
            link_types: action.link_types,
            status: action.status || null,
            comment: action.body.trim()
              ? { visibility: action.visibility, body: action.body }
              : null,
          };
        case 'notify': {
          const { type, user_ids, group_ids, message } = action;
          return { type, user_ids, group_ids, message };
        }
      }
    }),
    updated_at: draft.updated_at,
  };
}

/** Whether a rule for tickets that stay in a status lacks the condition that says which one. */
export function lacksIdleStatus({ trigger_type, conditions }: RuleDraft): boolean {
  return (
    trigger_type === 'status_idle' &&
    !conditions.some(({ field, op, values }) => field === 'status' && op === 'is' && values.length > 0)
  );
}

function isActionIncomplete(action: ActionDraft, fields: readonly RuleField[]): boolean {
  switch (action.type) {
    case 'add_comment':
      return !action.body.trim();
    case 'set_field':
      return (
        !action.field ||
        (action.value.length === 0 &&
          fields.find((field) => field.key === action.field)?.clearable === false)
      );
    case 'update_linked_tickets':
      return !action.status && !action.body.trim();
    case 'notify':
      return !action.message.trim() || action.user_ids.length + action.group_ids.length === 0;
  }
}

/** Whether something that the API requires is still missing. */
export function isIncomplete(draft: RuleDraft, fields: readonly RuleField[]): boolean {
  return (
    !draft.name.trim() ||
    draft.actions.length === 0 ||
    draft.conditions.some(
      ({ field, op, values }) => !field || (opHasValues(op) && !values.some((v) => v.trim())),
    ) ||
    lacksIdleStatus(draft) ||
    draft.actions.some((action) => isActionIncomplete(action, fields))
  );
}
