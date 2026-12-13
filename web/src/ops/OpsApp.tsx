import { PowerSyncContext, useStatus } from '@powersync/react';
import {
  PowerSyncDatabase,
  WASQLiteVFS,
  type CommonPowerSyncDatabase,
  type PowerSyncBackendConnector,
} from '@powersync/web';
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { useAuth } from '../auth/AuthContext';
import {
  KineticLogoMark,
  RoleBadge,
  ThemeToggle,
  useDelayedPending,
} from '../shared/DesignPrimitives';
import { getStatusOptions } from '../shared/ticketSchema';
import {
  TICKET_TYPE_LABELS,
  isWorkbenchRole,
  type TicketRecord,
  type TicketType,
} from '../shared/types';
import { TicketSchemaProvider } from './TicketSchemaContext';
import { ArchiveSearchView } from './components/ArchiveSearchView';
import { CommandPalette } from './components/CommandPalette';
import { ConflictToast } from './components/ConflictToast';
import { CreateTicketModal } from './components/CreateTicketModal';
import { FieldCustomizationView } from './components/FieldCustomizationView';
import { TicketDetail } from './components/TicketDetail';
import { TicketList } from './components/TicketList';
import { TicketSidebar, type SidebarTicketView } from './components/TicketSidebar';
import { UserManagementView } from './components/UserManagementView';
import {
  LIST_TAB_ID,
  WorkspaceTabs,
  type TabFocusRequest,
  type WorkspaceTabEntry,
} from './components/WorkspaceTabs';
import { KinetPowerSyncConnector } from './sync/connector';
import {
  useActiveTicketCountsByType,
  useActiveTickets,
  useTicketDetail,
  useTicketSchema,
  useTicketSummariesByIds,
  useUsersDirectory,
  type TicketListFilters,
  type TicketTabSummary,
} from './sync/queries';
import { AppSchema } from './sync/schema';
import { isEditableKeyboardTarget } from './ticketFieldMeta';

export const LAST_OPERATOR_META_ID = 'last_operator_id';

let opsDatabaseSingleton: PowerSyncDatabase | null = null;
let lifecycleChain: Promise<void> = Promise.resolve();

function enqueueLifecycle<T>(task: () => Promise<T>): Promise<T> {
  const next = lifecycleChain.then(task, task);
  lifecycleChain = next.then(
    () => undefined,
    () => undefined,
  );
  return next;
}

/**
 * Ensures OPFS local SQLite state and pending `ps_crud` mutations are cleared whenever
 * the authenticated operator differs from the last persisted operator ID in `ops_meta`
 * (including across full page reloads where sign-out was skipped), then connects PowerSync.
 */
export async function ensureOperatorDatabaseSession(
  db: CommonPowerSyncDatabase,
  connector: PowerSyncBackendConnector,
  operatorId: string,
  isCancelled?: () => boolean,
): Promise<void> {
  await db.waitForReady();
  if (isCancelled?.()) {
    return;
  }

  const stored = await db.getOptional<{ value: string | null }>(
    'SELECT value FROM ops_meta WHERE id = ?',
    [LAST_OPERATOR_META_ID],
  );
  if (isCancelled?.()) {
    return;
  }

  if (stored?.value && stored.value !== operatorId) {
    await db.disconnectAndClear();
    if (isCancelled?.()) {
      return;
    }
    await db.execute('INSERT INTO ops_meta (id, value) VALUES (?, ?)', [
      LAST_OPERATOR_META_ID,
      operatorId,
    ]);
  } else if (!stored) {
    await db.execute('INSERT INTO ops_meta (id, value) VALUES (?, ?)', [
      LAST_OPERATOR_META_ID,
      operatorId,
    ]);
  } else if (stored.value !== operatorId) {
    await db.execute('UPDATE ops_meta SET value = ? WHERE id = ?', [
      operatorId,
      LAST_OPERATOR_META_ID,
    ]);
  }

  if (isCancelled?.()) {
    return;
  }

  await db.connect(connector);
}

function canUseOpfsWorkers(): boolean {
  return (
    typeof Worker !== 'undefined' &&
    typeof navigator !== 'undefined' &&
    'locks' in navigator &&
    Boolean(navigator.locks)
  );
}

/**
 * Returns the singleton operator PowerSyncDatabase backed by OPFS SQLite in browser workers
 * (falling back to SSR no-op adapter in headless test environments lacking Web Workers/Locks).
 */
export function getOpsDatabase(): PowerSyncDatabase {
  if (!opsDatabaseSingleton) {
    opsDatabaseSingleton = new PowerSyncDatabase({
      schema: AppSchema,
      database: canUseOpfsWorkers()
        ? {
            dbFilename: 'kinet-ops.db',
            vfs: WASQLiteVFS.OPFSCoopSyncVFS,
          }
        : {
            dbFilename: 'kinet-ops.db',
            ssrMode: true,
            disableSSRWarning: true,
          },
    });
  }
  return opsDatabaseSingleton;
}

const OpsConnectorContext = createContext<KinetPowerSyncConnector | null>(null);

export function useOpsConnector(): KinetPowerSyncConnector {
  const connector = useContext(OpsConnectorContext);
  if (!connector) {
    throw new Error('useOpsConnector must be used within OpsApp');
  }
  return connector;
}

function OpsSyncStatusBadge() {
  const status = useStatus();
  const isActivelySyncing = Boolean(status.connected && (status.downloading || status.uploading));
  const showSyncing = useDelayedPending(isActivelySyncing, 200);

  const state = status.connected
    ? showSyncing
      ? 'syncing'
      : 'connected'
    : status.connecting
      ? 'connecting'
      : 'offline';

  const glyph =
    state === 'connected'
      ? '●'
      : state === 'syncing'
        ? '↻'
        : state === 'connecting'
          ? '◌'
          : '◇';

  const label =
    state === 'connected'
      ? 'Connected'
      : state === 'syncing'
        ? 'Syncing'
        : state === 'connecting'
          ? 'Connecting'
          : 'Offline Ready';

  return (
    <span
      className={`ops-sync-badge ops-sync-${state}`}
      data-sync-state={state}
      data-sync-connected={String(status.connected)}
    >
      <span className="ops-sync-glyph" aria-hidden="true">
        {glyph}
      </span>
      <span>{label}</span>
    </span>
  );
}

/** Props for {@link OpsWorkspaceShell}. */
export interface OpsWorkspaceShellProps {
  onSignOut: () => Promise<void>;
  connector?: KinetPowerSyncConnector;
}

/**
 * Main Operator Workbench layout featuring the left ITSM ticket-type sidebar
 * and the tabbed main panel hosting the full-width virtualized Ticket List
 * alongside closable Ticket Detail tabs.
 */
export function OpsWorkspaceShell({ onSignOut, connector: connectorProp }: OpsWorkspaceShellProps) {
  const { user } = useAuth();
  const contextConnector = useContext(OpsConnectorContext);
  const connector = connectorProp ?? contextConnector;
  const searchInputRef = useRef<HTMLInputElement | null>(null);

  const [filters, setFilters] = useState<TicketListFilters>({});
  const [highlightedTicketId, setHighlightedTicketId] = useState<string | null>(null);
  const [openTabIds, setOpenTabIds] = useState<string[]>([]);
  const [activeTabId, setActiveTabId] = useState<string>(LIST_TAB_ID);
  const [tabFocusRequest, setTabFocusRequest] = useState<TabFocusRequest | null>(null);
  const [tabSnapshots, setTabSnapshots] = useState<Record<string, TicketTabSummary>>({});
  const [reopenedFallbacks, setReopenedFallbacks] = useState<Record<string, TicketRecord>>({});
  const [pendingSearchFocus, setPendingSearchFocus] = useState(false);
  const [activeView, setActiveView] = useState<'tickets' | 'archive' | 'users' | 'fields'>(
    'tickets',
  );
  const [createModalOpen, setCreateModalOpen] = useState(false);
  const [createInitialType, setCreateInitialType] = useState<TicketType>('incident');
  const [paletteOpen, setPaletteOpen] = useState(false);
  const isAdmin = user?.role === 'admin';

  const { tickets, isLoading: listLoading } = useActiveTickets(filters);
  const { total: totalActiveTickets, countsByType } = useActiveTicketCountsByType();
  const { summariesById } = useTicketSummariesByIds(openTabIds);
  const { users, usersById, operators } = useUsersDirectory();
  const { schema: ticketSchema } = useTicketSchema();

  const activeDetailTicketId = activeTabId === LIST_TAB_ID ? null : activeTabId;
  const detail = useTicketDetail(activeDetailTicketId);

  const selectedSidebarView: SidebarTicketView =
    filters.ticketType && filters.ticketType !== 'all' ? filters.ticketType : 'all';

  const activeQueueLabel =
    selectedSidebarView === 'all' ? 'All Tickets' : TICKET_TYPE_LABELS[selectedSidebarView];

  useEffect(() => {
    const syncedTicket = detail.ticket;
    if (!syncedTicket) {
      return;
    }
    setReopenedFallbacks((prev) => {
      if (!(syncedTicket.id in prev)) {
        return prev;
      }
      const next = { ...prev };
      delete next[syncedTicket.id];
      return next;
    });
  }, [detail.ticket]);

  useEffect(() => {
    if (tickets.length === 0) {
      if (highlightedTicketId !== null) {
        setHighlightedTicketId(null);
      }
      return;
    }
    if (!highlightedTicketId || !tickets.some((ticket) => ticket.id === highlightedTicketId)) {
      setHighlightedTicketId(tickets[0].id);
    }
  }, [highlightedTicketId, tickets]);

  useEffect(() => {
    if (!pendingSearchFocus || activeView !== 'tickets' || activeTabId !== LIST_TAB_ID) {
      return;
    }
    searchInputRef.current?.focus();
    setPendingSearchFocus(false);
  }, [activeTabId, activeView, pendingSearchFocus]);

  const openTicketTab = useCallback(
    (ticketId: string, snapshot?: TicketTabSummary | TicketRecord) => {
      const resolvedSnapshot =
        snapshot ??
        tickets.find((ticket) => ticket.id === ticketId) ??
        (detail.ticket?.id === ticketId ? detail.ticket : undefined);

      if (resolvedSnapshot) {
        setTabSnapshots((prev) => ({
          ...prev,
          [ticketId]: {
            id: resolvedSnapshot.id,
            ticket_key: resolvedSnapshot.ticket_key,
            ticket_type: resolvedSnapshot.ticket_type,
            title: resolvedSnapshot.title,
            status: resolvedSnapshot.status,
            priority: resolvedSnapshot.priority,
          },
        }));
      }

      setActiveView('tickets');
      setHighlightedTicketId(ticketId);
      setOpenTabIds((prev) => (prev.includes(ticketId) ? prev : [...prev, ticketId]));
      setActiveTabId(ticketId);
    },
    [detail.ticket, tickets],
  );

  const closeTicketTab = useCallback(
    (ticketId: string, options?: { focusAdjacent?: boolean }) => {
      const closedIndex = openTabIds.indexOf(ticketId);
      if (closedIndex < 0) {
        return;
      }
      const nextOpenTabIds = openTabIds.filter((id) => id !== ticketId);
      setOpenTabIds(nextOpenTabIds);

      if (activeTabId === ticketId) {
        const nextActiveId =
          nextOpenTabIds[closedIndex] ?? nextOpenTabIds[closedIndex - 1] ?? LIST_TAB_ID;
        setActiveTabId(nextActiveId);
        if (options?.focusAdjacent) {
          setTabFocusRequest((prev) => ({
            tabId: nextActiveId,
            seq: (prev?.seq ?? 0) + 1,
          }));
        }
      }

      setTabSnapshots((prev) => {
        if (!(ticketId in prev)) {
          return prev;
        }
        const next = { ...prev };
        delete next[ticketId];
        return next;
      });
      setReopenedFallbacks((prev) => {
        if (!(ticketId in prev)) {
          return prev;
        }
        const next = { ...prev };
        delete next[ticketId];
        return next;
      });
    },
    [activeTabId, openTabIds],
  );

  const handleSelectSidebarView = useCallback(
    (view: SidebarTicketView) => {
      setFilters((prev) => {
        if (view === 'all') {
          return { ...prev, ticketType: 'all' };
        }
        const validStatuses = getStatusOptions(ticketSchema, view).map((o) => o.option_key);
        const nextStatus =
          prev.status && prev.status !== 'all' && !validStatuses.includes(prev.status)
            ? 'all'
            : prev.status;
        return {
          ...prev,
          ticketType: view,
          status: nextStatus,
        };
      });
      setActiveView('tickets');
      setActiveTabId(LIST_TAB_ID);
    },
    [ticketSchema],
  );

  const defaultCreateType: TicketType =
    selectedSidebarView === 'all' ? 'incident' : selectedSidebarView;

  useEffect(() => {
    function handleWorkspaceShortcut(event: KeyboardEvent) {
      if (createModalOpen || paletteOpen || activeView !== 'tickets') {
        return;
      }
      if (isEditableKeyboardTarget(event.target)) {
        return;
      }

      if (
        event.altKey &&
        !event.ctrlKey &&
        !event.metaKey &&
        !event.shiftKey &&
        event.key.toLowerCase() === 'w'
      ) {
        if (activeTabId !== LIST_TAB_ID) {
          event.preventDefault();
          closeTicketTab(activeTabId, { focusAdjacent: true });
        }
        return;
      }

      if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) {
        return;
      }

      const key = event.key.toLowerCase();
      if (key === 'c') {
        event.preventDefault();
        setCreateInitialType(defaultCreateType);
        setCreateModalOpen(true);
      } else if (event.key === '/') {
        event.preventDefault();
        if (activeTabId !== LIST_TAB_ID) {
          setActiveTabId(LIST_TAB_ID);
          setPendingSearchFocus(true);
        } else {
          searchInputRef.current?.focus();
        }
      }
    }

    window.addEventListener('keydown', handleWorkspaceShortcut);
    return () => {
      window.removeEventListener('keydown', handleWorkspaceShortcut);
    };
  }, [activeTabId, activeView, closeTicketTab, createModalOpen, defaultCreateType, paletteOpen]);

  const openTabEntries = useMemo<WorkspaceTabEntry[]>(() => {
    return openTabIds.map((id) => {
      const liveSummary = summariesById.get(id);
      if (liveSummary) {
        return {
          id,
          ticket_key: liveSummary.ticket_key,
          title: liveSummary.title,
          ticket_type: liveSummary.ticket_type,
        };
      }
      if (detail.ticket && detail.ticket.id === id) {
        return {
          id,
          ticket_key: detail.ticket.ticket_key,
          title: detail.ticket.title,
          ticket_type: detail.ticket.ticket_type,
        };
      }
      const fallback = reopenedFallbacks[id] ?? tabSnapshots[id];
      if (fallback) {
        return {
          id,
          ticket_key: fallback.ticket_key,
          title: fallback.title,
          ticket_type: fallback.ticket_type,
        };
      }
      return {
        id,
        ticket_key: '...',
        title: 'Loading ticket...',
      };
    });
  }, [detail.ticket, openTabIds, reopenedFallbacks, summariesById, tabSnapshots]);

  const activeTicket =
    detail.ticket ??
    (activeDetailTicketId ? (reopenedFallbacks[activeDetailTicketId] ?? null) : null);

  return (
    <TicketSchemaProvider schema={ticketSchema}>
      <div className="app-shell" data-workspace="ops">
      <a href="#ops-main" className="skip-link visually-hidden">
        Skip to main content
      </a>

      <header className="app-header">
        <div className="app-header-brand">
          <KineticLogoMark size={22} />
          <h1 id="ops-heading" className="ops-brand-heading">
            Operator Workbench
          </h1>
          <RoleBadge role={user?.role ?? 'operator'} variant="header" />
          <OpsSyncStatusBadge />
        </div>

        <nav aria-label="Operator workspace" className="app-header-nav">
          <button
            type="button"
            className="btn btn-primary ops-btn-compact"
            onClick={() => {
              setCreateInitialType(defaultCreateType);
              setCreateModalOpen(true);
            }}
          >
            New Ticket
          </button>

          <button
            type="button"
            className="btn btn-secondary ops-btn-compact"
            onClick={() => setPaletteOpen(true)}
          >
            Commands (Ctrl+K)
          </button>

          <span className="app-user-meta">
            {user?.display_name} ({user?.email})
          </span>

          <ThemeToggle className="ops-btn-compact" />

          <button
            type="button"
            className="btn btn-secondary ops-btn-compact"
            onClick={() => void onSignOut()}
          >
            Sign Out
          </button>
        </nav>
      </header>

      <main id="ops-main" tabIndex={-1} className="ops-main">
        <div className="ops-workbench-layout">
          <TicketSidebar
            selectedView={selectedSidebarView}
            archiveOpen={activeView === 'archive'}
            usersOpen={activeView === 'users'}
            fieldsOpen={activeView === 'fields'}
            showUsersNav={isAdmin}
            totalCount={totalActiveTickets}
            countsByType={countsByType}
            onSelectView={handleSelectSidebarView}
            onOpenArchive={() => setActiveView('archive')}
            onOpenUsers={isAdmin ? () => setActiveView('users') : undefined}
            onOpenFields={isAdmin ? () => setActiveView('fields') : undefined}
          />

          <div className="ops-workbench-main">
            {activeView === 'archive' ? (
              <ArchiveSearchView
                operators={operators}
                usersById={usersById}
                currentUserId={user?.id ?? ''}
                onBackToActive={() => setActiveView('tickets')}
                onTicketReopened={(reopenedTicket) => {
                  setReopenedFallbacks((prev) => ({
                    ...prev,
                    [reopenedTicket.id]: reopenedTicket,
                  }));
                  openTicketTab(reopenedTicket.id, reopenedTicket);
                }}
              />
            ) : activeView === 'users' && isAdmin ? (
              <UserManagementView
                currentUserId={user?.id ?? ''}
                onBackToActive={() => setActiveView('tickets')}
                onSelfSessionRevoked={() => void onSignOut()}
              />
            ) : activeView === 'fields' && isAdmin ? (
              <FieldCustomizationView onBackToActive={() => setActiveView('tickets')} />
            ) : (
              <WorkspaceTabs
                activeTabId={activeTabId}
                openTabs={openTabEntries}
                onSelectTab={(tabId) => setActiveTabId(tabId)}
                onCloseTab={closeTicketTab}
                focusRequest={tabFocusRequest}
                listPanel={
                  <TicketList
                    tickets={tickets}
                    selectedTicketId={highlightedTicketId}
                    onSelectTicket={(id) => setHighlightedTicketId(id)}
                    onOpenTicket={(id) => openTicketTab(id)}
                    filters={filters}
                    onFiltersChange={setFilters}
                    operators={operators}
                    usersById={usersById}
                    isLoading={listLoading}
                    keyboardNavigationEnabled={
                      activeView === 'tickets' &&
                      activeTabId === LIST_TAB_ID &&
                      !createModalOpen &&
                      !paletteOpen
                    }
                    searchInputRef={searchInputRef}
                    hideTypeFilter={true}
                    viewTitle={activeQueueLabel}
                  />
                }
                detailPanel={
                  <TicketDetail
                    ticket={activeTicket}
                    comments={detail.comments}
                    links={detail.links}
                    currentUserId={user?.id ?? ''}
                    operators={operators}
                    usersById={usersById}
                    isLoading={detail.isLoading}
                    onSelectTicket={(id) => openTicketTab(id)}
                  />
                }
              />
            )}
          </div>
        </div>
      </main>

      <CreateTicketModal
        open={createModalOpen}
        onClose={() => setCreateModalOpen(false)}
        initialTicketType={createInitialType}
        users={users}
        operators={operators}
        currentUserId={user?.id ?? ''}
        onCreated={(newId) => {
          openTicketTab(newId);
        }}
      />

      <CommandPalette
        open={paletteOpen}
        onOpenChange={(nextOpen) => {
          if (nextOpen) {
            setCreateModalOpen(false);
          }
          setPaletteOpen(nextOpen);
        }}
        onSelectTicket={(id) => {
          openTicketTab(id);
        }}
        onCreateTicket={(ticketType) => {
          setCreateInitialType(ticketType);
          setCreateModalOpen(true);
        }}
        onOpenArchive={() => setActiveView('archive')}
        onOpenUsers={isAdmin ? () => setActiveView('users') : undefined}
        onOpenFields={isAdmin ? () => setActiveView('fields') : undefined}
      />

      <ConflictToast connector={connector ?? undefined} suppressed={createModalOpen || paletteOpen} />
      </div>
    </TicketSchemaProvider>
  );
}

/**
 * Operator Workbench root component managing PowerSync local database lifecycle
 * for workbench-authorized (`admin` and `operator`) sessions.
 */
export default function OpsApp() {
  const { user, logout, ensureFreshToken } = useAuth();
  const db = useMemo(() => getOpsDatabase(), []);
  const connector = useMemo(
    () => new KinetPowerSyncConnector({ ensureFreshToken }),
    [ensureFreshToken],
  );

  useEffect(() => {
    document.title = 'Operator Workbench | kinet';
  }, []);

  useEffect(() => {
    let cancelled = false;

    if (!user || !isWorkbenchRole(user.role)) {
      void enqueueLifecycle(() => db.disconnectAndClear().catch(() => undefined));
      return () => {
        cancelled = true;
      };
    }

    void enqueueLifecycle(() =>
      ensureOperatorDatabaseSession(db, connector, user.id, () => cancelled).catch(
        () => undefined,
      ),
    );

    return () => {
      cancelled = true;
      void enqueueLifecycle(() => db.disconnect().catch(() => undefined));
    };
  }, [user?.id, user?.role, db, connector]);

  const handleSignOut = useCallback(async () => {
    await enqueueLifecycle(() => db.disconnectAndClear().catch(() => undefined));
    await logout().catch(() => undefined);
  }, [db, logout]);

  return (
    <PowerSyncContext.Provider value={db}>
      <OpsConnectorContext.Provider value={connector}>
        <OpsWorkspaceShell onSignOut={handleSignOut} />
      </OpsConnectorContext.Provider>
    </PowerSyncContext.Provider>
  );
}
