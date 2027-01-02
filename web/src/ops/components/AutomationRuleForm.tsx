import { Check, Plus, Trash2, X } from 'lucide-react';
import { type FormEvent, type ReactNode, useId, useMemo, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { RetryAlert } from '@/components/ui/retry-alert';
import type { TableHeaderFilterOption } from '@/components/ui/table-header-menu';
import { Textarea } from '@/components/ui/textarea';
import type {
  AutomationRuleRequest,
  AutomationTrigger,
  ConditionOp,
  DryRunAutomationRuleResponse,
} from '@/generated/api/types.gen';
import { apiFetch } from '@/shared/api';
import {
  LINK_TYPES,
  TICKET_TYPE_LABELS,
  TICKET_TYPES,
  type CommentVisibility,
  type LinkType,
  type TicketType,
} from '@/shared/types';
import { useAsyncAction } from '@/shared/useAsyncAction';
import {
  CONDITION_OP_LABELS,
  MAX_IDLE_HOURS,
  TRIGGER_LABELS,
  VISIBILITY_OPTIONS,
  describeApplied,
  describeCondition,
  draftToRequest,
  isIncomplete,
  lacksIdleStatus,
  matchingTicketTypes,
  opHasValues,
  ruleFields,
  statusChoices,
  type ActionDraft,
  type ConditionDraft,
  type RuleDraft,
  type RuleField,
  type RuleFieldSources,
} from '../automationRules';
import { formatSnakeLabel } from '../ticketFieldMeta';
import { OptionChecklist, OptionSelect } from './OptionSelect';

const TRIGGER_OPTIONS = Object.entries(TRIGGER_LABELS).map(([value, label]) => ({ value, label }));
const TICKET_TYPE_OPTIONS = TICKET_TYPES.map((value) => ({
  value,
  label: TICKET_TYPE_LABELS[value],
}));
const LINK_TYPE_OPTIONS = LINK_TYPES.map((value) => ({ value, label: formatSnakeLabel(value) }));
const COMMENT_FIELDS = ['comment_author', 'comment_visibility'];

/** Props for {@link AutomationRuleForm}. */
export interface AutomationRuleFormProps extends RuleFieldSources {
  /** Accessible name of the form. */
  label: string;
  initial: RuleDraft;
  /** Whether the rule is being saved. */
  pending: boolean;
  onCancel: () => void;
  onSubmit: (body: AutomationRuleRequest) => void;
}

/** An {@link ActionDraft} that is not in the form yet. */
type NewAction = ActionDraft extends infer Action
  ? Action extends unknown
    ? Omit<Action, 'key'>
    : never
  : never;

function nextKey(rows: readonly { key: number }[]): number {
  return Math.max(-1, ...rows.map((row) => row.key)) + 1;
}

/** Form for a new or existing automation rule, which can also be tried on a ticket. */
export function AutomationRuleForm({
  label,
  initial,
  schema,
  operators,
  groups,
  pending,
  onCancel,
  onSubmit,
}: AutomationRuleFormProps) {
  const id = useId();
  const [draft, setDraft] = useState(initial);
  const change = (part: Partial<RuleDraft>) => setDraft((prev) => ({ ...prev, ...part }));
  const fields = useMemo(
    () => ruleFields({ schema, operators, groups }, matchingTicketTypes(draft.conditions)),
    [schema, operators, groups, draft.conditions],
  );
  const conditionFields = fields.filter(
    (field) => draft.trigger_type === 'comment_added' || !COMMENT_FIELDS.includes(field.key),
  );
  const incomplete = isIncomplete(draft, fields);

  const setCondition = (next: ConditionDraft) =>
    change({ conditions: draft.conditions.map((row) => (row.key === next.key ? next : row)) });
  const setAction = (next: ActionDraft) =>
    change({ actions: draft.actions.map((row) => (row.key === next.key ? next : row)) });

  function changeTrigger(trigger: AutomationTrigger) {
    const conditions = draft.conditions.filter(
      ({ field }) => trigger === 'comment_added' || !COMMENT_FIELDS.includes(field),
    );
    if (trigger === 'status_idle' && !conditions.some(({ field }) => field === 'status')) {
      conditions.push({ key: nextKey(conditions), field: 'status', op: 'is', values: [] });
    }
    change({ trigger_type: trigger, conditions });
  }

  function addAction(action: NewAction) {
    change({ actions: [...draft.actions, { ...action, key: nextKey(draft.actions) } as ActionDraft] });
  }

  function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    onSubmit(draftToRequest(draft, fields));
  }

  return (
    <form aria-label={label} className="flex flex-col gap-4" onSubmit={handleSubmit}>
      <div className="grid grid-cols-1 items-start gap-3 sm:grid-cols-2">
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${id}-name`}>Name</Label>
          <Input
            id={`${id}-name`}
            required
            maxLength={200}
            value={draft.name}
            onChange={(event) => change({ name: event.target.value })}
          />
        </div>
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${id}-description`}>Description</Label>
          <Input
            id={`${id}-description`}
            maxLength={2000}
            value={draft.description}
            onChange={(event) => change({ description: event.target.value })}
          />
        </div>
        <OptionSelect
          id={`${id}-trigger`}
          label="When"
          value={draft.trigger_type}
          options={TRIGGER_OPTIONS}
          onChange={(trigger) => changeTrigger(trigger as AutomationTrigger)}
        />
        {draft.trigger_type === 'status_idle' && (
          <div className="flex flex-col gap-1">
            <Label htmlFor={`${id}-hours`}>For at least (hours)</Label>
            <Input
              id={`${id}-hours`}
              type="number"
              required
              min={1}
              max={MAX_IDLE_HOURS}
              step={1}
              value={draft.idle_hours}
              onChange={(event) => change({ idle_hours: event.target.value })}
            />
            <p className="text-[0.8125rem] text-muted-foreground">
              Counts from the last change of the status or the last public comment of a requester.
            </p>
          </div>
        )}
      </div>

      <fieldset className="m-0 flex min-w-0 flex-col gap-2 border-0 p-0">
        <legend className="mb-1 p-0 text-sm font-medium text-foreground">If all of these match</legend>
        {draft.conditions.length === 0 && (
          <p className="text-[0.8125rem] text-muted-foreground">Every ticket</p>
        )}
        {lacksIdleStatus(draft) && (
          <p className="text-[0.8125rem] text-muted-foreground">
            Choose the status to watch in a condition “Status is”.
          </p>
        )}
        {draft.conditions.map((condition, index) => (
          <ConditionRow
            key={condition.key}
            name={`Condition ${index + 1}`}
            condition={condition}
            fields={conditionFields}
            onChange={setCondition}
            onRemove={() =>
              change({ conditions: draft.conditions.filter((row) => row.key !== condition.key) })
            }
          />
        ))}
        <div>
          <AddButton
            label="Add Condition"
            onClick={() =>
              change({
                conditions: [
                  ...draft.conditions,
                  { key: nextKey(draft.conditions), field: '', op: 'is', values: [] },
                ],
              })
            }
          />
        </div>
      </fieldset>

      <fieldset className="m-0 flex min-w-0 flex-col gap-2 border-0 p-0">
        <legend className="mb-1 p-0 text-sm font-medium text-foreground">Then</legend>
        <p className="text-[0.8125rem] text-muted-foreground">
          In comments and messages, <code>{'{{ticket_key}}'}</code> and <code>{'{{title}}'}</code>{' '}
          stand for the key and title of this ticket.
        </p>
        {draft.actions.map((action, index) => (
          <ActionRow
            key={action.key}
            name={`Action ${index + 1}`}
            action={action}
            sources={{ schema, operators, groups }}
            fields={fields.filter(
              (field) =>
                field.writable &&
                !draft.actions.some(
                  (other) =>
                    other.key !== action.key &&
                    other.type === 'set_field' &&
                    other.field === field.key,
                ),
            )}
            onChange={setAction}
            onRemove={() =>
              change({ actions: draft.actions.filter((row) => row.key !== action.key) })
            }
          />
        ))}
        <div className="flex flex-wrap gap-2">
          <AddButton
            label="Add Field Change"
            onClick={() => addAction({ type: 'set_field', field: '', value: '' })}
          />
          <AddButton
            label="Add Comment"
            onClick={() => addAction({ type: 'add_comment', visibility: 'internal', body: '' })}
          />
          <AddButton
            label="Add Linked Ticket Update"
            onClick={() =>
              addAction({
                type: 'update_linked_tickets',
                ticket_types: [],
                link_types: [],
                status: '',
                visibility: 'internal',
                body: '',
              })
            }
          />
          <AddButton
            label="Add Notification"
            onClick={() => addAction({ type: 'notify', user_ids: [], group_ids: [], message: '' })}
          />
        </div>
      </fieldset>

      <DryRun disabled={incomplete} body={draftToRequest(draft, fields)} fields={fields} />

      <div className="flex gap-2">
        <Button type="submit" size="compact" disabled={pending || incomplete}>
          Save Rule
        </Button>
        <Button type="button" variant="outline" size="compact" onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </form>
  );
}

function AddButton({ label, onClick }: { label: string; onClick: () => void }) {
  return (
    <Button type="button" variant="outline" size="compact" onClick={onClick}>
      <Plus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
      <span>{label}</span>
    </Button>
  );
}

interface RowProps {
  name: string;
  children: ReactNode;
  onRemove: () => void;
}

function Row({ name, children, onRemove }: RowProps) {
  return (
    <div
      role="group"
      aria-label={name}
      className="flex items-start gap-2 rounded-[var(--radius-control)] border border-border p-3"
    >
      <div className="grid min-w-0 flex-1 grid-cols-1 items-start gap-2 sm:grid-cols-2 lg:grid-cols-[1fr_1fr_2fr]">
        {children}
      </div>
      <Button
        type="button"
        variant="outline"
        size="icon"
        aria-label={`Remove ${name.toLowerCase()}`}
        onClick={onRemove}
      >
        <Trash2 className="size-3.5" aria-hidden="true" focusable="false" />
      </Button>
    </div>
  );
}

/** Keeps a field that the tenant no longer has selectable, so that the row still shows it. */
function fieldOptions(fields: readonly RuleField[], current: string): TableHeaderFilterOption[] {
  const options = fields.map((field) => ({ value: field.key, label: field.label }));
  return !current || options.some((option) => option.value === current)
    ? options
    : [...options, { value: current, label: `${current} (not available)` }];
}

interface ConditionRowProps {
  name: string;
  condition: ConditionDraft;
  fields: readonly RuleField[];
  onChange: (next: ConditionDraft) => void;
  onRemove: () => void;
}

function ConditionRow({ name, condition, fields, onChange, onRemove }: ConditionRowProps) {
  const id = useId();
  const field = fields.find((candidate) => candidate.key === condition.field);
  const options = field?.options ?? [];
  const ops = (Object.keys(CONDITION_OP_LABELS) as ConditionOp[]).filter(
    (op) => op !== 'contains' || condition.op === op || field?.searchable,
  );
  return (
    <Row name={name} onRemove={onRemove}>
      <OptionSelect
        id={`${id}-field`}
        label="Field"
        value={condition.field}
        options={fieldOptions(fields, condition.field)}
        onChange={(next) => onChange({ ...condition, field: next, op: 'is', values: [] })}
      />
      <OptionSelect
        id={`${id}-op`}
        label="Comparison"
        value={condition.op}
        options={ops.map((op) => ({ value: op, label: CONDITION_OP_LABELS[op] }))}
        onChange={(op) => onChange({ ...condition, op: op as ConditionOp })}
      />
      {opHasValues(condition.op) &&
        condition.field &&
        (options.length > 0 ? (
          <OptionChecklist
            label="Any of"
            options={options}
            value={condition.values}
            onChange={(values) => onChange({ ...condition, values })}
          />
        ) : (
          <div className="flex flex-col gap-1">
            <Label htmlFor={`${id}-values`}>Values, one per line</Label>
            <Textarea
              id={`${id}-values`}
              rows={2}
              value={condition.values.join('\n')}
              onChange={(event) =>
                onChange({ ...condition, values: event.target.value.split('\n') })
              }
            />
          </div>
        ))}
    </Row>
  );
}

interface ActionRowProps {
  name: string;
  action: ActionDraft;
  sources: RuleFieldSources;
  fields: readonly RuleField[];
  onChange: (next: ActionDraft) => void;
  onRemove: () => void;
}

function ActionRow({ name, action, sources, fields, onChange, onRemove }: ActionRowProps) {
  const id = useId();
  if (action.type === 'update_linked_tickets') {
    const types = action.ticket_types.length > 0 ? action.ticket_types : TICKET_TYPES;
    return (
      <Row name={name} onRemove={onRemove}>
        <OptionChecklist
          label="Linked tickets of type (any if none)"
          options={TICKET_TYPE_OPTIONS}
          value={action.ticket_types}
          onChange={(next) => onChange({ ...action, ticket_types: next as TicketType[] })}
        />
        <OptionChecklist
          label="With link (any if none)"
          options={LINK_TYPE_OPTIONS}
          value={action.link_types}
          onChange={(next) => onChange({ ...action, link_types: next as LinkType[] })}
        />
        <div className="grid min-w-0 grid-cols-1 gap-2 sm:grid-cols-2">
          <OptionSelect
            id={`${id}-status`}
            label="New status"
            emptyLabel="Keep"
            value={action.status}
            options={statusChoices(sources.schema, types)}
            onChange={(status) => onChange({ ...action, status })}
          />
          <OptionSelect
            id={`${id}-visibility`}
            label="Visibility"
            value={action.visibility}
            options={VISIBILITY_OPTIONS}
            onChange={(next) => onChange({ ...action, visibility: next as CommentVisibility })}
          />
          <div className="flex flex-col gap-1 sm:col-span-2">
            <Label htmlFor={`${id}-body`}>Comment (optional)</Label>
            <Textarea
              id={`${id}-body`}
              rows={2}
              value={action.body}
              onChange={(event) => onChange({ ...action, body: event.target.value })}
            />
          </div>
        </div>
      </Row>
    );
  }
  if (action.type === 'notify') {
    return (
      <Row name={name} onRemove={onRemove}>
        <OptionChecklist
          label="Users"
          options={sources.operators.map((user) => ({ value: user.id, label: user.display_name }))}
          value={action.user_ids}
          onChange={(user_ids) => onChange({ ...action, user_ids })}
        />
        <OptionChecklist
          label="User groups"
          options={sources.groups.map((group) => ({ value: group.id, label: group.name }))}
          value={action.group_ids}
          onChange={(group_ids) => onChange({ ...action, group_ids })}
        />
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${id}-message`}>Message</Label>
          <Textarea
            id={`${id}-message`}
            rows={2}
            maxLength={2000}
            value={action.message}
            onChange={(event) => onChange({ ...action, message: event.target.value })}
          />
        </div>
      </Row>
    );
  }
  if (action.type === 'add_comment') {
    return (
      <Row name={name} onRemove={onRemove}>
        <OptionSelect
          id={`${id}-visibility`}
          label="Visibility"
          value={action.visibility}
          options={VISIBILITY_OPTIONS}
          onChange={(visibility) =>
            onChange({ ...action, visibility: visibility as CommentVisibility })
          }
        />
        <div className="flex flex-col gap-1 lg:col-span-2">
          <Label htmlFor={`${id}-body`}>Comment</Label>
          <Textarea
            id={`${id}-body`}
            rows={2}
            value={action.body}
            onChange={(event) => onChange({ ...action, body: event.target.value })}
          />
        </div>
      </Row>
    );
  }
  const field = fields.find((candidate) => candidate.key === action.field);
  const options = field?.options ?? [];
  const setValue = (value: string | string[]) => onChange({ ...action, value });
  const { value } = action;
  // A multi-select field that the rule clears has no list of values yet.
  const isList = Array.isArray(value) || field?.kind === 'multi_select';
  return (
    <Row name={name} onRemove={onRemove}>
      <OptionSelect
        id={`${id}-field`}
        label="Field"
        value={action.field}
        options={fieldOptions(fields, action.field)}
        onChange={(next) =>
          onChange({
            ...action,
            field: next,
            value: fields.find((f) => f.key === next)?.kind === 'multi_select' ? [] : '',
          })
        }
      />
      {isList ? (
        <OptionChecklist
          label="New value"
          options={options}
          value={Array.isArray(value) ? value : []}
          onChange={setValue}
        />
      ) : options.length > 0 ? (
        <OptionSelect
          id={`${id}-value`}
          label="New value"
          emptyLabel={field?.clearable ? 'Nothing (clear the field)' : undefined}
          value={value}
          options={options}
          onChange={setValue}
        />
      ) : (
        field && (
          <div className="flex flex-col gap-1">
            <Label htmlFor={`${id}-value`}>New value</Label>
            <Input
              id={`${id}-value`}
              type={field.kind === 'number' ? 'number' : 'text'}
              step="any"
              placeholder={field.clearable ? 'Empty clears the field' : undefined}
              value={value}
              onChange={(event) => setValue(event.target.value)}
            />
          </div>
        )
      )}
    </Row>
  );
}

interface DryRunProps {
  /** Whether the rule is not ready to be tried. */
  disabled: boolean;
  body: AutomationRuleRequest;
  fields: readonly RuleField[];
}

/** Tries the rule, as it is in the form, on a ticket. */
function DryRun({ disabled, body, fields }: DryRunProps) {
  const id = useId();
  const [ticketKey, setTicketKey] = useState('');
  const [tried, setTried] = useState<{
    rule: AutomationRuleRequest;
    result: DryRunAutomationRuleResponse;
  } | null>(null);
  const { run, pending, error } = useAsyncAction();

  function test() {
    setTried(null);
    void run(async () => {
      const result = await apiFetch<DryRunAutomationRuleResponse>(
        '/api/v1/automation-rules/dry-run',
        { method: 'POST', body: JSON.stringify({ ticket_key: ticketKey, rule: body }) },
      );
      setTried({ rule: body, result });
    }, 'The rule could not be tested.');
  }

  return (
    <fieldset className="m-0 flex min-w-0 flex-col gap-2 border-0 p-0">
      <legend className="mb-1 p-0 text-sm font-medium text-foreground">Test on a ticket</legend>
      <p className="text-[0.8125rem] text-muted-foreground">
        Shows what the rule would do now, whatever sets it off. Nothing is changed and nobody is
        notified.
      </p>
      <div className="flex flex-wrap items-end gap-2">
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${id}-ticket`}>Ticket key</Label>
          <Input
            id={`${id}-ticket`}
            placeholder="INC-42"
            value={ticketKey}
            onChange={(event) => setTicketKey(event.target.value)}
            onKeyDown={(event) => {
              // Enter would save the rule.
              if (event.key === 'Enter') {
                event.preventDefault();
                if (!disabled && ticketKey.trim()) {
                  test();
                }
              }
            }}
          />
        </div>
        <Button
          type="button"
          variant="outline"
          disabled={disabled || pending || !ticketKey.trim()}
          onClick={test}
        >
          Test
        </Button>
      </div>
      {error && <RetryAlert size="compact" message={error} />}
      {tried && <DryRunResult {...tried} fields={fields} />}
    </fieldset>
  );
}

interface DryRunResultProps {
  rule: AutomationRuleRequest;
  result: DryRunAutomationRuleResponse;
  fields: readonly RuleField[];
}

function DryRunResult({ rule, result, fields }: DryRunResultProps) {
  const summary = {
    matched: `The rule would run on ${result.ticket_key}:`,
    skipped: `The rule matches ${result.ticket_key} but would do nothing:`,
    failed: `The rule matches ${result.ticket_key} but would fail:`,
  };
  return (
    <div
      role="status"
      className="flex flex-col gap-2 rounded-[var(--radius-control)] border border-border bg-[var(--color-surface-recessed)] p-3 text-sm"
    >
      <p className="font-medium text-foreground">
        {result.status ? summary[result.status] : `The rule does not match ${result.ticket_key}.`}
      </p>
      {result.error_message && <p>{result.error_message}</p>}
      {result.actions_applied.length > 0 && (
        <ul className="list-disc ps-5">
          {result.actions_applied.map((applied, index) => (
            <li key={index} className="break-words">
              {describeApplied(fields, applied)}
            </li>
          ))}
        </ul>
      )}
      <ul className="flex flex-col gap-1 text-[0.8125rem] text-muted-foreground">
        {(rule.conditions ?? []).map((condition, index) => {
          const matches = result.conditions[index];
          const Icon = matches ? Check : X;
          return (
            <li key={index} className="flex items-center gap-1.5">
              <Icon className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>
                {describeCondition(fields, condition)}
                <span className="sr-only">{matches ? ' (matches)' : ' (does not match)'}</span>
              </span>
            </li>
          );
        })}
      </ul>
    </div>
  );
}
