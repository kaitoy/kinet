import { usePowerSyncOrNull } from '@powersync/react';
import type { CommonPowerSyncDatabase } from '@powersync/web';
import { Archive, Plus, SlidersHorizontal, Ticket, Users } from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';
import {
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
  CommandShortcut,
} from '@/components/ui/command';
import {
  TICKET_KEY_PREFIXES,
  TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type TicketRecord,
  type TicketType,
} from '@/shared/types';
import { querySyncedTicketCandidates } from '../sync/queries';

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
  /** Called when a "New <Type>" creation action is selected; omitted when read-only. */
  onCreateTicket?: (ticketType: TicketType) => void;
  /** Called when the "Search Archive" action is selected. */
  onOpenArchive: () => void;
  /** Optional callback to open User Management (provided for `admin` users only). */
  onOpenUsers?: () => void;
  /** Optional callback to open Ticket Fields customization (provided for `admin` users only). */
  onOpenFields?: () => void;
  /** Optional PowerSync database override (primarily for tests). */
  db?: CommonPowerSyncDatabase;
}

interface ActionPaletteItem {
  id: string;
  label: string;
  hint: string;
  icon: 'archive' | 'users' | 'fields' | 'create';
  run: () => void;
}

interface TicketPaletteItem {
  id: string;
  ticket: TicketRecord;
  hint: string;
  run: () => void;
}

function renderActionIcon(icon: ActionPaletteItem['icon']) {
  switch (icon) {
    case 'archive':
      return <Archive className="size-4 shrink-0" aria-hidden="true" focusable="false" />;
    case 'users':
      return <Users className="size-4 shrink-0" aria-hidden="true" focusable="false" />;
    case 'fields':
      return <SlidersHorizontal className="size-4 shrink-0" aria-hidden="true" focusable="false" />;
    case 'create':
      return <Plus className="size-4 shrink-0" aria-hidden="true" focusable="false" />;
  }
}

/**
 * Keyboard-driven command palette (`Ctrl+K` / `Cmd+K`) built on shadcn `CommandDialog`
 * (`shouldFilter={false}` with 0ms local SQLite `querySyncedTicketCandidates` lookup) for
 * jumping to tickets, creating new tickets, opening Archive Search, and admin tools.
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
  const [query, setQuery] = useState('');
  const [queriedTickets, setQueriedTickets] = useState<TicketRecord[] | null>(null);

  useEffect(() => {
    function handleGlobalShortcut(event: KeyboardEvent) {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault();
        onOpenChange(!open);
      }
    }

    window.addEventListener('keydown', handleGlobalShortcut);
    return () => {
      window.removeEventListener('keydown', handleGlobalShortcut);
    };
  }, [open, onOpenChange]);

  useEffect(() => {
    if (open) {
      setQuery('');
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

  const { matchingTickets, matchingActions } = useMemo(() => {
    const trimmed = query.trim().toLowerCase();
    const actionItems: ActionPaletteItem[] = [
      {
        id: 'action-archive',
        label: 'Search Archive (all historical tickets)',
        hint: 'Archive',
        icon: 'archive',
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
              icon: 'users' as const,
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
              icon: 'fields' as const,
              run: () => {
                onOpenChange(false);
                onOpenFields();
              },
            },
          ]
        : []),
      ...(onCreateTicket ? TICKET_TYPES : []).map((type) => ({
        id: `action-create-${type}`,
        label: `New ${TICKET_TYPE_LABELS[type]} (${TICKET_KEY_PREFIXES[type]})`,
        hint: 'Create',
        icon: 'create' as const,
        run: () => {
          onOpenChange(false);
          onCreateTicket?.(type);
        },
      })),
    ];

    const filteredActions = trimmed
      ? actionItems.filter(
          (item) =>
            item.label.toLowerCase().includes(trimmed) ||
            item.hint.toLowerCase().includes(trimmed),
        )
      : actionItems;

    const candidateSource = queriedTickets ?? tickets;
    const ticketItems: TicketPaletteItem[] = [];
    for (const ticket of candidateSource) {
      if (
        queriedTickets !== null ||
        !trimmed ||
        ticket.ticket_key.toLowerCase().includes(trimmed) ||
        ticket.title.toLowerCase().includes(trimmed)
      ) {
        ticketItems.push({
          id: `ticket-${ticket.id}`,
          ticket,
          hint: `${TICKET_TYPE_LABELS[ticket.ticket_type]} · ${ticket.status}`,
          run: () => {
            onOpenChange(false);
            onSelectTicket(ticket.id);
          },
        });
      }
      if (ticketItems.length >= 15) {
        break;
      }
    }

    return { matchingTickets: ticketItems, matchingActions: filteredActions };
  }, [
    queriedTickets,
    tickets,
    query,
    onOpenChange,
    onOpenArchive,
    onOpenUsers,
    onOpenFields,
    onCreateTicket,
    onSelectTicket,
  ]);

  return (
    <CommandDialog
      open={open}
      onOpenChange={onOpenChange}
      shouldFilter={false}
      title="Command Palette"
      description="Jump to ticket key or title or run a workbench action."
      className="sm:max-w-[36rem]"
      commandProps={{ label: 'Filter tickets and actions' }}
    >
      <CommandInput
        aria-label="Filter tickets and actions"
        placeholder="Jump to ticket key/title or run a command..."
        value={query}
        onValueChange={setQuery}
      />
      <CommandList className="max-h-[22rem]">
        <CommandEmpty>No matching tickets or commands.</CommandEmpty>
        {matchingTickets.length > 0 && (
          <CommandGroup heading="Tickets">
            {matchingTickets.map((item) => (
              <CommandItem key={item.id} value={item.id} onSelect={item.run}>
                <Ticket className="size-4 shrink-0" aria-hidden="true" focusable="false" />
                <span className="font-mono text-[0.8125rem] font-semibold text-primary tabular-nums">
                  {item.ticket.ticket_key}
                </span>
                <span className="text-muted-foreground">{' — '}</span>
                <span className="min-w-0 truncate">{item.ticket.title}</span>
                <CommandShortcut>{item.hint}</CommandShortcut>
              </CommandItem>
            ))}
          </CommandGroup>
        )}
        {matchingTickets.length > 0 && matchingActions.length > 0 && (
          <CommandSeparator alwaysRender />
        )}
        {matchingActions.length > 0 && (
          <CommandGroup heading="Actions">
            {matchingActions.map((item) => (
              <CommandItem key={item.id} value={item.id} onSelect={item.run}>
                {renderActionIcon(item.icon)}
                <span className="min-w-0 truncate">{item.label}</span>
                <CommandShortcut>{item.hint}</CommandShortcut>
              </CommandItem>
            ))}
          </CommandGroup>
        )}
      </CommandList>
    </CommandDialog>
  );
}
