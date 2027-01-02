import type {
  AppliedAction,
  AutomationAction,
  AutomationCondition,
  AutomationRuleRequest,
  AutomationRuleResponse,
  AutomationTrigger,
  ConditionOp,
} from '@/generated/api/types.gen';
import type { TableHeaderFilterOption } from '@/components/ui/table-header-menu';
import {
  getAllStatusOptions,
  getDetailFields,
  getPriorityOptions,
  getStatusOptions,
} from '@/shared/ticketSchema';
import {
  TICKET_TYPE_LABELS,
  TICKET_TYPES,
  type FieldKind,
  type TicketFieldOption,
  type TicketSchemaBundle,
  type TicketType,
  type UserGroupRecord,
  type UserRecord,
} from '@/shared/types';

/** What sets a rule off, as a clause after "When". */
export const TRIGGER_LABELS: Record<AutomationTrigger, string> = {
  ticket_created: 'A ticket is created',
  ticket_updated: 'A ticket is changed',
  status_changed: 'The status changes',
  comment_added: 'A comment is added',
  link_added: 'A link is added',
};

/** How conditions compare, as a verb after the name of the field. */
export const CONDITION_OP_LABELS: Record<ConditionOp, string> = {
  is: 'is',
  is_not: 'is not',
  contains: 'contains',
  is_empty: 'is empty',
  is_not_empty: 'is not empty',
};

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
  /** Values to choose from, of `select` and `multi_select` fields. */
  options: TableHeaderFilterOption[];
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

/** Includes inactive options, which existing rules may refer to, with a hint. */
function toChoices(options: readonly TicketFieldOption[]): TableHeaderFilterOption[] {
  return options.map((o) => ({
    value: o.option_key,
    label: o.is_active ? o.label : `${o.label} (inactive)`,
  }));
}

function merge(
  existing: readonly TableHeaderFilterOption[],
  more: readonly TableHeaderFilterOption[],
): TableHeaderFilterOption[] {
  const known = new Set(existing.map((o) => o.value));
  return [...existing, ...more.filter((o) => !known.has(o.value))];
}

/** Fields that rules for tickets of `ticketTypes` can use. */
export function ruleFields(
  { schema, operators, groups }: RuleFieldSources,
  ticketTypes: readonly TicketType[] = TICKET_TYPES,
): RuleField[] {
  const select = { kind: 'select' as const, searchable: false, writable: true, clearable: false };
  const text = { kind: 'text' as const, options: [], searchable: true, writable: false, clearable: false };
  const all = { includeInactive: true };
  const statuses =
    ticketTypes.length === TICKET_TYPES.length
      ? toChoices(getAllStatusOptions(schema, all))
      : ticketTypes
          .map((type) => toChoices(getStatusOptions(schema, type, all)))
          .reduce(merge, []);
  const details = new Map<string, RuleField>();
  for (const type of ticketTypes) {
    for (const field of getDetailFields(schema, type)) {
      const key = `details.${field.field_key}`;
      const options = toChoices(field.options);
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
        searchable: options.length === 0 && field.field_kind !== 'boolean',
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
      options: TICKET_TYPES.map((type) => ({ value: type, label: TICKET_TYPE_LABELS[type] })),
    },
    { ...select, key: 'status', label: 'Status', options: statuses },
    {
      ...select,
      key: 'priority',
      label: 'Priority',
      options: toChoices(getPriorityOptions(schema, all)),
    },
    {
      ...select,
      key: 'assignee_id',
      label: 'Assignee',
      clearable: true,
      options: operators.map((user) => ({ value: user.id, label: user.display_name })),
    },
    {
      ...select,
      key: 'assignee_group_id',
      label: 'Group',
      clearable: true,
      options: groups.map((group) => ({ value: group.id, label: group.name })),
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
      options: [
        { value: 'public', label: 'Public' },
        { value: 'internal', label: 'Internal' },
      ],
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

/** One action in words. */
export function describeAction(fields: readonly RuleField[], action: AutomationAction): string {
  if (action.type === 'add_comment') {
    const article = action.visibility === 'internal' ? 'an internal' : 'a public';
    return `Add ${article} comment: ${action.body}`;
  }
  const label = ruleFieldLabel(fields, action.field);
  return action.value === null
    ? `Clear ${label}`
    : `Set ${label} to ${valueLabel(fields, action.field, action.value)}`;
}

/** Something that a rule did, in words. */
export function describeApplied(fields: readonly RuleField[], applied: AppliedAction): string {
  if (applied.type === 'add_comment') {
    return `${applied.visibility === 'internal' ? 'Internal' : 'Public'} comment: ${applied.body}`;
  }
  const value = (raw: unknown) => valueLabel(fields, applied.field, raw);
  return `${ruleFieldLabel(fields, applied.field)}: ${value(applied.before)} → ${value(applied.after)}`;
}

/** Condition being edited. `key` identifies the row; texts are kept as typed, one value per line. */
export interface ConditionDraft {
  key: number;
  field: string;
  op: ConditionOp;
  values: string[];
}

/** Action being edited. Field values are texts, or lists of them for `multi_select` fields. */
export type ActionDraft = { key: number } & (
  | { type: 'set_field'; field: string; value: string | string[] }
  | { type: 'add_comment'; visibility: 'public' | 'internal'; body: string }
);

/** Form state of a rule. */
export interface RuleDraft {
  name: string;
  description: string;
  enabled: boolean;
  trigger_type: AutomationTrigger;
  conditions: ConditionDraft[];
  actions: ActionDraft[];
}

/** Form state of a new rule. */
export const EMPTY_RULE: RuleDraft = {
  name: '',
  description: '',
  enabled: true,
  trigger_type: 'ticket_created',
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
    conditions: rule.conditions.map((condition, key) => ({
      key,
      field: condition.field,
      op: condition.op,
      values: condition.values ?? [],
    })),
    actions: rule.actions.map((action, key): ActionDraft => {
      if (action.type === 'add_comment') {
        return { key, type: action.type, visibility: action.visibility, body: action.body };
      }
      const value = Array.isArray(action.value)
        ? action.value.map(String)
        : String(action.value ?? '');
      return { key, type: action.type, field: action.field, value };
    }),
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
    conditions: draft.conditions.map(({ field, op, values }) => ({
      field,
      op,
      values: opHasValues(op) ? values.map((v) => v.trim()).filter(Boolean) : [],
    })),
    actions: draft.actions.map((action): AutomationAction => {
      if (action.type === 'add_comment') {
        return { type: action.type, visibility: action.visibility, body: action.body };
      }
      const field = fields.find((candidate) => candidate.key === action.field);
      return { type: action.type, field: action.field, value: toFieldValue(field, action.value) };
    }),
  };
}

/** Whether something that the API requires is still missing. */
export function isIncomplete(draft: RuleDraft, fields: readonly RuleField[]): boolean {
  return (
    !draft.name.trim() ||
    draft.actions.length === 0 ||
    draft.conditions.some(
      ({ field, op, values }) => !field || (opHasValues(op) && !values.some((v) => v.trim())),
    ) ||
    draft.actions.some((action) =>
      action.type === 'add_comment'
        ? !action.body.trim()
        : !action.field ||
          (action.value.length === 0 &&
            fields.find((field) => field.key === action.field)?.clearable === false),
    )
  );
}
