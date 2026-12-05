import { PowerSyncContext, useStatus } from '@powersync/react';
import {
  PowerSyncDatabase,
  WASQLiteVFS,
  type CommonPowerSyncDatabase,
  type PowerSyncBackendConnector,
} from '@powersync/web';
import { createContext, useCallback, useContext, useEffect, useMemo } from 'react';
import { useAuth } from '../auth/AuthContext';
import { TICKET_KEY_PREFIXES, TICKET_TYPES, TICKET_TYPE_LABELS } from '../shared/types';
import { KinetPowerSyncConnector } from './sync/connector';
import { AppSchema } from './sync/schema';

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

  return (
    <div className="app-shell">
      <a href="#ops-heading" className="skip-link visually-hidden">
        Skip to main content
      </a>
      <header className="app-header">
        <div className="app-header-brand">
          <span>kinet</span>
          <span className="role-badge">{user?.role ?? 'operator'}</span>
          <OpsSyncStatusBadge />
        </div>
        <nav aria-label="Operator workspace" className="app-header-nav">
          <span className="app-user-meta">
            {user?.display_name} ({user?.email})
          </span>
          <button type="button" className="btn btn-secondary" onClick={() => void onSignOut()}>
            Sign Out
          </button>
        </nav>
      </header>
      <main id="ops-main" className="app-main">
        <section className="shell-panel" aria-labelledby="ops-heading">
          <h1 id="ops-heading" tabIndex={-1}>
            Operator Workbench
          </h1>
          <p>
            Authenticated operator workspace shell ready for local-first sync and ticket
            management across all six ITSM ticket classifications.
          </p>
          <ul className="shell-list">
            {TICKET_TYPES.map((type) => (
              <li key={type}>
                <strong>{TICKET_TYPE_LABELS[type]}</strong> ({TICKET_KEY_PREFIXES[type]})
              </li>
            ))}
          </ul>
        </section>
      </main>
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
