import {
  PowerSyncDatabase,
  WASQLiteVFS,
  type CommonPowerSyncDatabase,
  type PowerSyncBackendConnector,
} from '@powersync/web';
import { getAuthSession } from '../../shared/api';
import {
  clearOpsOpfsDatabases,
  getAuthSessionIdentityKey,
  getOpsDbFilename,
  recordOpsStorageOwner,
  registerActiveOpsDatabaseCleaner,
} from '../../shared/opsStorage';
import { AppSchema } from './schema';

/** Row ID in local-only `ops_meta` storing the verified owner identity of an opened database. */
export const LAST_OPERATOR_META_ID = 'last_operator_id';

const ANONYMOUS_FALLBACK_DB_FILENAME = 'kinet-ops-anonymous.db';

const opsDatabasesByFilename = new Map<string, PowerSyncDatabase>();
const filenamesByOpsDatabase = new WeakMap<PowerSyncDatabase, string>();
let lifecycleChain: Promise<void> = Promise.resolve();

/**
 * Serializes PowerSync database lifecycle transitions (initialize, disconnect, clear, close)
 * so concurrent mounts/unmounts never race on shared OPFS handles or upload queues.
 */
export function enqueueOpsLifecycle<T>(task: () => Promise<T>): Promise<T> {
  const next = lifecycleChain.then(task, task);
  lifecycleChain = next.then(
    () => undefined,
    () => undefined,
  );
  return next;
}

function canUseOpfsWorkers(): boolean {
  return (
    typeof Worker !== 'undefined' &&
    typeof navigator !== 'undefined' &&
    'locks' in navigator &&
    Boolean(navigator.locks)
  );
}

function resolveDbFilename(sessionKey?: string): string {
  if (sessionKey) {
    return getOpsDbFilename(sessionKey);
  }
  const activeSession = getAuthSession();
  if (activeSession) {
    return getOpsDbFilename(getAuthSessionIdentityKey(activeSession));
  }
  return ANONYMOUS_FALLBACK_DB_FILENAME;
}

/**
 * Returns the per-identity {@link PowerSyncDatabase} backed by OPFS SQLite in browser workers
 * (falling back to SSR no-op mode in headless test environments lacking Web Workers/Locks).
 *
 * Each distinct `sessionKey` receives its own OPFS database file (`kinet-ops-<key>.db`), upload
 * queue, and SharedWorker so tabs signed in to different identities or tenants never share state.
 */
export function getOpsDatabase(sessionKey?: string): PowerSyncDatabase {
  const dbFilename = resolveDbFilename(sessionKey);
  const existing = opsDatabasesByFilename.get(dbFilename);
  if (existing) {
    return existing;
  }

  const created = new PowerSyncDatabase({
    schema: AppSchema,
    database: canUseOpfsWorkers()
      ? {
          dbFilename,
          vfs: WASQLiteVFS.OPFSCoopSyncVFS,
        }
      : {
          dbFilename,
          ssrMode: true,
          disableSSRWarning: true,
        },
  });
  opsDatabasesByFilename.set(dbFilename, created);
  filenamesByOpsDatabase.set(created, dbFilename);
  return created;
}

/**
 * Returns the configured OPFS `dbFilename` associated with a {@link PowerSyncDatabase} instance
 * created by {@link getOpsDatabase}, or `null` if unknown.
 */
export function getOpsDatabaseFilename(db: PowerSyncDatabase): string | null {
  return filenamesByOpsDatabase.get(db) ?? null;
}

/**
 * Disconnects (and optionally clears) a cached {@link PowerSyncDatabase} instance for
 * `dbFilename`, closes its underlying worker/OPFS handles, and evicts it from the cache.
 */
export async function disposeOpsDatabase(
  dbFilename: string,
  options: { clear?: boolean } = {},
): Promise<void> {
  const db = opsDatabasesByFilename.get(dbFilename);
  if (!db) {
    return;
  }

  let failure: unknown = null;
  try {
    if (options.clear) {
      await db.disconnectAndClear();
    } else {
      await db.disconnect();
    }
  } catch (err) {
    failure = err;
  }

  try {
    if (typeof db.close === 'function') {
      await db.close({ disconnect: true });
    }
  } catch (err) {
    if (!failure) {
      failure = err;
    }
  } finally {
    if (opsDatabasesByFilename.get(dbFilename) === db) {
      opsDatabasesByFilename.delete(dbFilename);
    }
  }

  if (failure) {
    throw failure;
  }
}

/**
 * Disconnects, clears, and closes every open in-tab {@link PowerSyncDatabase} instance except
 * `options.preserveFilename`, releasing OPFS handles prior to file deletion.
 */
export async function closeAndClearAllOpsDatabases(options?: {
  preserveFilename?: string | null;
  targetFilenames?: readonly string[];
}): Promise<void> {
  const preserveFilename = options?.preserveFilename ?? null;
  const targetSet = options?.targetFilenames ? new Set(options.targetFilenames) : null;
  const failures: unknown[] = [];

  for (const dbFilename of Array.from(opsDatabasesByFilename.keys())) {
    if (preserveFilename && dbFilename === preserveFilename) {
      continue;
    }
    if (targetSet && !targetSet.has(dbFilename)) {
      continue;
    }
    try {
      await disposeOpsDatabase(dbFilename, { clear: true });
    } catch (err) {
      failures.push(err);
    }
  }

  if (failures.length > 0) {
    throw failures[0];
  }
}

registerActiveOpsDatabaseCleaner(closeAndClearAllOpsDatabases);

/**
 * Verifies and prepares local OPFS SQLite storage for `operatorId`:
 * 1. Cleans up any legacy `kinet-ops.db` and prior/other identity OPFS files while preserving
 *    only `operatorId`'s own database file;
 * 2. Waits for the per-identity database to become ready and verifies `ops_meta` ownership
 *    (clearing the database if a mismatched owner is found);
 * 3. Persists owner metadata in `ops_meta` and `localStorage`, then connects PowerSync.
 *
 * Any cleanup or verification failure is propagated to the caller so the UI can block rendering
 * stale data and surface an actionable error.
 */
export async function ensureOperatorDatabaseSession(
  db: CommonPowerSyncDatabase,
  connector: PowerSyncBackendConnector,
  operatorId: string,
  isCancelled?: () => boolean,
): Promise<void> {
  const dbFilename = getOpsDbFilename(operatorId);

  await clearOpsOpfsDatabases({ preserveFilename: dbFilename });
  if (isCancelled?.()) {
    return;
  }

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

  recordOpsStorageOwner(operatorId, dbFilename);
  await db.connect(connector);
}
