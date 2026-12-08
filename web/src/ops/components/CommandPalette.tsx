import { usePowerSyncOrNull } from '@powersync/react';
import type { CommonPowerSyncDatabase } from '@powersync/web';
import { useEffect, useId, useMemo, useRef, useState } from 'react';
import {
  TICKET_KEY_PREFIXES,
  TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type TicketRecord,
  type TicketType,
} from '../../shared/types';
import { querySyncedTicketCandidates } from '../sync/queries';
import { syncModalDialogOpen } from '../ticketFieldMeta';

/** Props for {@link CommandPalette}. */
export interface CommandPaletteProps {
  /** Whether the command palette dialog is currently open. */
  open: boolean;
  /** Called when the open state should change (e.g. Ctrl+K, Escape, or action selection). */
  onOpenChange: (open: boolean) => void;
  /** Fallback synced tickets when direct SQLite querying is unavailable. */
  tickets?: TicketRecord[];
  /** Called when a ticket row is selected from the palette. */
  onSelectTicket: (ticketId: string) => void;
  /** Called when a "New <Type>" creation action is selected. */
  onCreateTicket: (ticketType: TicketType) => void;
  /** Called when the "Search Archive" action is selected. */
  onOpenArchive: () => void;
  /** Optional callback to open User Management (provided for `admin` users only). */
  onOpenUsers?: () => void;
  /** Optional callback to open Ticket Fields customization (provided for `admin` users only). */
  onOpenFields?: () => void;
  /** Optional PowerSync database override (primarily for tests). */
  db?: CommonPowerSyncDatabase;
}

interface PaletteItem {
  id: string;
  label: string;
  hint: string;
  kind: 'action' | 'ticket';
  run: () => void;
}

/**
 * Keyboard-driven command palette (`Ctrl+K` / `Cmd+K`) for jumping to tickets,
 * creating new tickets, opening Archive Search, and (for admins) User Management.
 */
export function CommandPalette({
  open,
  onOpenChange,
  tickets = [],
  onSelectTicket,
  onCreateTicket,
  onOpenArchive,
  onOpenUsers,
  onOpenFields,
  db: dbProp,
}: CommandPaletteProps) {
  const contextDb = usePowerSyncOrNull();
  const db = dbProp ?? contextDb;
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const [query, setQuery] = useState('');
  const [activeIndex, setActiveIndex] = useState(0);
  const [queriedTickets, setQueriedTickets] = useState<TicketRecord[] | null>(null);
  const headingId = useId();
  const inputId = useId();

  useEffect(() => {
    function handleGlobalShortcut(event: KeyboardEvent) {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault();
        onOpenChange(!open);
      } else if (
        open &&
        event.key === 'Escape' &&
        typeof HTMLDialogElement !== 'undefined' &&
        typeof HTMLDialogElement.prototype.showModal !== 'function'
      ) {
        event.preventDefault();
        onOpenChange(false);
      }
    }

    window.addEventListener('keydown', handleGlobalShortcut);
    return () => {
      window.removeEventListener('keydown', handleGlobalShortcut);
    };
  }, [open, onOpenChange]);

  useEffect(() => {
    syncModalDialogOpen(dialogRef.current, open);
    if (open) {
      setQuery('');
      setActiveIndex(0);
      requestAnimationFrame(() => inputRef.current?.focus());
    }
  }, [open]);

  useEffect(() => {
    if (!open || !db || typeof db.getAll !== 'function') {
      setQueriedTickets(null);
      return;
    }
    let cancelled = false;
    void querySyncedTicketCandidates(db, {
      search: query,
      limit: 50,
    })
      .then((rows) => {
        if (!cancelled) {
          setQueriedTickets(rows);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setQueriedTickets(null);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [db, open, query]);

  // Fallback light-dismiss for browsers lacking <dialog closedby="any">.
  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog || 'closedBy' in HTMLDialogElement.prototype) {
      return;
    }

    let pressedOutside = false;
    const isOutside = (event: PointerEvent) => {
      const rect = dialog.getBoundingClientRect();
      return (
        event.clientX < rect.left ||
        event.clientX > rect.right ||
        event.clientY < rect.top ||
        event.clientY > rect.bottom
      );
    };

    const onPointerDown = (event: PointerEvent) => {
      pressedOutside = isOutside(event);
    };
    const onPointerUp = (event: PointerEvent) => {
      if (pressedOutside && isOutside(event)) {
        onOpenChange(false);
      }
    };

    dialog.addEventListener('pointerdown', onPointerDown);
    dialog.addEventListener('pointerup', onPointerUp);
    return () => {
      dialog.removeEventListener('pointerdown', onPointerDown);
      dialog.removeEventListener('pointerup', onPointerUp);
    };
  }, [onOpenChange]);

  const items = useMemo<PaletteItem[]>(() => {
    const trimmed = query.trim().toLowerCase();
    const actionItems: PaletteItem[] = [
      {
        id: 'action-archive',
        label: 'Search Archive (all historical tickets)',
        hint: 'Archive',
        kind: 'action',
        run: () => {
          onOpenChange(false);
          onOpenArchive();
        },
      },
      ...(onOpenUsers
        ? [
            {
              id: 'action-users',
              label: 'Open User Management',
              hint: 'Admin',
              kind: 'action' as const,
              run: () => {
                onOpenChange(false);
                onOpenUsers();
              },
            },
          ]
        : []),
      ...(onOpenFields
        ? [
            {
              id: 'action-fields',
              label: 'Open Ticket Fields & Options',
              hint: 'Admin',
              kind: 'action' as const,
              run: () => {
                onOpenChange(false);
                onOpenFields();
              },
            },
          ]
        : []),
      ...TICKET_TYPES.map((type) => ({
        id: `action-create-${type}`,
        label: `New ${TICKET_TYPE_LABELS[type]} (${TICKET_KEY_PREFIXES[type]})`,
        hint: 'Create',
        kind: 'action' as const,
        run: () => {
          onOpenChange(false);
          onCreateTicket(type);
        },
      })),
    ];

    const matchingActions = trimmed
      ? actionItems.filter(
          (item) =>
            item.label.toLowerCase().includes(trimmed) ||
            item.hint.toLowerCase().includes(trimmed),
        )
      : actionItems;

    const candidateSource = queriedTickets ?? tickets;
    const matchingTickets: PaletteItem[] = [];
    for (const ticket of candidateSource) {
      if (
        queriedTickets !== null ||
        !trimmed ||
        ticket.ticket_key.toLowerCase().includes(trimmed) ||
        ticket.title.toLowerCase().includes(trimmed)
      ) {
        matchingTickets.push({
          id: `ticket-${ticket.id}`,
          label: `${ticket.ticket_key} — ${ticket.title}`,
          hint: `${TICKET_TYPE_LABELS[ticket.ticket_type]} · ${ticket.status}`,
          kind: 'ticket',
          run: () => {
            onOpenChange(false);
            onSelectTicket(ticket.id);
          },
        });
      }
      if (matchingTickets.length >= 15) {
        break;
      }
    }

    return [...matchingTickets, ...matchingActions];
  }, [
    queriedTickets,
    tickets,
    query,
    onOpenChange,
    onOpenArchive,
    onOpenUsers,
    onCreateTicket,
    onSelectTicket,
  ]);

  useEffect(() => {
    if (activeIndex >= items.length) {
      setActiveIndex(0);
    }
  }, [activeIndex, items.length]);

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby={headingId}
      className="ops-dialog ops-palette-dialog"
      {...({ closedby: 'any' } as Record<string, unknown>)}
      onClose={() => {
        if (open) {
          onOpenChange(false);
        }
      }}
    >
      {open && (
        <div className="ops-palette-content">
          <div className="ops-dialog-header">
            <h1 id={headingId} className="ops-dialog-title">
              Command Palette
            </h1>
            <button
              type="button"
              className="btn btn-secondary ops-btn-compact"
              onClick={() => onOpenChange(false)}
            >
              Close
            </button>
          </div>

          <div className="ops-field">
            <label htmlFor={inputId} className="visually-hidden">
              Filter tickets and actions
            </label>
            <input
              ref={inputRef}
              id={inputId}
              type="search"
              className="ops-input"
              placeholder="Jump to ticket key/title or run a command..."
              autoFocus
              value={query}
              onChange={(event) => {
                setQuery(event.target.value);
                setActiveIndex(0);
              }}
              onKeyDown={(event) => {
                if (event.key === 'ArrowDown') {
                  event.preventDefault();
                  setActiveIndex((prev) => (items.length === 0 ? 0 : (prev + 1) % items.length));
                } else if (event.key === 'ArrowUp') {
                  event.preventDefault();
                  setActiveIndex((prev) =>
                    items.length === 0 ? 0 : (prev - 1 + items.length) % items.length,
                  );
                } else if (event.key === 'Enter' && items[activeIndex]) {
                  event.preventDefault();
                  items[activeIndex].run();
                }
              }}
            />
          </div>

          {items.length === 0 ? (
            <p className="ops-empty-inline">No matching tickets or commands.</p>
          ) : (
            <ul className="ops-palette-list">
              {items.map((item, idx) => (
                <li key={item.id}>
                  <button
                    type="button"
                    className={`ops-palette-item${idx === activeIndex ? ' is-active' : ''}`}
                    onClick={item.run}
                  >
                    <span>{item.label}</span>
                    <span className="ops-palette-hint">{item.hint}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </dialog>
  );
}
