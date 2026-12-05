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
import type { TicketRecord, TicketType } from '../shared/types';
import { ArchiveSearchView } from './components/ArchiveSearchView';
import { CommandPalette } from './components/CommandPalette';
import { ConflictToast } from './components/ConflictToast';
import { CreateTicketModal } from './components/CreateTicketModal';
import { TicketDetail } from './components/TicketDetail';
import { TicketList } from './components/TicketList';
import { KinetPowerSyncConnector } from './sync/connector';
import {
  useActiveTickets,
  useTicketDetail,
  useUsersDirectory,
  type TicketListFilters,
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
  const label = status.connected
    ? status.downloading || status.uploading
      ? 'Syncing'
      : 'Connected'
    : status.connecting
      ? 'Connecting'
      : 'Offline Ready';
  return (
    <span className="role-badge" data-sync-connected={String(status.connected)}>
      {label}
    </span>
  );
}

function OpsWorkspaceShell({ onSignOut }: { onSignOut: () => Promise<void> }) {
  const { user } = useAuth();
  const connector = useOpsConnector();
  const searchInputRef = useRef<HTMLInputElement | null>(null);

  const [filters, setFilters] = useState<TicketListFilters>({});
  const [selectedTicketId, setSelectedTicketId] = useState<string | null>(null);
  const [reopenedFallback, setReopenedFallback] = useState<TicketRecord | null>(null);
  const [archiveOpen, setArchiveOpen] = useState(false);
  const [createModalOpen, setCreateModalOpen] = useState(false);
  const [createInitialType, setCreateInitialType] = useState<TicketType>('incident');
  const [paletteOpen, setPaletteOpen] = useState(false);

  const { tickets, isLoading: listLoading } = useActiveTickets(filters);
  const { users, usersById, operators } = useUsersDirectory();
  const detail = useTicketDetail(selectedTicketId);

  useEffect(() => {
    if (detail.ticket && reopenedFallback && detail.ticket.id === reopenedFallback.id) {
      setReopenedFallback(null);
    }
  }, [detail.ticket, reopenedFallback]);

  useEffect(() => {
    if (!selectedTicketId && tickets.length > 0) {
      setSelectedTicketId(tickets[0].id);
    }
  }, [selectedTicketId, tickets]);

  useEffect(() => {
    function handleWorkspaceShortcut(event: KeyboardEvent) {
      if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) {
        return;
      }
      if (createModalOpen || paletteOpen || archiveOpen) {
        return;
      }
      if (isEditableKeyboardTarget(event.target)) {
        return;
      }

      const key = event.key.toLowerCase();
      if (key === 'c') {
        event.preventDefault();
        setCreateInitialType('incident');
        setCreateModalOpen(true);
      } else if (event.key === '/') {
        event.preventDefault();
        searchInputRef.current?.focus();
      }
    }

    window.addEventListener('keydown', handleWorkspaceShortcut);
    return () => {
      window.removeEventListener('keydown', handleWorkspaceShortcut);
    };
  }, [archiveOpen, createModalOpen, paletteOpen]);

  const activeTicket =
    detail.ticket ??
    (reopenedFallback && reopenedFallback.id === selectedTicketId ? reopenedFallback : null);

  return (
    <div className="app-shell">
      <a href="#ops-heading" className="skip-link visually-hidden">
        Skip to main content
      </a>

      <header className="app-header">
        <div className="app-header-brand">
          <h1 id="ops-heading" className="ops-brand-heading" tabIndex={-1}>
            Operator Workbench
          </h1>
          <span className="role-badge">{user?.role ?? 'operator'}</span>
          <OpsSyncStatusBadge />
        </div>

        <nav aria-label="Operator workspace" className="app-header-nav">
          <button
            type="button"
            className="btn btn-primary ops-btn-compact"
            onClick={() => {
              setCreateInitialType('incident');
              setCreateModalOpen(true);
            }}
          >
            New Ticket
          </button>

          <button
            type="button"
            className="btn btn-secondary ops-btn-compact"
            aria-pressed={archiveOpen}
            onClick={() => setArchiveOpen((prev) => !prev)}
          >
            {archiveOpen ? 'Active Queue' : 'Archive Search'}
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

          <button
            type="button"
            className="btn btn-secondary ops-btn-compact"
            onClick={() => void onSignOut()}
          >
            Sign Out
          </button>
        </nav>
      </header>

      <main id="ops-main" className="ops-main">
        {archiveOpen ? (
          <ArchiveSearchView
            operators={operators}
            usersById={usersById}
            currentUserId={user?.id ?? ''}
            onBackToActive={() => setArchiveOpen(false)}
            onTicketReopened={(reopenedTicket) => {
              setReopenedFallback(reopenedTicket);
              setSelectedTicketId(reopenedTicket.id);
              setArchiveOpen(false);
            }}
          />
        ) : (
          <div className="ops-split-pane">
            <TicketList
              tickets={tickets}
              selectedTicketId={selectedTicketId}
              onSelectTicket={(id) => setSelectedTicketId(id)}
              filters={filters}
              onFiltersChange={setFilters}
              operators={operators}
              usersById={usersById}
              isLoading={listLoading}
              keyboardNavigationEnabled={!createModalOpen && !paletteOpen}
              searchInputRef={searchInputRef}
            />

            <TicketDetail
              ticket={activeTicket}
              comments={detail.comments}
              links={detail.links}
              currentUserId={user?.id ?? ''}
              operators={operators}
              usersById={usersById}
              activeTickets={tickets}
              isLoading={detail.isLoading}
              onSelectTicket={(id) => setSelectedTicketId(id)}
            />
          </div>
        )}
      </main>

      <CreateTicketModal
        open={createModalOpen}
        onClose={() => setCreateModalOpen(false)}
        initialTicketType={createInitialType}
        users={users}
        operators={operators}
        currentUserId={user?.id ?? ''}
        onCreated={(newId) => {
          setArchiveOpen(false);
          setSelectedTicketId(newId);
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
        tickets={tickets}
        onSelectTicket={(id) => {
          setArchiveOpen(false);
          setSelectedTicketId(id);
        }}
        onCreateTicket={(ticketType) => {
          setCreateInitialType(ticketType);
          setCreateModalOpen(true);
        }}
        onOpenArchive={() => setArchiveOpen(true)}
      />

      <ConflictToast connector={connector} suppressed={createModalOpen || paletteOpen} />
    </div>
  );
}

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

    if (user?.role !== 'operator') {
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
