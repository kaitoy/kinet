import { AlertCircle, Pencil, Plus, Power, Trash2 } from 'lucide-react';
import { type FormEvent, useId, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { SELECT_EMPTY_VALUE, fromSelectValue, toSelectValue } from '@/lib/utils';
import type { TableHeaderFilterOption as Option } from '@/components/ui/table-header-menu';
import { UserStatusBadge, WorkspaceViewHeader } from '@/shared/DesignPrimitives';
import { getAllStatusOptions, getPriorityOptions, getStatusOptions } from '@/shared/ticketSchema';
import {
  TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type TicketFieldOption,
  type TicketQueueFilter,
  type TicketQueueRecord,
  type TicketSchemaBundle,
  type TicketType,
  type UserGroupRecord,
  type UserRecord,
} from '@/shared/types';
import { useAdminRequest } from '@/shared/useAdminRequest';
import { EditOnly } from '../readOnly';

/** Props for {@link QueuesView}. */
export interface QueuesViewProps {
  /** All ticket queues (active and inactive) from local synced SQLite. */
  queues: readonly TicketQueueRecord[];
  /** User groups for queue visibility and the group filter. */
  groups: readonly UserGroupRecord[];
  /** Active operator and admin users for the assignee filter. */
  operators: readonly UserRecord[];
  /** Ticket schema for status and priority options. */
  schema: TicketSchemaBundle;
  /** Returns to the ticket list. */
  onBackToActive?: () => void;
}

type FilterKey = keyof TicketQueueFilter;

/** Filter fields in form and summary order. */
const FILTER_FIELDS: readonly [FilterKey, string][] = [
  ['ticketType', 'Type'],
  ['status', 'Status'],
  ['priority', 'Priority'],
  ['assigneeId', 'Assignee'],
  ['assigneeGroupId', 'Group'],
];

/** Editable queue form state; `''` means "Everyone" for `visibleTo` and "Any" for filters. */
interface QueueDraft {
  name: string;
  description: string;
  /** `''` for a global queue, otherwise the owning group ID. */
  visibleTo: string;
  filter: Record<FilterKey, string>;
  displayOrder: string;
}

const EMPTY_FILTER: QueueDraft['filter'] = {
  ticketType: '',
  status: '',
  priority: '',
  assigneeId: '',
  assigneeGroupId: '',
};

const EMPTY_DRAFT: QueueDraft = {
  name: '',
  description: '',
  visibleTo: '',
  filter: EMPTY_FILTER,
  displayOrder: '0',
};

function draftFromQueue(queue: TicketQueueRecord): QueueDraft {
  return {
    name: queue.name,
    description: queue.description,
    visibleTo: queue.group_id ?? '',
    filter: { ...EMPTY_FILTER, ...queue.filter_definition },
    displayOrder: String(queue.display_order),
  };
}

function draftToBody(draft: QueueDraft) {
  return {
    name: draft.name,
    description: draft.description,
    group_id: draft.visibleTo || null,
    filter_definition: Object.fromEntries(Object.entries(draft.filter).filter(([, v]) => v)),
    display_order: Number(draft.displayOrder) || 0,
  };
}

function toOptions(options: readonly TicketFieldOption[]): Option[] {
  return options.map((o) => ({ value: o.option_key, label: o.label }));
}

function labelOf(options: readonly Option[], value: string): string {
  return options.find((o) => o.value === value)?.label ?? value;
}

/**
 * Admin screen for creating, editing, activating/deactivating, and deleting custom ticket queues:
 * saved list filters shown in the Operator Workbench sidebar to everyone or to one group's members.
 * Reads queues from local SQLite and writes through the admin REST API.
 */
export function QueuesView({ queues, groups, operators, schema, onBackToActive }: QueuesViewProps) {
  const idPrefix = useId();
  const [createDraft, setCreateDraft] = useState<QueueDraft>(EMPTY_DRAFT);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState<QueueDraft>(EMPTY_DRAFT);
  const { run, pending, error } = useAdminRequest();

  const groupOptions: Option[] = groups.map((g) => ({ value: g.id, label: g.name }));
  // Statuses differ per ticket type; with no type, offer every type's statuses.
  const optionsFor = (key: FilterKey, ticketType: string): Option[] => {
    switch (key) {
      case 'ticketType':
        return TICKET_TYPES.map((t) => ({ value: t, label: TICKET_TYPE_LABELS[t] }));
      case 'status':
        return toOptions(
          ticketType
            ? getStatusOptions(schema, ticketType as TicketType)
            : getAllStatusOptions(schema),
        );
      case 'priority':
        return toOptions(getPriorityOptions(schema));
      case 'assigneeId':
        return [
          { value: 'unassigned', label: 'Unassigned' },
          ...operators.map((op) => ({ value: op.id, label: op.display_name })),
        ];
      case 'assigneeGroupId':
        return [{ value: 'unassigned', label: 'No group' }, ...groupOptions];
    }
  };

  async function handleCreate(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (await run('/api/v1/ticket-queues', 'POST', draftToBody(createDraft))) {
      setCreateDraft(EMPTY_DRAFT);
    }
  }

  async function handleSaveEdit(event: FormEvent<HTMLFormElement>, queueId: string) {
    event.preventDefault();
    if (await run(`/api/v1/ticket-queues/${queueId}`, 'PATCH', draftToBody(editDraft))) {
      setEditingId(null);
    }
  }

  function renderFields(prefix: string, draft: QueueDraft, onChange: (next: QueueDraft) => void) {
    const setFilter = (key: FilterKey, value: string) => {
      const filter = { ...draft.filter, [key]: value };
      // Drop a status that the newly selected ticket type does not have.
      if (
        key === 'ticketType' &&
        filter.status &&
        !optionsFor('status', value).some((o) => o.value === filter.status)
      ) {
        filter.status = '';
      }
      onChange({ ...draft, filter });
    };
    return (
      <>
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${prefix}-name`}>Name</Label>
          <Input
            id={`${prefix}-name`}
            required
            maxLength={200}
            value={draft.name}
            onChange={(event) => onChange({ ...draft, name: event.target.value })}
          />
        </div>
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${prefix}-description`}>Description</Label>
          <Input
            id={`${prefix}-description`}
            maxLength={2000}
            value={draft.description}
            onChange={(event) => onChange({ ...draft, description: event.target.value })}
          />
        </div>
        <OptionSelect
          id={`${prefix}-visible-to`}
          label="Visible to"
          emptyLabel="Everyone"
          value={draft.visibleTo}
          options={groupOptions}
          onChange={(visibleTo) => onChange({ ...draft, visibleTo })}
        />
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${prefix}-order`}>Order</Label>
          <Input
            id={`${prefix}-order`}
            type="number"
            step={1}
            value={draft.displayOrder}
            onChange={(event) => onChange({ ...draft, displayOrder: event.target.value })}
          />
        </div>
        {FILTER_FIELDS.map(([key, label]) => (
          <OptionSelect
            key={key}
            id={`${prefix}-${key}`}
            label={label}
            value={draft.filter[key]}
            options={optionsFor(key, draft.filter.ticketType)}
            onChange={(value) => setFilter(key, value)}
          />
        ))}
      </>
    );
  }

  function summarize(queue: TicketQueueRecord): string[] {
    const f = queue.filter_definition;
    const parts = FILTER_FIELDS.flatMap(([key, label]) => {
      const value = f[key];
      return value ? [`${label}: ${labelOf(optionsFor(key, f.ticketType ?? ''), value)}`] : [];
    });
    return parts.length > 0 ? parts : ['All active tickets'];
  }

  return (
    <section className="flex min-w-0 flex-col gap-3.5" aria-label="Queues">
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader
          title="Queues"
          count={`${queues.length} ${queues.length === 1 ? 'queue' : 'queues'}`}
          onBack={onBackToActive}
        />
        <EditOnly>
          <form
            aria-label="New queue"
            className="grid grid-cols-1 items-end gap-2 sm:grid-cols-4"
            onSubmit={(event) => void handleCreate(event)}
          >
            {renderFields(`${idPrefix}-new`, createDraft, setCreateDraft)}
            <div className="sm:col-span-4">
              <Button type="submit" size="compact" disabled={pending}>
                <Plus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>New Queue</span>
              </Button>
            </div>
          </form>
        </EditOnly>
      </Card>

      {error && (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}

      {queues.length === 0 && (
        <p className="px-1 text-sm text-muted-foreground">
          No queues yet. Create one to add a saved ticket list to the sidebar.
        </p>
      )}

      <ul className="flex flex-col gap-3">
        {queues.map((queue) => (
          <li key={queue.id}>
            <Card className="gap-3 p-4" aria-label={`Queue ${queue.name}`}>
              {editingId === queue.id ? (
                <form
                  aria-label={`Edit ${queue.name}`}
                  className="grid grid-cols-1 items-end gap-2 sm:grid-cols-4"
                  onSubmit={(event) => void handleSaveEdit(event, queue.id)}
                >
                  {renderFields(`${idPrefix}-${queue.id}`, editDraft, setEditDraft)}
                  <div className="flex gap-2 sm:col-span-4">
                    <Button type="submit" size="compact" disabled={pending}>
                      Save
                    </Button>
                    <Button
                      type="button"
                      variant="outline"
                      size="compact"
                      onClick={() => setEditingId(null)}
                    >
                      Cancel
                    </Button>
                  </div>
                </form>
              ) : (
                <div className="flex flex-wrap items-start justify-between gap-2">
                  <div className="flex min-w-0 flex-col gap-1">
                    <div className="inline-flex flex-wrap items-center gap-2">
                      <h3 className="text-base font-semibold text-foreground">{queue.name}</h3>
                      <span className="text-xs text-muted-foreground">
                        {queue.group_id
                          ? `Visible to ${labelOf(groupOptions, queue.group_id)}`
                          : 'Visible to everyone'}
                      </span>
                      {!queue.is_active && <UserStatusBadge isActive={false} />}
                    </div>
                    {queue.description && (
                      <p className="text-[0.8125rem] text-muted-foreground">{queue.description}</p>
                    )}
                    <div className="flex flex-wrap gap-1.5">
                      {summarize(queue).map((part) => (
                        <Badge key={part} variant="outline">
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
                        onClick={() => {
                          setEditingId(queue.id);
                          setEditDraft(draftFromQueue(queue));
                        }}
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
                          void run(`/api/v1/ticket-queues/${queue.id}`, 'PATCH', {
                            is_active: !queue.is_active,
                          })
                        }
                      >
                        <Power className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                        <span>{queue.is_active ? 'Deactivate' : 'Activate'}</span>
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="compact"
                        disabled={pending}
                        aria-label={`Delete ${queue.name}`}
                        onClick={() => void run(`/api/v1/ticket-queues/${queue.id}`, 'DELETE')}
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
        ))}
      </ul>
    </section>
  );
}

interface OptionSelectProps {
  id: string;
  label: string;
  /** Label of the `''` choice. */
  emptyLabel?: string;
  value: string;
  options: readonly Option[];
  onChange: (value: string) => void;
}

function OptionSelect({ id, label, emptyLabel = 'Any', value, options, onChange }: OptionSelectProps) {
  return (
    <div className="flex flex-col gap-1">
      <Label htmlFor={id}>{label}</Label>
      <Select value={toSelectValue(value)} onValueChange={(next) => onChange(fromSelectValue(next))}>
        <SelectTrigger id={id} className="w-full">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value={SELECT_EMPTY_VALUE}>{emptyLabel}</SelectItem>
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
