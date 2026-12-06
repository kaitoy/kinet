import { observeElementRect, useVirtualizer } from '@tanstack/react-virtual';
import { useEffect, useMemo, useRef, type RefObject } from 'react';
import {
  PRIORITIES,
  TICKET_STATUSES,
  TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type Priority,
  type TicketRecord,
  type TicketType,
  type UserRecord,
} from '../../shared/types';
import type { TicketListFilters } from '../sync/queries';
import {
  ALL_TICKET_STATUSES,
  formatRelativeTime,
  formatSnakeLabel,
  formatTimestamp,
  isEditableKeyboardTarget,
} from '../ticketFieldMeta';

export interface TicketListProps {
  tickets: TicketRecord[];
  selectedTicketId: string | null;
  onSelectTicket: (ticketId: string) => void;
  filters: TicketListFilters;
  onFiltersChange: (next: TicketListFilters) => void;
  operators: UserRecord[];
  usersById: Map<string, UserRecord>;
  isLoading?: boolean;
  keyboardNavigationEnabled?: boolean;
  searchInputRef?: RefObject<HTMLInputElement | null>;
}

const ROW_HEIGHT_PX = 96;

export function TicketList({
  tickets,
  selectedTicketId,
  onSelectTicket,
  filters,
  onFiltersChange,
  operators,
  usersById,
  isLoading = false,
  keyboardNavigationEnabled = true,
  searchInputRef,
}: TicketListProps) {
  const scrollRef = useRef<HTMLDivElement | null>(null);

  const virtualizer = useVirtualizer({
    count: tickets.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT_PX,
    getItemKey: (index) => tickets[index]?.id ?? index,
    overscan: 8,
    initialRect: { width: 420, height: 640 },
    observeElementRect: (instance, cb) =>
      observeElementRect(instance, (rect) => {
        if (rect.height === 0 && rect.width === 0 && typeof ResizeObserver === 'undefined') {
          cb({ width: 420, height: 640 });
          return;
        }
        cb(rect);
      }),
  });

  const statusOptions = useMemo(() => {
    if (filters.ticketType && filters.ticketType !== 'all') {
      return TICKET_STATUSES[filters.ticketType];
    }
    return ALL_TICKET_STATUSES;
  }, [filters.ticketType]);

  const hasActiveFilters = Boolean(
    (filters.ticketType && filters.ticketType !== 'all') ||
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
      if (isEditableKeyboardTarget(event.target)) {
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
  }, [keyboardNavigationEnabled, onSelectTicket, selectedTicketId, tickets, virtualizer]);

  const virtualItems = virtualizer.getVirtualItems();

  return (
    <section className="ops-list-pane" aria-label="Active tickets">
      <div className="ops-list-controls">
        <div className="ops-search-row">
          <label htmlFor="ops-ticket-search" className="visually-hidden">
            Search tickets
          </label>
          <input
            ref={searchInputRef}
            id="ops-ticket-search"
            type="search"
            className="ops-input"
            placeholder="Search key, title, requester..."
            value={filters.search ?? ''}
            onChange={(event) => onFiltersChange({ ...filters, search: event.target.value })}
          />
          {hasActiveFilters && (
            <button
              type="button"
              className="btn btn-secondary ops-btn-compact"
              onClick={() => onFiltersChange({})}
            >
              Clear
            </button>
          )}
        </div>

        <div className="ops-filter-grid">
          <div className="ops-filter-field">
            <label htmlFor="ops-filter-type" className="ops-filter-label">
              Type
            </label>
            <select
              id="ops-filter-type"
              className="ops-input ops-input-compact"
              value={filters.ticketType ?? 'all'}
              onChange={(event) => {
                const nextType = event.target.value as TicketType | 'all';
                const validStatuses =
                  nextType !== 'all' ? (TICKET_STATUSES[nextType] as readonly string[]) : null;
                const nextStatus =
                  validStatuses && filters.status && !validStatuses.includes(filters.status)
                    ? 'all'
                    : filters.status;
                onFiltersChange({ ...filters, ticketType: nextType, status: nextStatus });
              }}
            >
              <option value="all">All types</option>
              {TICKET_TYPES.map((type) => (
                <option key={type} value={type}>
                  {TICKET_TYPE_LABELS[type]}
                </option>
              ))}
            </select>
          </div>

          <div className="ops-filter-field">
            <label htmlFor="ops-filter-status" className="ops-filter-label">
              Status
            </label>
            <select
              id="ops-filter-status"
              className="ops-input ops-input-compact"
              value={filters.status ?? 'all'}
              onChange={(event) => onFiltersChange({ ...filters, status: event.target.value })}
            >
              <option value="all">All statuses</option>
              {statusOptions.map((status) => (
                <option key={status} value={status}>
                  {formatSnakeLabel(status)}
                </option>
              ))}
            </select>
          </div>

          <div className="ops-filter-field">
            <label htmlFor="ops-filter-priority" className="ops-filter-label">
              Priority
            </label>
            <select
              id="ops-filter-priority"
              className="ops-input ops-input-compact"
              value={filters.priority ?? 'all'}
              onChange={(event) =>
                onFiltersChange({ ...filters, priority: event.target.value as Priority | 'all' })
              }
            >
              <option value="all">All priorities</option>
              {PRIORITIES.map((priority) => (
                <option key={priority} value={priority}>
                  {formatSnakeLabel(priority)}
                </option>
              ))}
            </select>
          </div>

          <div className="ops-filter-field">
            <label htmlFor="ops-filter-assignee" className="ops-filter-label">
              Assignee
            </label>
            <select
              id="ops-filter-assignee"
              className="ops-input ops-input-compact"
              value={filters.assigneeId ?? 'all'}
              onChange={(event) => onFiltersChange({ ...filters, assigneeId: event.target.value })}
            >
              <option value="all">Anyone</option>
              <option value="unassigned">Unassigned</option>
              {operators.map((op) => (
                <option key={op.id} value={op.id}>
                  {op.display_name}
                </option>
              ))}
            </select>
          </div>
        </div>

        <div className="ops-list-summary">
          <span>
            {tickets.length} {tickets.length === 1 ? 'ticket' : 'tickets'}
          </span>
          <span className="ops-shortcut-hint">j / k navigate · / search</span>
        </div>
      </div>

      <div ref={scrollRef} className="ops-virtual-scroll">
        {isLoading && tickets.length === 0 ? (
          <div className="ops-empty-state">
            <progress aria-label="Loading tickets" />
            <p>Loading local synced tickets...</p>
          </div>
        ) : tickets.length === 0 ? (
          <div className="ops-empty-state">
            <p>No active tickets match the current filters.</p>
          </div>
        ) : (
          <ul
            className="ops-virtual-list"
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
                  data-index={virtualRow.index}
                  className="ops-virtual-row"
                  style={{
                    blockSize: `${virtualRow.size}px`,
                    transform: `translateY(${virtualRow.start}px)`,
                  }}
                >
                  <button
                    type="button"
                    className={`ops-ticket-row-btn${isSelected ? ' is-selected' : ''}`}
                    aria-pressed={isSelected}
                    onClick={() => onSelectTicket(ticket.id)}
                  >
                    <div className="ops-row-top">
                      <span className="ops-ticket-key">{ticket.ticket_key}</span>
                      <span className={`ops-badge ops-badge-type ops-type-${ticket.ticket_type}`}>
                        {TICKET_TYPE_LABELS[ticket.ticket_type]}
                      </span>
                      <span className={`ops-badge ops-badge-priority ops-prio-${ticket.priority}`}>
                        {ticket.priority}
                      </span>
                    </div>
                    <div className="ops-row-title">{ticket.title}</div>
                    <div className="ops-row-meta">
                      <span className="ops-status-pill">{formatSnakeLabel(ticket.status)}</span>
                      <span>{assigneeName}</span>
                      <time
                        dateTime={ticket.updated_at}
                        title={formatTimestamp(ticket.updated_at)}
                      >
                        {formatRelativeTime(ticket.updated_at)}
                      </time>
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
