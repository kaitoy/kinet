import { AlertCircle, Pencil, Plus, Power, Trash2 } from 'lucide-react';
import { type FormEvent, useId, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { ListPager } from '@/components/ui/list-pager';
import { RetryAlert } from '@/components/ui/retry-alert';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { SELECT_EMPTY_VALUE, fromSelectValue, toSelectValue } from '@/lib/utils';
import { UserStatusBadge, WorkspaceViewHeader } from '@/shared/DesignPrimitives';
import { buildListQuery, LIST_PAGE_SIZE } from '@/shared/listQuery';
import { formatStatusLabel, getDetailFields, getStatusOptions } from '@/shared/ticketSchema';
import {
  APPROVAL_TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type ApprovalPolicyRecord,
  type ApprovalTicketType,
  type Page,
  type TicketSchemaBundle,
  type UserGroupRecord,
  type UserRecord,
} from '@/shared/types';
import { useAdminRequest } from '@/shared/useAdminRequest';
import { usePlatformResource } from '@/shared/usePlatformResource';
import { EditOnly } from '../readOnly';
import {
  ApproverPicker,
  GatedStatusesField,
  QUORUM_LABELS,
  QuorumFields,
  type ApproverSelection,
  type QuorumSelection,
} from './ApprovalFields';

/** Props for {@link ApprovalPoliciesView}. */
export interface ApprovalPoliciesViewProps {
  /** All users, including requesters, who can approve in the portal. */
  users: readonly UserRecord[];
  groups: readonly UserGroupRecord[];
  schema: TicketSchemaBundle;
  /** Returns to the ticket list. */
  onBackToActive?: () => void;
}

/** Editable policy form state; `''` means "Do not move" for the two target statuses. */
interface PolicyDraft extends ApproverSelection, QuorumSelection {
  name: string;
  ticket_type: ApprovalTicketType;
  criteria: [field: string, value: string][];
  trigger_status: string;
  gated_statuses: string[];
  on_approved_status: string;
  on_rejected_status: string;
  step_order: string;
  is_active: boolean;
}

/** Usual workflow of each ticket type, narrowed to the statuses the tenant still has. */
function defaultDraft(ticketType: ApprovalTicketType, schema: TicketSchemaBundle): PolicyDraft {
  const known = new Set(getStatusOptions(schema, ticketType).map((option) => option.option_key));
  const ifKnown = (status: string) => (known.has(status) ? status : '');
  const isChange = ticketType === 'change_request';
  return {
    name: '',
    ticket_type: ticketType,
    criteria: [],
    trigger_status: ifKnown(isChange ? 'submitted' : 'new'),
    gated_statuses: (isChange
      ? ['scheduled', 'in_progress', 'completed']
      : ['in_progress', 'fulfilled']
    ).filter((status) => known.has(status)),
    on_approved_status: ifKnown(isChange ? 'scheduled' : 'in_progress'),
    on_rejected_status: ifKnown(isChange ? 'draft' : 'rejected'),
    quorum_mode: 'any',
    required_count: '1',
    step_order: '1',
    is_active: true,
    approver_user_ids: [],
    approver_group_ids: [],
  };
}

function draftFromPolicy(policy: ApprovalPolicyRecord): PolicyDraft {
  return {
    name: policy.name,
    ticket_type: policy.ticket_type,
    criteria: Object.entries(policy.criteria),
    trigger_status: policy.trigger_status,
    gated_statuses: policy.gated_statuses,
    on_approved_status: policy.on_approved_status ?? '',
    on_rejected_status: policy.on_rejected_status ?? '',
    quorum_mode: policy.quorum_mode,
    required_count: String(policy.required_count),
    step_order: String(policy.step_order),
    is_active: policy.is_active,
    approver_user_ids: policy.approver_user_ids,
    approver_group_ids: policy.approver_group_ids,
  };
}

function draftToBody(draft: PolicyDraft) {
  return {
    ...draft,
    criteria: Object.fromEntries(draft.criteria.filter(([field]) => field)),
    on_approved_status: draft.on_approved_status || null,
    on_rejected_status: draft.on_rejected_status || null,
    required_count: Number(draft.required_count) || null,
    step_order: Number(draft.step_order) || 1,
  };
}

/**
 * Admin screen for the approval policies of Change Requests and Requests: which tickets need
 * approval, by whom, and what happens afterwards. Policies are not synced to the workbench, so
 * this screen reads and writes them through the admin REST API.
 */
export function ApprovalPoliciesView({
  users,
  groups,
  schema,
  onBackToActive,
}: ApprovalPoliciesViewProps) {
  const [offset, setOffset] = useState(0);
  const list = usePlatformResource<Page<ApprovalPolicyRecord>>(
    `/api/v1/approval-policies?${buildListQuery({ limit: LIST_PAGE_SIZE, offset })}`,
  );
  const { run, pending, error } = useAdminRequest();
  const [creating, setCreating] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const policies = list.data?.items ?? [];
  const total = list.data?.total ?? 0;

  async function save(path: string, method: string, body?: unknown) {
    if (await run(path, method, body)) {
      setCreating(false);
      setEditingId(null);
      list.reload();
    }
  }

  function summarize(policy: ApprovalPolicyRecord): string[] {
    const statusLabel = (status: string) => formatStatusLabel(schema, policy.ticket_type, status);
    const names = [
      ...policy.approver_group_ids.map((id) => groups.find((g) => g.id === id)?.name ?? id),
      ...policy.approver_user_ids.map((id) => users.find((u) => u.id === id)?.display_name ?? id),
    ];
    const fields = getDetailFields(schema, policy.ticket_type, { includeInactive: true });
    const quorum =
      policy.quorum_mode === 'min_count'
        ? `At least ${policy.required_count}`
        : QUORUM_LABELS[policy.quorum_mode];
    return [
      TICKET_TYPE_LABELS[policy.ticket_type],
      `Step ${policy.step_order}`,
      ...Object.entries(policy.criteria).map(([key, value]) => {
        const field = fields.find((f) => f.field_key === key);
        const option = field?.options.find((o) => o.option_key === value);
        return `${field?.label ?? key}: ${option?.label ?? value}`;
      }),
      `Requested in ${statusLabel(policy.trigger_status)}`,
      `Blocks ${policy.gated_statuses.map(statusLabel).join(', ')}`,
      `${quorum}: ${names.join(', ')}`,
    ];
  }

  return (
    <section className="flex min-w-0 flex-col gap-3.5" aria-label="Approval Policies">
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader
          title="Approval Policies"
          count={`${total} ${total === 1 ? 'policy' : 'policies'}`}
          onBack={onBackToActive}
        />
        <EditOnly>
          {creating ? (
            <PolicyForm
              label="New approval policy"
              initial={defaultDraft('change_request', schema)}
              {...{ users, groups, schema, pending }}
              onCancel={() => setCreating(false)}
              onSubmit={(body) => void save('/api/v1/approval-policies', 'POST', body)}
            />
          ) : (
            <div>
              <Button type="button" size="compact" onClick={() => setCreating(true)}>
                <Plus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>New Policy</span>
              </Button>
            </div>
          )}
        </EditOnly>
      </Card>

      {error && (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}
      {list.error && <RetryAlert size="compact" message={list.error} onRetry={list.reload} />}
      {list.data && total === 0 && (
        <p className="px-1 text-sm text-muted-foreground">
          No approval policies yet. Create one to require approval of Change Requests or Requests.
        </p>
      )}

      <ul className="flex flex-col gap-3">
        {policies.map((policy) => {
          const path = `/api/v1/approval-policies/${policy.id}`;
          return (
            <li key={policy.id}>
              <Card className="gap-3 p-4" aria-label={`Policy ${policy.name}`}>
                {editingId === policy.id ? (
                  <PolicyForm
                    label={`Edit ${policy.name}`}
                    initial={draftFromPolicy(policy)}
                    {...{ users, groups, schema, pending }}
                    onCancel={() => setEditingId(null)}
                    onSubmit={(body) => void save(path, 'PUT', body)}
                  />
                ) : (
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="flex min-w-0 flex-col gap-1.5">
                      <div className="inline-flex flex-wrap items-center gap-2">
                        <h3 className="text-base font-semibold text-foreground">{policy.name}</h3>
                        {!policy.is_active && <UserStatusBadge isActive={false} />}
                      </div>
                      <div className="flex flex-wrap gap-1.5">
                        {summarize(policy).map((part) => (
                          <Badge key={part} variant="outline" className="whitespace-normal">
                            {part}
                          </Badge>
                        ))}
                      </div>
                    </div>
                    <EditOnly>
                      <div className="inline-flex gap-2">
                        <Button
                          type="button"
                          variant="outline"
                          size="compact"
                          aria-label={`Edit ${policy.name}`}
                          onClick={() => setEditingId(policy.id)}
                        >
                          <Pencil className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                          <span>Edit</span>
                        </Button>
                        <Button
                          type="button"
                          variant="outline"
                          size="compact"
                          disabled={pending}
                          onClick={() =>
                            void save(
                              path,
                              'PUT',
                              draftToBody({
                                ...draftFromPolicy(policy),
                                is_active: !policy.is_active,
                              }),
                            )
                          }
                        >
                          <Power className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                          <span>{policy.is_active ? 'Deactivate' : 'Activate'}</span>
                        </Button>
                        <Button
                          type="button"
                          variant="outline"
                          size="compact"
                          disabled={pending}
                          aria-label={`Delete ${policy.name}`}
                          onClick={() => void save(path, 'DELETE')}
                        >
                          <Trash2 className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                          <span>Delete</span>
                        </Button>
                      </div>
                    </EditOnly>
                  </div>
                )}
              </Card>
            </li>
          );
        })}
      </ul>
      {list.data && <ListPager page={list.data} onOffsetChange={setOffset} />}
    </section>
  );
}

interface PolicyFormProps {
  label: string;
  initial: PolicyDraft;
  users: readonly UserRecord[];
  groups: readonly UserGroupRecord[];
  schema: TicketSchemaBundle;
  pending: boolean;
  onCancel: () => void;
  onSubmit: (body: ReturnType<typeof draftToBody>) => void;
}

function PolicyForm({
  label,
  initial,
  users,
  groups,
  schema,
  pending,
  onCancel,
  onSubmit,
}: PolicyFormProps) {
  const id = useId();
  const [draft, setDraft] = useState(initial);
  const change = (part: Partial<PolicyDraft>) => setDraft((prev) => ({ ...prev, ...part }));
  const statuses = getStatusOptions(schema, draft.ticket_type);
  const statusChoices = statuses.map((o) => ({ value: o.option_key, label: o.label }));
  const fields = getDetailFields(schema, draft.ticket_type);
  const incomplete =
    !draft.trigger_status ||
    draft.gated_statuses.length === 0 ||
    draft.criteria.some(([field, value]) => field && !value.trim()) ||
    draft.approver_user_ids.length + draft.approver_group_ids.length === 0;

  const setCriterion = (index: number, next: [string, string]) =>
    change({ criteria: draft.criteria.map((entry, i) => (i === index ? next : entry)) });

  function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    onSubmit(draftToBody(draft));
  }

  return (
    <form
      aria-label={label}
      className="grid grid-cols-1 items-start gap-3 sm:grid-cols-3"
      onSubmit={handleSubmit}
    >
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
      <Choice
        id={`${id}-type`}
        label="Ticket type"
        value={draft.ticket_type}
        options={APPROVAL_TICKET_TYPES.map((type) => ({
          value: type,
          label: TICKET_TYPE_LABELS[type],
        }))}
        onChange={(type) =>
          // Statuses and fields differ per type, so start over with those of the new one.
          setDraft({
            ...defaultDraft(type as ApprovalTicketType, schema),
            name: draft.name,
            approver_user_ids: draft.approver_user_ids,
            approver_group_ids: draft.approver_group_ids,
          })
        }
      />
      <div className="flex flex-col gap-1">
        <Label htmlFor={`${id}-order`}>Step order</Label>
        <Input
          id={`${id}-order`}
          type="number"
          required
          min={1}
          max={100}
          step={1}
          value={draft.step_order}
          onChange={(event) => change({ step_order: event.target.value })}
        />
      </div>

      <fieldset className="m-0 flex min-w-0 flex-col gap-2 border-0 p-0 sm:col-span-3">
        <legend className="mb-1 p-0 text-sm font-medium text-foreground">Applies when</legend>
        {draft.criteria.length === 0 && (
          <p className="m-0 text-[0.8125rem] text-muted-foreground">
            Every {TICKET_TYPE_LABELS[draft.ticket_type]}
          </p>
        )}
        {draft.criteria.map(([key, value], index) => {
          const field = fields.find((f) => f.field_key === key);
          const options = field?.options.filter((o) => o.is_active) ?? [];
          return (
            <div key={index} className="grid grid-cols-1 items-end gap-2 sm:grid-cols-[1fr_1fr_auto]">
              <Choice
                id={`${id}-field-${index}`}
                label="Field"
                value={key}
                options={fields
                  .filter(
                    (f) =>
                      f.field_key === key || !draft.criteria.some(([k]) => k === f.field_key),
                  )
                  .map((f) => ({ value: f.field_key, label: f.label }))}
                onChange={(next) => setCriterion(index, [next, ''])}
              />
              {options.length > 0 ? (
                <Choice
                  id={`${id}-value-${index}`}
                  label="Value"
                  value={value}
                  options={options.map((o) => ({ value: o.option_key, label: o.label }))}
                  onChange={(next) => setCriterion(index, [key, next])}
                />
              ) : (
                <div className="flex flex-col gap-1">
                  <Label htmlFor={`${id}-value-${index}`}>Value</Label>
                  <Input
                    id={`${id}-value-${index}`}
                    maxLength={200}
                    value={value}
                    onChange={(event) => setCriterion(index, [key, event.target.value])}
                  />
                </div>
              )}
              <Button
                type="button"
                variant="outline"
                size="compact"
                aria-label={`Remove condition ${index + 1}`}
                onClick={() => change({ criteria: draft.criteria.filter((_, i) => i !== index) })}
              >
                <Trash2 className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              </Button>
            </div>
          );
        })}
        {draft.criteria.length < fields.length && (
          <div>
            <Button
              type="button"
              variant="outline"
              size="compact"
              onClick={() => change({ criteria: [...draft.criteria, ['', '']] })}
            >
              <Plus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Add Condition</span>
            </Button>
          </div>
        )}
      </fieldset>

      <Choice
        id={`${id}-trigger`}
        label="Request approval in"
        value={draft.trigger_status}
        options={statuses
          .filter((o) => !o.is_closed)
          .map((o) => ({ value: o.option_key, label: o.label }))}
        onChange={(status) =>
          change({
            trigger_status: status,
            gated_statuses: draft.gated_statuses.filter((s) => s !== status),
          })
        }
      />
      <Choice
        id={`${id}-approved`}
        label="When approved, move to"
        emptyLabel="Do not move"
        value={draft.on_approved_status}
        options={statusChoices.filter((o) => o.value !== draft.trigger_status)}
        onChange={(status) => change({ on_approved_status: status })}
      />
      <Choice
        id={`${id}-rejected`}
        label="When rejected, move to"
        emptyLabel="Do not move"
        value={draft.on_rejected_status}
        options={statusChoices.filter(
          (o) => o.value !== draft.trigger_status && !draft.gated_statuses.includes(o.value),
        )}
        onChange={(status) => change({ on_rejected_status: status })}
      />
      <div className="sm:col-span-3">
        <GatedStatusesField
          options={statuses.filter(
            (o) =>
              !o.is_initial &&
              o.option_key !== draft.trigger_status &&
              o.option_key !== draft.on_rejected_status,
          )}
          value={draft.gated_statuses}
          onChange={(gated) => change({ gated_statuses: gated })}
        />
      </div>
      <div className="sm:col-span-3">
        <ApproverPicker value={draft} users={users} groups={groups} onChange={change} />
      </div>
      <QuorumFields value={draft} onChange={change} />
      <div className="flex gap-2 sm:col-span-3">
        <Button type="submit" size="compact" disabled={pending || incomplete}>
          Save Policy
        </Button>
        <Button type="button" variant="outline" size="compact" onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </form>
  );
}

interface ChoiceProps {
  id: string;
  label: string;
  /** Offers an empty choice with this label. */
  emptyLabel?: string;
  value: string;
  options: readonly { value: string; label: string }[];
  onChange: (value: string) => void;
}

function Choice({ id, label, emptyLabel, value, options, onChange }: ChoiceProps) {
  return (
    <div className="flex flex-col gap-1">
      <Label htmlFor={id}>{label}</Label>
      <Select
        value={emptyLabel ? toSelectValue(value) : value}
        onValueChange={(next) => onChange(fromSelectValue(next))}
      >
        <SelectTrigger id={id} className="w-full">
          <SelectValue placeholder="Choose..." />
        </SelectTrigger>
        <SelectContent>
          {emptyLabel && <SelectItem value={SELECT_EMPTY_VALUE}>{emptyLabel}</SelectItem>}
          {options.map((option) => (
            <SelectItem key={option.value} value={option.value}>
              {option.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}
