import { observeElementRect, useVirtualizer } from '@tanstack/react-virtual';
import { Loader2, Search } from 'lucide-react';
import { useEffect, useMemo, useRef, useState, type RefObject } from 'react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { cn, fromSelectValue, toSelectValue } from '@/lib/utils';
import {
  PriorityBadge,
  StatusPill,
  TicketTypeBadge,
} from '@/shared/DesignPrimitives';
import {
  getAllStatusOptions,
  getPriorityOptions,
  getStatusOptions,
} from '@/shared/ticketSchema';
import {
  TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type Priority,
  type TicketRecord,
  type TicketType,
  type UserRecord,
} from '@/shared/types';
import { useOpsTicketSchema } from '../TicketSchemaContext';
import type { TicketListFilters } from '../sync/queries';
import {
  formatRelativeTime,
  formatTimestamp,
  hasOpenMenuOverlay,
  hasOpenModalOverlay,
  isEditableKeyboardTarget,
} from '../ticketFieldMeta';

/** Props for {@link TicketList}. */
export interface TicketListProps {
  tickets: TicketRecord[];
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
  isLoading?: boolean;
  keyboardNavigationEnabled?: boolean;
  searchInputRef?: RefObject<HTMLInputElement | null>;
  /** Hides the inline Type dropdown when ticket type is selected from the sidebar. */
  hideTypeFilter?: boolean;
  /** Optional heading displayed for the currently active queue view. */
  viewTitle?: string;
}

const ROW_HEIGHT_WIDE_PX = 40;
const ROW_HEIGHT_NARROW_PX = 56;
const WIDE_CONTAINER_REM = 56;

function getWideContainerThresholdPx(): number {
  if (typeof window === 'undefined' || typeof document === 'undefined') {
    return WIDE_CONTAINER_REM * 16;
  }
  const rootFontSize = Number.parseFloat(
    window.getComputedStyle(document.documentElement).fontSize,
  );
  return WIDE_CONTAINER_REM * (Number.isFinite(rootFontSize) && rootFontSize > 0 ? rootFontSize : 16);
}

function isInteractiveKeyboardControl(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  return Boolean(target.closest('button, a, [role="tab"], [role="button"], [role="menuitem"]'));
}

/**
 * Full-width virtualized list of active tickets backed by local SQLite with
 * inline search/status/priority/assignee filters and j/k/Enter keyboard workflows.
 */
export function TicketList({
  tickets,
  selectedTicketId,
  onSelectTicket,
  onOpenTicket,
  filters,
  onFiltersChange,
  operators,
  usersById,
  isLoading = false,
  keyboardNavigationEnabled = true,
  searchInputRef,
  hideTypeFilter = false,
  viewTitle,
}: TicketListProps) {
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const schema = useOpsTicketSchema();
  const [isWideContainer, setIsWideContainer] = useState(true);
  const isWideContainerRef = useRef(isWideContainer);
  isWideContainerRef.current = isWideContainer;
  const didMountRef = useRef(false);

  const virtualizer = useVirtualizer({
    count: tickets.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => (isWideContainerRef.current ? ROW_HEIGHT_WIDE_PX : ROW_HEIGHT_NARROW_PX),
    measureElement: (element) => {
      const measuredHeight = Math.round(element.getBoundingClientRect().height);
      if (measuredHeight > 0) {
        return measuredHeight;
      }
      return isWideContainerRef.current ? ROW_HEIGHT_WIDE_PX : ROW_HEIGHT_NARROW_PX;
    },
    getItemKey: (index) => tickets[index]?.id ?? index,
    overscan: 10,
    initialRect: { width: 960, height: 640 },
    observeElementRect: (instance, cb) =>
      observeElementRect(instance, (rect) => {
        // jsdom lacks a layout engine so getBoundingClientRect() returns 0x0 even with
        // ResizeObserverStub; preserve initialRect bounds so virtualized rows render in tests.
        const isJsdom =
          typeof navigator !== 'undefined' && /jsdom/i.test(navigator.userAgent);
        const effectiveRect =
          rect.height === 0 &&
          rect.width === 0 &&
          (typeof ResizeObserver === 'undefined' || isJsdom)
            ? { width: 960, height: 640 }
            : rect;
        if (effectiveRect.width > 0) {
          const nextIsWide = effectiveRect.width >= getWideContainerThresholdPx();
          if (nextIsWide !== isWideContainerRef.current) {
            isWideContainerRef.current = nextIsWide;
            setIsWideContainer(nextIsWide);
          }
        }
        cb(effectiveRect);
      }),
  });

  useEffect(() => {
    if (!didMountRef.current) {
      didMountRef.current = true;
      return;
    }
    virtualizer.measure();
    scrollRef.current
      ?.querySelectorAll<HTMLLIElement>('li[data-index]')
      .forEach((element) => virtualizer.measureElement(element));
  }, [isWideContainer, virtualizer]);

  const statusOptions = useMemo(() => {
    if (filters.ticketType && filters.ticketType !== 'all') {
      return getStatusOptions(schema, filters.ticketType);
    }
    return getAllStatusOptions(schema);
  }, [filters.ticketType, schema]);

  const priorityOptions = useMemo(() => getPriorityOptions(schema), [schema]);

  const hasActiveFilters = Boolean(
    (!hideTypeFilter && filters.ticketType && filters.ticketType !== 'all') ||
      (filters.status && filters.status !== 'all') ||
      (filters.priority && filters.priority !== 'all') ||
      (filters.assigneeId && filters.assigneeId !== 'all') ||
      filters.search?.trim(),
  );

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
      virtualizer.scrollToIndex(nextIndex, { align: 'auto' });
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
    virtualizer,
  ]);

  const virtualItems = virtualizer.getVirtualItems();

  return (
    <section
      className="@container/ticket-list flex min-h-0 flex-1 flex-col overflow-hidden bg-card"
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
              {tickets.length} {tickets.length === 1 ? 'ticket' : 'tickets'}
            </span>
          </div>
          <span className="font-mono text-[0.71875rem] font-medium text-muted-foreground">
            j / k navigate · Enter open · / search · c new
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

          {!hideTypeFilter && (
            <div className="min-w-0">
              <Label htmlFor="ops-filter-type" className="sr-only">
                Type
              </Label>
              <Select
                value={toSelectValue(filters.ticketType || 'all')}
                onValueChange={(value) => {
                  const nextType = (fromSelectValue(value) || 'all') as TicketType | 'all';
                  const validStatuses =
                    nextType !== 'all'
                      ? getStatusOptions(schema, nextType).map((o) => o.option_key)
                      : null;
                  const nextStatus =
                    validStatuses && filters.status && !validStatuses.includes(filters.status)
                      ? 'all'
                      : filters.status;
                  onFiltersChange({ ...filters, ticketType: nextType, status: nextStatus });
                }}
              >
                <SelectTrigger
                  id="ops-filter-type"
                  size="compact"
                  className="w-auto min-w-[7.5rem] max-w-[11rem]"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="all">All types</SelectItem>
                  {TICKET_TYPES.map((type) => (
                    <SelectItem key={type} value={type}>
                      {TICKET_TYPE_LABELS[type]}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          )}

          <div className="min-w-0">
            <Label htmlFor="ops-filter-status" className="sr-only">
              Status
            </Label>
            <Select
              value={toSelectValue(filters.status || 'all')}
              onValueChange={(value) =>
                onFiltersChange({ ...filters, status: fromSelectValue(value) || 'all' })
              }
            >
              <SelectTrigger
                id="ops-filter-status"
                size="compact"
                className="w-auto min-w-[7.5rem] max-w-[11rem]"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="all">All statuses</SelectItem>
                {statusOptions.map((status) => (
                  <SelectItem key={status.option_key} value={toSelectValue(status.option_key)}>
                    {status.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>

          <div className="min-w-0">
            <Label htmlFor="ops-filter-priority" className="sr-only">
              Priority
            </Label>
            <Select
              value={toSelectValue(filters.priority || 'all')}
              onValueChange={(value) =>
                onFiltersChange({
                  ...filters,
                  priority: (fromSelectValue(value) || 'all') as Priority | 'all',
                })
              }
            >
              <SelectTrigger
                id="ops-filter-priority"
                size="compact"
                className="w-auto min-w-[7.5rem] max-w-[11rem]"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="all">All priorities</SelectItem>
                {priorityOptions.map((priority) => (
                  <SelectItem key={priority.id} value={toSelectValue(priority.option_key)}>
                    {priority.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>

          <div className="min-w-0">
            <Label htmlFor="ops-filter-assignee" className="sr-only">
              Assignee
            </Label>
            <Select
              value={toSelectValue(filters.assigneeId || 'all')}
              onValueChange={(value) =>
                onFiltersChange({ ...filters, assigneeId: fromSelectValue(value) || 'all' })
              }
            >
              <SelectTrigger
                id="ops-filter-assignee"
                size="compact"
                className="w-auto min-w-[7.5rem] max-w-[11rem]"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="all">Anyone</SelectItem>
                <SelectItem value="unassigned">Unassigned</SelectItem>
                {operators.map((op) => (
                  <SelectItem key={op.id} value={op.id}>
                    {op.display_name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>

          {hasActiveFilters && (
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
        </div>
      </div>

      <div
        ref={scrollRef}
        className="min-h-0 flex-1 overflow-y-auto overscroll-contain [scrollbar-gutter:stable] max-[900px]:min-h-64 max-[900px]:max-h-[calc(100dvh-18rem)]"
      >
        {isLoading && tickets.length === 0 ? (
          <div
            role="status"
            aria-label="Loading tickets"
            className="flex flex-col items-center justify-center gap-2.5 p-8 text-center text-muted-foreground"
          >
            <Loader2
              className="size-4 text-primary motion-safe:animate-spin"
              aria-hidden="true"
              focusable="false"
            />
            <p className="text-sm">Loading local synced tickets...</p>
          </div>
        ) : tickets.length === 0 ? (
          <div className="grid place-content-center justify-items-center gap-2.5 p-8 text-center text-muted-foreground">
            <p className="text-sm">No active tickets match the current filters.</p>
          </div>
        ) : (
          <ul
            className="relative w-full"
            style={{ blockSize: `${virtualizer.getTotalSize()}px` }}
          >
            {virtualItems.map((virtualRow) => {
              const ticket = tickets[virtualRow.index];
              if (!ticket) {
                return null;
              }
              const isSelected = ticket.id === selectedTicketId;
              const assigneeName = ticket.assignee_id
                ? (usersById.get(ticket.assignee_id)?.display_name ?? 'Assigned')
                : 'Unassigned';

              return (
                <li
                  key={ticket.id}
                  ref={virtualizer.measureElement}
                  data-index={virtualRow.index}
                  className="absolute inset-x-0 top-0"
                  style={{
                    transform: `translateY(${virtualRow.start}px)`,
                  }}
                >
                  <button
                    type="button"
                    aria-pressed={isSelected}
                    onClick={() => {
                      onSelectTicket(ticket.id);
                      if (onOpenTicket) {
                        onOpenTicket(ticket.id);
                      }
                    }}
                    className={cn(
                      'grid w-full min-h-[3.5rem] cursor-pointer grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-2 gap-y-1 border-0 border-s-[3px] border-b border-b-border px-3 py-1.5 text-start focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-inset focus-visible:ring-ring forced-colors:focus-visible:outline forced-colors:focus-visible:outline-2 forced-colors:focus-visible:-outline-offset-2 [@media(pointer:coarse)]:min-h-11 @min-[56rem]/ticket-list:min-h-10 @min-[56rem]/ticket-list:grid-cols-[minmax(5rem,auto)_auto_minmax(0,1fr)_auto_auto] @min-[56rem]/ticket-list:gap-x-2.5 @min-[56rem]/ticket-list:gap-y-0 @min-[56rem]/ticket-list:py-1',
                      isSelected
                        ? 'border-s-primary bg-accent/50 forced-colors:border-s-[Highlight]'
                        : 'border-s-transparent bg-card hover:bg-muted/70',
                    )}
                  >
                    <span className="col-start-1 row-start-1 shrink-0 font-mono text-xs leading-4 font-semibold whitespace-nowrap text-primary tabular-nums">
                      {ticket.ticket_key}
                    </span>
                    <span
                      title={ticket.title}
                      className="col-start-2 row-start-1 min-w-0 truncate text-[0.8125rem] leading-[1.35] font-semibold text-foreground @min-[56rem]/ticket-list:col-start-3"
                    >
                      {ticket.title}
                    </span>
                    <time
                      className="col-start-3 row-start-1 shrink-0 font-mono text-xs font-medium whitespace-nowrap text-muted-foreground tabular-nums @min-[56rem]/ticket-list:col-start-5"
                      dateTime={ticket.updated_at}
                      title={formatTimestamp(ticket.updated_at)}
                    >
                      {formatRelativeTime(ticket.updated_at)}
                    </time>
                    <div className="col-span-3 row-start-2 flex flex-wrap items-center justify-between gap-x-2 gap-y-1 @min-[56rem]/ticket-list:contents">
                      <div className="flex min-w-0 flex-wrap items-center gap-1.5 @min-[56rem]/ticket-list:col-start-2 @min-[56rem]/ticket-list:row-start-1 @min-[56rem]/ticket-list:flex-nowrap">
                        <TicketTypeBadge ticketType={ticket.ticket_type} />
                        <PriorityBadge schema={schema} priority={ticket.priority} />
                      </div>
                      <div className="flex min-w-0 items-center justify-end gap-2 text-xs leading-4 text-muted-foreground @min-[56rem]/ticket-list:col-start-4 @min-[56rem]/ticket-list:row-start-1 @min-[56rem]/ticket-list:gap-2.5">
                        <StatusPill
                          schema={schema}
                          ticketType={ticket.ticket_type}
                          status={ticket.status}
                        />
                        <span className="max-w-28 truncate whitespace-nowrap @min-[56rem]/ticket-list:max-w-32">
                          {assigneeName}
                        </span>
                      </div>
                    </div>
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </section>
  );
}
