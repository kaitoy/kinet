import { Archive } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import {
  BOOL_FILTER_OPTIONS,
  boolCell,
  type DataTableColumnDef,
  type DataTableColumnFilter,
} from '@/components/ui/data-table';
import type { TableHeaderFilterOption } from '@/components/ui/table-header-menu';
import { TruncatedCell } from '@/components/ui/truncated-cell';
import {
  PriorityBadge,
  StatusPill,
  TicketTypeBadge,
} from '@/shared/DesignPrimitives';
import {
  buildDynamicDetailsDraft,
  buildDynamicDetailsPayload,
  formatDetailDisplayValue,
  formatDetailOptionLabel,
  formatPriorityLabel,
  formatStatusLabel,
  getAllStatusOptions,
  getDetailFieldOptions,
  getDetailFields,
  getPriorityOptions,
  getStatusOptions,
} from '@/shared/ticketSchema';
import {
  TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type TicketFieldDefinition,
  type TicketRecord,
  type TicketSchemaBundle,
  type TicketType,
  type UserGroupRecord,
  type UserRecord,
} from '@/shared/types';
import type { UpdateTicketPatch } from '../sync/mutations';
import { formatRelativeTime, formatTimestamp } from '../ticketFieldMeta';
import { InlineEditCell, type InlineEditOption } from './InlineEditCell';

/** Detail field kinds that can be edited inline in a table cell. */
const INLINE_DETAIL_KINDS = new Set(['select', 'boolean', 'text', 'number', 'datetime']);

/** Options for {@link buildTicketColumns}. */
export interface BuildTicketColumnsOptions {
  /** Active ticket schema bundle providing dynamic status, priority, and custom detail fields. */
  schema: TicketSchemaBundle;
  /** Assignable operators offered in the Assignee column filter. */
  operators: readonly UserRecord[];
  /** Lookup map of all known users keyed by user ID. */
  usersById: Map<string, UserRecord>;
  /** Known user groups; when non-empty, adds a sortable, filterable Group column. */
  groups?: readonly UserGroupRecord[];
  /** When scoped to a single ticket type queue, narrows status & custom detail fields to that type. */
  selectedTicketType?: TicketType | null;
  /** Hides the Type column's filter control (e.g. when ticket type is driven by the sidebar). */
  hideTypeFilter?: boolean;
  /** Hides the Type column completely (e.g. when viewing a single-type queue). */
  hideTypeColumn?: boolean;
  /** Includes inactive schema options in filters (used by Archive Search for historical records). */
  includeInactiveOptions?: boolean;
  /** Includes the `Archived` column (used by Archive Search). */
  showArchivedColumn?: boolean;
  /** Called when the user activates a row's ticket key button. */
  onActivateTicket: (ticket: TicketRecord) => void;
  /**
   * Saves an inline cell edit. When set, title, priority, status, assignee,
   * group, and eligible custom detail cells become editable in place.
   */
  onUpdateTicket?: (ticket: TicketRecord, patch: UpdateTicketPatch) => Promise<void>;
}

/**
 * Collects deduplicated active custom `details` field definitions available as
 * optional table columns for the given `selectedTicketType` (or across all
 * ticket types when viewing All Tickets).
 */
export function collectTableDetailFields(
  schema: TicketSchemaBundle,
  selectedTicketType?: TicketType | null,
): TicketFieldDefinition[] {
  if (selectedTicketType) {
    return getDetailFields(schema, selectedTicketType);
  }

  const byKey = new Map<string, TicketFieldDefinition>();
  const globalFields = schema.fields
    .filter((f) => f.storage_kind === 'detail' && f.scope === 'global' && f.is_active)
    .sort((a, b) => a.display_order - b.display_order || a.id.localeCompare(b.id));

  for (const field of globalFields) {
    byKey.set(field.field_key, field);
  }

  for (const ticketType of TICKET_TYPES) {
    const typeFields = schema.fields
      .filter((f) => f.storage_kind === 'detail' && f.scope === ticketType && f.is_active)
      .sort((a, b) => a.display_order - b.display_order || a.id.localeCompare(b.id));
    for (const field of typeFields) {
      const existing = byKey.get(field.field_key);
      if (!existing) {
        byKey.set(field.field_key, field);
      } else if (
        existing.field_kind === field.field_kind &&
        (field.field_kind === 'select' || field.field_kind === 'multi_select')
      ) {
        const mergedOpts = [...existing.options];
        const seenKeys = new Set(mergedOpts.map((o) => o.option_key));
        for (const opt of field.options) {
          if (!seenKeys.has(opt.option_key)) {
            seenKeys.add(opt.option_key);
            mergedOpts.push(opt);
          }
        }
        byKey.set(field.field_key, { ...existing, options: mergedOpts });
      }
    }
  }

  return Array.from(byKey.values());
}

function buildDetailColumnFilter(
  field: TicketFieldDefinition,
  includeInactive: boolean,
): DataTableColumnFilter {
  const orderedOptions = [...field.options]
    .sort((a, b) => a.display_order - b.display_order || a.id.localeCompare(b.id))
    .filter((opt) => includeInactive || opt.is_active)
    .map<TableHeaderFilterOption>((opt) => ({
      value: opt.option_key,
      label: opt.is_active ? opt.label : `${opt.label} (Inactive)`,
    }));

  switch (field.field_kind) {
    case 'select':
      return {
        kind: 'select',
        options: orderedOptions,
        allLabel: 'All',
      };
    case 'boolean':
      return {
        kind: 'select',
        options: BOOL_FILTER_OPTIONS,
        allLabel: 'All',
      };
    case 'multi_select':
      return {
        kind: 'multi_select',
        options: orderedOptions,
      };
    case 'text':
    case 'textarea':
    case 'number':
    case 'datetime':
      return {
        kind: 'text',
        placeholder: `Filter ${field.label.toLowerCase()}...`,
      };
  }
}

function resolveRequesterDisplay(
  ticket: TicketRecord,
  usersById: Map<string, UserRecord>,
): string {
  const linked = ticket.requester_id ? usersById.get(ticket.requester_id) : undefined;
  return (
    ticket.requester_name?.trim() ||
    linked?.display_name ||
    ticket.requester_email?.trim() ||
    linked?.email ||
    '—'
  );
}

/**
 * Builds the shared {@link DataTableColumnDef} array for Operator Workbench
 * ticket tables ({@link TicketList} and {@link ArchiveSearchView}), combining
 * built-in ticket fields with dynamic schema-defined custom detail columns.
 */
export function buildTicketColumns({
  schema,
  operators,
  usersById,
  groups = [],
  selectedTicketType = null,
  hideTypeFilter = false,
  hideTypeColumn = false,
  includeInactiveOptions = false,
  showArchivedColumn = false,
  onActivateTicket,
  onUpdateTicket,
}: BuildTicketColumnsOptions): DataTableColumnDef<TicketRecord>[] {
  const statusOptions: TableHeaderFilterOption[] = (
    selectedTicketType
      ? getStatusOptions(schema, selectedTicketType, { includeInactive: includeInactiveOptions })
      : getAllStatusOptions(schema, { includeInactive: includeInactiveOptions })
  ).map((opt) => ({
    value: opt.option_key,
    label: opt.is_active ? opt.label : `${opt.label} (Inactive)`,
  }));

  const priorityOptions: TableHeaderFilterOption[] = getPriorityOptions(schema, {
    includeInactive: includeInactiveOptions,
  }).map((opt) => ({
    value: opt.option_key,
    label: opt.is_active ? opt.label : `${opt.label} (Inactive)`,
  }));

  const assigneeOptions: TableHeaderFilterOption[] = [
    { value: 'unassigned', label: 'Unassigned' },
    ...operators.map((op) => ({ value: op.id, label: op.display_name })),
  ];

  const typeOptions: TableHeaderFilterOption[] = TICKET_TYPES.map((type) => ({
    value: type,
    label: TICKET_TYPE_LABELS[type],
  }));

  const editable = Boolean(onUpdateTicket);
  async function saveEdit(ticket: TicketRecord, patch: UpdateTicketPatch): Promise<string | null> {
    try {
      await onUpdateTicket?.(ticket, patch);
      return null;
    } catch (error) {
      return error instanceof Error ? error.message : 'Update failed.';
    }
  }

  const columns: DataTableColumnDef<TicketRecord>[] = [
    {
      id: 'ticket_key',
      header: 'Key',
      visibility: 'always',
      noTruncate: true,
      sortKey: 'ticket_key',
      filterKey: 'ticket_key',
      filter: { kind: 'text', placeholder: 'Filter key...' },
      cell: (ticket) => (
        <button
          type="button"
          onClick={() => onActivateTicket(ticket)}
          className="cursor-pointer rounded-[var(--radius-xs)] font-mono text-xs leading-4 font-semibold whitespace-nowrap text-primary tabular-nums hover:underline focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring"
        >
          {ticket.ticket_key}
        </button>
      ),
    },
  ];

  if (!hideTypeColumn) {
    columns.push({
      id: 'ticket_type',
      header: 'Type',
      visibility: 'default',
      noTruncate: true,
      sortKey: 'ticket_type',
      filterKey: 'ticket_type',
      filter: hideTypeFilter
        ? undefined
        : {
            kind: 'select',
            options: typeOptions,
            allLabel: 'All types',
          },
      cell: (ticket) => <TicketTypeBadge ticketType={ticket.ticket_type} />,
    });
  }

  columns.push(
    {
      id: 'title',
      header: 'Title',
      visibility: 'always',
      sortKey: 'title',
      filterKey: 'title',
      filter: { kind: 'text', placeholder: 'Filter title...' },
      className: 'font-semibold text-foreground',
      noTruncate: editable,
      shrinkable: editable,
      cell: (ticket) =>
        editable ? (
          <InlineEditCell
            kind="text"
            label={`Edit title of ${ticket.ticket_key}`}
            value={ticket.title}
            display={ticket.title}
            onCommit={(title) => saveEdit(ticket, { title })}
          />
        ) : (
          ticket.title
        ),
    },
    {
      id: 'priority',
      header: 'Priority',
      visibility: 'default',
      noTruncate: true,
      sortKey: 'priority',
      filterKey: 'priority',
      filter: {
        kind: 'select',
        options: priorityOptions,
        allLabel: 'All priorities',
      },
      cell: (ticket) => {
        const display = <PriorityBadge schema={schema} priority={ticket.priority} />;
        if (!editable) {
          return display;
        }
        return (
          <InlineEditCell
            kind="select"
            label={`Edit priority of ${ticket.ticket_key}`}
            value={ticket.priority}
            display={display}
            options={getPriorityOptions(schema, { includeCurrentKey: ticket.priority }).map(
              (opt) => ({
                value: opt.option_key,
                label: formatPriorityLabel(schema, opt.option_key, { markInactive: true }),
              }),
            )}
            onCommit={(priority) => saveEdit(ticket, { priority })}
          />
        );
      },
    },
    {
      id: 'status',
      header: 'Status',
      visibility: 'default',
      noTruncate: true,
      sortKey: 'status',
      filterKey: 'status',
      filter: {
        kind: 'select',
        options: statusOptions,
        allLabel: 'All statuses',
      },
      cell: (ticket) => {
        const display = (
          <StatusPill schema={schema} ticketType={ticket.ticket_type} status={ticket.status} />
        );
        if (!editable) {
          return display;
        }
        // Only the statuses of this row's ticket type are offered.
        return (
          <InlineEditCell
            kind="select"
            label={`Edit status of ${ticket.ticket_key}`}
            value={ticket.status}
            display={display}
            options={getStatusOptions(schema, ticket.ticket_type, {
              includeCurrentKey: ticket.status,
            }).map((opt) => ({
              value: opt.option_key,
              label: formatStatusLabel(schema, ticket.ticket_type, opt.option_key, {
                markInactive: true,
              }),
            }))}
            onCommit={(status) =>
              saveEdit(ticket, { status, ticket_type: ticket.ticket_type })
            }
          />
        );
      },
    },
    {
      id: 'assignee',
      header: 'Assignee',
      visibility: 'default',
      sortKey: 'assignee',
      filterKey: 'assignee',
      filter: {
        kind: 'select',
        options: assigneeOptions,
        allLabel: 'Anyone',
      },
      className: 'text-muted-foreground',
      noTruncate: editable,
      shrinkable: editable,
      cell: (ticket) => {
        const display = ticket.assignee_id
          ? (usersById.get(ticket.assignee_id)?.display_name ?? 'Assigned')
          : 'Unassigned';
        if (!editable) {
          return display;
        }
        const options: InlineEditOption[] = [{ value: '', label: 'Unassigned' }];
        if (ticket.assignee_id && !operators.some((op) => op.id === ticket.assignee_id)) {
          options.push({ value: ticket.assignee_id, label: display });
        }
        options.push(...operators.map((op) => ({ value: op.id, label: op.display_name })));
        return (
          <InlineEditCell
            kind="select"
            label={`Edit assignee of ${ticket.ticket_key}`}
            value={ticket.assignee_id ?? ''}
            display={display}
            options={options}
            onCommit={(id) => saveEdit(ticket, { assignee_id: id || null })}
          />
        );
      },
    },
  );

  if (groups.length > 0) {
    const groupNames = new Map(groups.map((g) => [g.id, g.name]));
    columns.push({
      id: 'assignee_group',
      header: 'Group',
      visibility: 'default',
      sortKey: 'assignee_group',
      filterKey: 'assignee_group',
      filter: {
        kind: 'select',
        options: [
          { value: 'unassigned', label: 'No group' },
          ...groups.map((g) => ({
            value: g.id,
            label: g.is_active ? g.name : `${g.name} (Inactive)`,
          })),
        ],
        allLabel: 'Any group',
      },
      className: 'text-muted-foreground',
      noTruncate: editable,
      shrinkable: editable,
      cell: (ticket) => {
        const display = ticket.assignee_group_id
          ? (groupNames.get(ticket.assignee_group_id) ?? 'Assigned')
          : 'No group';
        if (!editable) {
          return display;
        }
        return (
          <InlineEditCell
            kind="select"
            label={`Edit group of ${ticket.ticket_key}`}
            value={ticket.assignee_group_id ?? ''}
            display={display}
            options={[
              { value: '', label: 'No group' },
              ...groups
                .filter((g) => g.is_active || g.id === ticket.assignee_group_id)
                .map((g) => ({
                  value: g.id,
                  label: g.is_active ? g.name : `${g.name} (Inactive)`,
                })),
            ]}
            onCommit={(id) => saveEdit(ticket, { assignee_group_id: id || null })}
          />
        );
      },
    });
  }

  if (showArchivedColumn) {
    columns.push({
      id: 'is_archived',
      header: 'Archived',
      visibility: 'default',
      noTruncate: true,
      sortKey: 'is_archived',
      cell: (ticket) =>
        ticket.is_archived ? (
          <Badge
            variant="outline"
            className="border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] font-mono text-[0.71875rem] text-[var(--color-waiting-fg)]"
          >
            <Archive className="size-3 shrink-0" aria-hidden="true" focusable="false" />
            <span>Archived</span>
          </Badge>
        ) : (
          <span className="font-mono text-xs text-muted-foreground">Active</span>
        ),
    });
  }

  columns.push(
    {
      id: 'updated_at',
      header: 'Updated',
      visibility: 'default',
      noTruncate: true,
      sortKey: 'updated_at',
      cell: (ticket) => (
        <time
          className="font-mono text-xs font-medium whitespace-nowrap text-muted-foreground tabular-nums"
          dateTime={ticket.updated_at}
          title={formatTimestamp(ticket.updated_at)}
        >
          {formatRelativeTime(ticket.updated_at)}
        </time>
      ),
    },
    {
      id: 'requester',
      header: 'Requester',
      visibility: 'optional',
      sortKey: 'requester',
      filterKey: 'requester',
      filter: { kind: 'text', placeholder: 'Filter requester...' },
      className: 'text-muted-foreground',
      cell: (ticket) => resolveRequesterDisplay(ticket, usersById),
    },
    {
      id: 'created_at',
      header: 'Created',
      visibility: 'optional',
      noTruncate: true,
      sortKey: 'created_at',
      cell: (ticket) => (
        <time
          className="font-mono text-xs font-medium whitespace-nowrap text-muted-foreground tabular-nums"
          dateTime={ticket.created_at}
          title={formatTimestamp(ticket.created_at)}
        >
          {formatTimestamp(ticket.created_at)}
        </time>
      ),
    },
  );

  const detailFields = collectTableDetailFields(schema, selectedTicketType);
  // A column merges same-key fields across types; editing uses the row's own type definition.
  const rowDetailFields = new Map(
    TICKET_TYPES.map((type) => [
      type,
      new Map(getDetailFields(schema, type).map((f) => [f.field_key, f])),
    ]),
  );
  for (const field of detailFields) {
    const renderDetail = (ticket: TicketRecord) => {
      const raw = (ticket.details as Record<string, unknown> | undefined)?.[field.field_key];
      if (field.field_kind === 'boolean') {
        return boolCell(typeof raw === 'boolean' ? raw : null);
      }
      if (field.field_kind === 'datetime' && typeof raw === 'string' && raw.trim()) {
        return (
          <time dateTime={raw} title={formatTimestamp(raw)}>
            {formatTimestamp(raw)}
          </time>
        );
      }
      return formatDetailDisplayValue(field, raw) ?? '—';
    };
    const colId = `detail:${field.field_key}`;
    columns.push({
      id: colId,
      header: field.label,
      visibility: 'optional',
      sortKey: field.field_kind === 'multi_select' ? undefined : colId,
      filterKey: colId,
      filter: buildDetailColumnFilter(field, includeInactiveOptions),
      className:
        field.field_kind === 'boolean'
          ? 'text-center font-mono text-muted-foreground'
          : field.field_kind === 'number' || field.field_kind === 'datetime'
            ? 'font-mono text-xs text-muted-foreground tabular-nums'
            : 'text-muted-foreground',
      noTruncate: editable,
      shrinkable: editable,
      cell: (ticket) => {
        const display = renderDetail(ticket);
        const rowField = rowDetailFields.get(ticket.ticket_type)?.get(field.field_key);
        if (!editable || !rowField || !INLINE_DETAIL_KINDS.has(rowField.field_kind)) {
          return editable ? <TruncatedCell>{display}</TruncatedCell> : display;
        }
        const existing = (ticket.details as Record<string, unknown> | null) ?? {};
        const draftValue = buildDynamicDetailsDraft([rowField], existing)[field.field_key];
        const value = typeof draftValue === 'string' ? draftValue : '';
        const commit = (next: string) => {
          const { details, error } = buildDynamicDetailsPayload(
            [rowField],
            { [field.field_key]: next },
            { mode: 'update', existingDetails: existing },
          );
          return error
            ? Promise.resolve(error)
            : saveEdit(ticket, { details: { ...existing, ...details } });
        };
        const label = `Edit ${field.label} of ${ticket.ticket_key}`;
        if (rowField.field_kind === 'select' || rowField.field_kind === 'boolean') {
          const options: InlineEditOption[] =
            rowField.field_kind === 'boolean'
              ? [
                  { value: 'true', label: 'Yes' },
                  { value: 'false', label: 'No' },
                ]
              : getDetailFieldOptions(rowField, value ? [value] : []).map((opt) => ({
                  value: opt.option_key,
                  label: formatDetailOptionLabel(rowField, opt.option_key, {
                    markInactive: true,
                  }),
                }));
          return (
            <InlineEditCell
              kind="select"
              label={label}
              value={value}
              display={display}
              options={[{ value: '', label: '—' }, ...options]}
              onCommit={commit}
            />
          );
        }
        return (
          <InlineEditCell
            kind="text"
            label={label}
            value={value}
            display={display}
            onCommit={commit}
          />
        );
      },
    });
  }

  return columns;
}
