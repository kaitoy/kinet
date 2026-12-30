import { usePowerSyncOrNull } from '@powersync/react';
import type { CommonPowerSyncDatabase } from '@powersync/web';
import { Search } from 'lucide-react';
import { useCallback, useEffect, useMemo, useRef, type RefObject } from 'react';
import { Button } from '@/components/ui/button';
import { ColumnPicker } from '@/components/ui/column-picker';
import {
  DataTable,
  type DataTableFilterValues,
  type DataTableSort,
} from '@/components/ui/data-table';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { RetryAlert } from '@/components/ui/retry-alert';
import { useColumnVisibility } from '@/lib/useColumnVisibility';
import { getStatusOptions } from '@/shared/ticketSchema';
import type {
  Priority,
  TicketRecord,
  TicketType,
  UserGroupRecord,
  UserRecord,
} from '@/shared/types';
import { useOpsTicketSchema } from '../TicketSchemaContext';
import { editVoidsApproval, isEmergencyChange } from '../approvals';
import { updateTicketOptimistic, type UpdateTicketPatch } from '../sync/mutations';
import { queryTicketApprovals, type TicketListFilters } from '../sync/queries';
import {
  hasOpenMenuOverlay,
  hasOpenModalOverlay,
  isEditableKeyboardTarget,
} from '../ticketFieldMeta';
import { buildTicketColumns } from './ticketColumns';
import { useReadOnly } from '../readOnly';

/** Props for {@link TicketList}. */
export interface TicketListProps {
  /** Loaded tickets, in list order. */
  tickets: TicketRecord[];
  /** Number of all matching tickets, loaded or not. Defaults to `tickets.length`. */
  totalCount?: number;
  /** Called when scrolling or j/k navigation comes close to the last loaded ticket. */
  onLoadMore?: () => void;
  /** Message shown below the table when loading tickets failed. */
  error?: string | null;
  /** Loads the tickets again after `error`. */
  onRetry?: () => void;
  /** Currently highlighted ticket ID in the virtualized list. */
  selectedTicketId: string | null;
  /** Called when a ticket row is highlighted via j/k (or clicked when `onOpenTicket` is omitted). */
  onSelectTicket: (ticketId: string) => void;
  /** Called when a ticket is opened via row click or Enter key. Falls back to `onSelectTicket`. */
  onOpenTicket?: (ticketId: string) => void;
  filters: TicketListFilters;
  onFiltersChange: (next: TicketListFilters) => void;
  operators: UserRecord[];
  usersById: Map<string, UserRecord>;
  /** Known user groups; adds a Group column with filter and sort when non-empty. */
  groups?: readonly UserGroupRecord[];
  isLoading?: boolean;
  keyboardNavigationEnabled?: boolean;
  searchInputRef?: RefObject<HTMLInputElement | null>;
  /** Hides the Type column filter (and Type column when scoped to a single type from the sidebar). */
  hideTypeFilter?: boolean;
  /** Optional heading displayed for the currently active queue view. */
  viewTitle?: string;
  /**
   * Optional PowerSync database override (defaults to `usePowerSyncOrNull()`).
   * Inline cell editing is enabled only when a database is available.
   */
  db?: CommonPowerSyncDatabase;
}

function isInteractiveKeyboardControl(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  return Boolean(
    target.closest('button, a, [role="tab"], [role="button"], [role="menuitem"]'),
  );
}

/**
 * Full-width virtualized ticket table backed by local SQLite with interactive
 * column header sort/filter menus, drag column resizing, column visibility
 * picker (including dynamic custom detail fields), j/k/Enter navigation, and
 * inline cell editing that writes optimistically to the local database.
 */
export function TicketList({
  tickets,
  totalCount = tickets.length,
  onLoadMore,
  error,
  onRetry,
  selectedTicketId,
  onSelectTicket,
  onOpenTicket,
  filters,
  onFiltersChange,
  operators,
  usersById,
  groups,
  isLoading = false,
  keyboardNavigationEnabled = true,
  searchInputRef,
  hideTypeFilter = false,
  viewTitle,
  db: dbProp,
}: TicketListProps) {
  const readOnly = useReadOnly();
  const scrollToIndexRef = useRef<((index: number) => void) | null>(null);
  const schema = useOpsTicketSchema();
  const contextDb = usePowerSyncOrNull();
  const db = dbProp ?? contextDb;

  const updateTicket = useMemo(
    () =>
      db
        ? async (ticket: TicketRecord, patch: UpdateTicketPatch) => {
            // The ticket view warns about this before the edit; there is no room for that here.
            if (
              (patch.title !== undefined || patch.details !== undefined) &&
              editVoidsApproval(
                await queryTicketApprovals(db, ticket.id),
                isEmergencyChange({
                  ticket_type: ticket.ticket_type,
                  details: (patch.details ?? ticket.details) as TicketRecord['details'],
                }),
              )
            ) {
              throw new Error(
                'This change would void an approval. Open the ticket to edit it.',
              );
            }
            await updateTicketOptimistic(db, ticket.id, patch, schema);
          }
        : undefined,
    [db, schema],
  );

  const selectedTicketType: TicketType | null =
    filters.ticketType && filters.ticketType !== 'all' ? filters.ticketType : null;

  const activateTicket = useCallback(
    (ticket: TicketRecord) => {
      onSelectTicket(ticket.id);
      if (onOpenTicket) {
        onOpenTicket(ticket.id);
      }
    },
    [onOpenTicket, onSelectTicket],
  );

  const allColumns = useMemo(
    () =>
      buildTicketColumns({
        schema,
        operators,
        usersById,
        groups,
        selectedTicketType,
        hideTypeFilter,
        hideTypeColumn: Boolean(hideTypeFilter && selectedTicketType),
        includeInactiveOptions: false,
        showArchivedColumn: false,
        onActivateTicket: activateTicket,
        onUpdateTicket: readOnly ? undefined : updateTicket,
      }),
    [
      activateTicket,
      groups,
      hideTypeFilter,
      operators,
      schema,
      selectedTicketType,
      updateTicket,
      usersById,
    ],
  );

  const storageKey = `ops-tickets.${selectedTicketType ?? 'all'}`;
  const { visibleColumns, options, selected, setSelected, reset, customized } =
    useColumnVisibility(storageKey, allColumns);

  const tableFilters = useMemo<DataTableFilterValues>(() => {
    const map: DataTableFilterValues = {
      ticket_key: filters.ticketKey ?? '',
      title: filters.title ?? '',
      priority: filters.priority && filters.priority !== 'all' ? filters.priority : '',
      status: filters.status && filters.status !== 'all' ? filters.status : '',
      assignee: filters.assigneeId && filters.assigneeId !== 'all' ? filters.assigneeId : '',
      // A group list (the My Groups view) has no single header value to show.
      assignee_group:
        typeof filters.assigneeGroupId === 'string' && filters.assigneeGroupId !== 'all'
          ? filters.assigneeGroupId
          : '',
      requester: filters.requester ?? '',
    };
    if (!hideTypeFilter) {
      map.ticket_type =
        filters.ticketType && filters.ticketType !== 'all' ? filters.ticketType : '';
    }
    if (filters.customFilters) {
      for (const [key, value] of Object.entries(filters.customFilters)) {
        map[`detail:${key}`] = value;
      }
    }
    return map;
  }, [filters, hideTypeFilter]);

  const handleTableFilterChange = useCallback(
    (filterKey: string, value: string | string[] | undefined) => {
      const scalar = typeof value === 'string' ? value : '';
      switch (filterKey) {
        case 'ticket_key':
          onFiltersChange({ ...filters, ticketKey: scalar || undefined });
          return;
        case 'title':
          onFiltersChange({ ...filters, title: scalar || undefined });
          return;
        case 'requester':
          onFiltersChange({ ...filters, requester: scalar || undefined });
          return;
        case 'ticket_type': {
          const nextType = (scalar || 'all') as TicketType | 'all';
          const validStatuses =
            nextType !== 'all'
              ? getStatusOptions(schema, nextType).map((o) => o.option_key)
              : null;
          const nextStatus =
            validStatuses && filters.status && !validStatuses.includes(filters.status)
              ? 'all'
              : filters.status;
          onFiltersChange({ ...filters, ticketType: nextType, status: nextStatus });
          return;
        }
        case 'status':
          onFiltersChange({ ...filters, status: scalar || 'all' });
          return;
        case 'priority':
          onFiltersChange({ ...filters, priority: (scalar || 'all') as Priority | 'all' });
          return;
        case 'assignee':
          onFiltersChange({ ...filters, assigneeId: scalar || 'all' });
          return;
        case 'assignee_group':
          onFiltersChange({ ...filters, assigneeGroupId: scalar || 'all' });
          return;
        default: {
          if (!filterKey.startsWith('detail:')) {
            return;
          }
          const detailKey = filterKey.slice('detail:'.length);
          const nextCustom = { ...(filters.customFilters ?? {}) };
          const hasValue = Array.isArray(value)
            ? value.length > 0
            : typeof value === 'string' && value.length > 0;
          if (hasValue && value !== undefined) {
            nextCustom[detailKey] = value;
          } else {
            delete nextCustom[detailKey];
          }
          onFiltersChange({
            ...filters,
            customFilters: Object.keys(nextCustom).length > 0 ? nextCustom : undefined,
          });
        }
      }
    },
    [filters, onFiltersChange, schema],
  );

  const handleSortChange = useCallback(
    (nextSort: DataTableSort | null) => {
      onFiltersChange({ ...filters, sort: nextSort });
    },
    [filters, onFiltersChange],
  );

  const hasCustomFilters = Boolean(
    filters.customFilters &&
      Object.values(filters.customFilters).some((v) =>
        Array.isArray(v) ? v.length > 0 : Boolean(v.trim()),
      ),
  );

  const hasActiveFiltersOrSort = Boolean(
    (!hideTypeFilter && filters.ticketType && filters.ticketType !== 'all') ||
      (filters.status && filters.status !== 'all') ||
      (filters.priority && filters.priority !== 'all') ||
      (filters.assigneeId && filters.assigneeId !== 'all') ||
      (filters.assigneeGroupId && filters.assigneeGroupId !== 'all') ||
      filters.watcherId ||
      filters.approverId ||
      filters.search?.trim() ||
      filters.ticketKey?.trim() ||
      filters.title?.trim() ||
      filters.requester?.trim() ||
      hasCustomFilters ||
      filters.sort,
  );

  // Changed filters or sort reload the list from its first rows, so show those.
  const filtersKey = JSON.stringify(filters);
  useEffect(() => {
    scrollToIndexRef.current?.(0);
  }, [filtersKey]);

  useEffect(() => {
    if (!keyboardNavigationEnabled || tickets.length === 0) {
      return;
    }

    function handleKeyDown(event: KeyboardEvent) {
      if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) {
        return;
      }
      if (
        hasOpenModalOverlay() ||
        hasOpenMenuOverlay() ||
        isEditableKeyboardTarget(event.target)
      ) {
        return;
      }

      if (event.key === 'Enter') {
        if (isInteractiveKeyboardControl(event.target)) {
          return;
        }
        const highlighted = selectedTicketId
          ? tickets.find((ticket) => ticket.id === selectedTicketId)
          : undefined;
        if (!highlighted) {
          return;
        }
        event.preventDefault();
        (onOpenTicket ?? onSelectTicket)(highlighted.id);
        return;
      }

      const key = event.key.toLowerCase();
      if (key !== 'j' && key !== 'k') {
        return;
      }

      event.preventDefault();
      const currentIndex = selectedTicketId
        ? tickets.findIndex((ticket) => ticket.id === selectedTicketId)
        : -1;

      const nextIndex =
        key === 'j'
          ? currentIndex < 0
            ? 0
            : Math.min(tickets.length - 1, currentIndex + 1)
          : currentIndex < 0
            ? 0
            : Math.max(0, currentIndex - 1);

      const nextTicket = tickets[nextIndex];
      if (!nextTicket) {
        return;
      }
      onSelectTicket(nextTicket.id);
      scrollToIndexRef.current?.(nextIndex);
    }

    window.addEventListener('keydown', handleKeyDown);
    return () => {
      window.removeEventListener('keydown', handleKeyDown);
    };
  }, [
    keyboardNavigationEnabled,
    onOpenTicket,
    onSelectTicket,
    selectedTicketId,
    tickets,
  ]);

  return (
    <section
      className="flex min-h-0 flex-1 flex-col overflow-hidden bg-card"
      aria-label={viewTitle ? `${viewTitle} tickets` : 'Active tickets'}
    >
      <div className="flex shrink-0 flex-col gap-1.5 border-b border-border px-3 py-2">
        <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
          <div className="flex items-baseline gap-2">
            {viewTitle && (
              <h2 className="text-sm leading-5 font-bold tracking-[-0.01em] text-foreground">
                {viewTitle}
              </h2>
            )}
            <span className="font-mono text-xs font-medium text-muted-foreground tabular-nums">
              {totalCount} {totalCount === 1 ? 'ticket' : 'tickets'}
            </span>
          </div>
          <span className="font-mono text-[0.71875rem] font-medium text-muted-foreground">
            {readOnly
              ? 'j / k navigate · Enter open · / search'
              : 'j / k navigate · Enter open · F2 edit · / search · c new'}
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <div className="relative min-w-[12rem] flex-1">
            <Label htmlFor="ops-ticket-search" className="sr-only">
              Search tickets
            </Label>
            <Search
              className="pointer-events-none absolute start-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground"
              aria-hidden="true"
              focusable="false"
            />
            <Input
              ref={searchInputRef}
              id="ops-ticket-search"
              type="search"
              placeholder="Search key, title, requester..."
              value={filters.search ?? ''}
              onChange={(event) => onFiltersChange({ ...filters, search: event.target.value })}
              className="h-8 ps-7.5 pe-8 text-[0.8125rem] [@media(pointer:coarse)]:h-[var(--control-height)]"
            />
            <kbd
              aria-hidden="true"
              className="pointer-events-none absolute end-2 top-1/2 -translate-y-1/2 rounded border border-border bg-muted px-1 py-px font-mono text-[0.6875rem] font-medium text-muted-foreground"
            >
              /
            </kbd>
          </div>

          {hasActiveFiltersOrSort && (
            <Button
              type="button"
              variant="outline"
              size="compact"
              className="[@media(pointer:coarse)]:h-[var(--control-height)]"
              onClick={() =>
                onFiltersChange(
                  hideTypeFilter && filters.ticketType ? { ticketType: filters.ticketType } : {},
                )
              }
            >
              Clear
            </Button>
          )}

          <ColumnPicker
            options={options}
            value={selected}
            onChange={setSelected}
            onReset={reset}
            customized={customized}
          />
        </div>
      </div>

      <DataTable
        columns={visibleColumns}
        rows={tickets}
        caption={viewTitle ? `${viewTitle} tickets` : 'Active tickets'}
        getRowKey={(ticket) => ticket.id}
        loading={isLoading && tickets.length === 0}
        loadingLabel="Loading tickets"
        emptyMessage={
          error ? 'Tickets are unavailable.' : 'No active tickets match the current filters.'
        }
        sort={filters.sort ?? null}
        onSortChange={handleSortChange}
        filters={tableFilters}
        onFilterChange={handleTableFilterChange}
        selectedRowKey={selectedTicketId}
        onRowClick={activateTicket}
        virtualize={true}
        estimatedRowHeight={40}
        scrollToIndexRef={scrollToIndexRef}
        totalRows={totalCount}
        onEndReached={onLoadMore}
        containerClassName="min-h-0 flex-1 max-[900px]:min-h-64 max-[900px]:max-h-[calc(100dvh-18rem)]"
      />
      {error ? (
        <div className="shrink-0 border-t border-border p-3">
          <RetryAlert message={error} onRetry={onRetry} size="compact" />
        </div>
      ) : null}
    </section>
  );
}
