import { PowerSyncContext, useStatus } from '@powersync/react';
import { PowerSyncDatabase, WASQLiteVFS } from '@powersync/web';
import { createContext, useCallback, useContext, useEffect, useMemo } from 'react';
import { useAuth } from '../auth/AuthContext';
import { TICKET_KEY_PREFIXES, TICKET_TYPES, TICKET_TYPE_LABELS } from '../shared/types';
import { KinetPowerSyncConnector } from './sync/connector';
import { AppSchema } from './sync/schema';

let opsDatabaseSingleton: PowerSyncDatabase | null = null;
let lastConnectedOperatorId: string | null = null;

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

    async function syncLifecycle() {
      if (user?.role !== 'operator') {
        lastConnectedOperatorId = null;
        await db.disconnectAndClear().catch(() => undefined);
        return;
      }

      if (lastConnectedOperatorId !== null && lastConnectedOperatorId !== user.id) {
        await db.disconnectAndClear().catch(() => undefined);
      }

      if (cancelled) {
        return;
      }

      lastConnectedOperatorId = user.id;
      await db.connect(connector).catch(() => undefined);
    }

    void syncLifecycle();

    return () => {
      cancelled = true;
      void db.disconnect().catch(() => undefined);
    };
  }, [user?.id, user?.role, db, connector]);

  const handleSignOut = useCallback(async () => {
    lastConnectedOperatorId = null;
    await db.disconnectAndClear().catch(() => undefined);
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
