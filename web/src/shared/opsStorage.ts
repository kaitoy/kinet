import {
  canOpenWorkbench,
  type AuthSessionResponse,
  type CurrentUser,
  type ImpersonatorSummary,
  type TenantSummary,
} from './types';

/** Legacy single-file local workbench database name cleaned up during migration and sign-out. */
export const LEGACY_OPS_DB_FILENAME = 'kinet-ops.db';

/** Filename prefix shared by all operator workbench OPFS SQLite databases and their sidecars. */
export const OPS_DB_FILENAME_PREFIX = 'kinet-ops';

/** `localStorage` key recording the last workbench session identity that populated local storage. */
export const OPS_STORAGE_OWNER_KEY = 'kinet.opsOwner';

/** `localStorage` key tracking local workbench database filenames created in this browser profile. */
export const OPS_STORAGE_FILES_KEY = 'kinet.opsDbFiles';

const UUID_PATTERN = /[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}/gi;
const SIDECAR_SUFFIXES = ['', '-wal', '-shm', '-journal'] as const;
const HELD_HANDLE_ERROR_NAMES = new Set(['NoModificationAllowedError', 'InvalidStateError']);
const DEFAULT_HELD_RETRY_DELAYS_MS = [25, 50, 100] as const;

/** Options accepted by {@link clearOpsOpfsDatabases} and active database cleaners. */
export interface ClearOpsOpfsOptions {
  /**
   * Optional base filename (for example `kinet-ops-<id>.db`) whose file and SQLite sidecars
   * must be preserved while all other workbench databases are removed.
   */
  preserveFilename?: string | null;
  /**
   * Optional explicit list of base filenames (for example a single retiring tab's database) to
   * remove instead of scanning and clearing every `kinet-ops-*` database in OPFS.
   */
  targetFilenames?: readonly string[];
  /** Optional override for retry delays (ms) when an OPFS handle is temporarily held. */
  heldRetryDelaysMs?: readonly number[];
}

/** Callback registered by the lazy workbench chunk to release and clear open database handles. */
export type ActiveOpsDatabaseCleaner = (options?: {
  preserveFilename?: string | null;
  targetFilenames?: readonly string[];
}) => Promise<void>;

interface OpfsDirectoryLike {
  entries?: () => AsyncIterableIterator<[string, unknown]>;
  keys?: () => AsyncIterableIterator<string>;
  removeEntry: (name: string, options?: { recursive?: boolean }) => Promise<void>;
}

const activeDatabaseCleaners = new Set<ActiveOpsDatabaseCleaner>();

/**
 * Registers a callback that closes and clears any live in-tab workbench databases before
 * {@link clearOpsOpfsDatabases} deletes their OPFS files. Returns an unregister function.
 */
export function registerActiveOpsDatabaseCleaner(cleaner: ActiveOpsDatabaseCleaner): () => void {
  activeDatabaseCleaners.add(cleaner);
  return () => {
    activeDatabaseCleaners.delete(cleaner);
  };
}

/**
 * Computes a canonical identity key distinguishing users, tenants, and impersonation contexts
 * for local database isolation and cross-tab session checks.
 */
export function getSessionIdentityKey(
  user: Pick<CurrentUser, 'id' | 'role'>,
  tenant?: Pick<TenantSummary, 'id'> | null,
  impersonatedBy?: Pick<ImpersonatorSummary, 'id'> | null,
): string {
  const parts = [user.id];
  if (tenant?.id) {
    parts.push(`t=${tenant.id}`);
  } else if (user.role === 'super_admin') {
    parts.push('t=none');
  }
  if (impersonatedBy?.id) {
    parts.push(`imp=${impersonatedBy.id}`);
  }
  return parts.join(':');
}

/**
 * Computes the canonical identity key for an {@link AuthSessionResponse}.
 */
export function getAuthSessionIdentityKey(
  session: Pick<AuthSessionResponse, 'user' | 'tenant' | 'impersonated_by'>,
): string {
  return getSessionIdentityKey(session.user, session.tenant ?? null, session.impersonated_by ?? null);
}

/**
 * Returns the OPFS database filename to preserve for `session` when it can open the Operator
 * Workbench, or `null` when the session belongs outside the workbench (so all local workbench
 * databases should be cleared).
 */
export function getPreservedOpsFilenameForSession(
  session: Pick<AuthSessionResponse, 'user' | 'tenant' | 'impersonated_by'> | null,
): string | null {
  if (!session || !canOpenWorkbench(session.user.role, session.tenant ?? null)) {
    return null;
  }
  return getOpsDbFilename(getAuthSessionIdentityKey(session));
}

/**
 * Injectively encodes a session identity key into a safe OPFS filename segment containing only
 * `[a-zA-Z0-9_-]`, preventing collisions and path traversal characters.
 */
export function sanitizeSessionKeyForFilename(sessionKey: string): string {
  let encoded = '';
  for (const ch of sessionKey) {
    if (/^[a-zA-Z0-9-]$/.test(ch)) {
      encoded += ch;
    } else {
      encoded += `_${ch.codePointAt(0)!.toString(16)}_`;
    }
  }
  return encoded;
}

/**
 * Derives a per-identity OPFS SQLite filename (`kinet-ops-<sanitizedKey>.db`) from `sessionKey`.
 *
 * UUIDs are written in base 36, because PowerSync rejects filenames over 112 characters and an
 * impersonation key holds three UUIDs.
 */
export function getOpsDbFilename(sessionKey: string): string {
  if (!sessionKey || sessionKey.trim().length === 0) {
    throw new Error('Cannot derive local workspace database filename from an empty session key.');
  }
  const compactKey = sessionKey.replace(UUID_PATTERN, (uuid) =>
    BigInt(`0x${uuid.replaceAll('-', '')}`).toString(36),
  );
  return `${OPS_DB_FILENAME_PREFIX}-${sanitizeSessionKeyForFilename(compactKey)}.db`;
}

/**
 * Returns `true` when an OPFS root entry name belongs to kinet's operator workbench database
 * (either a per-identity file, the legacy `kinet-ops.db`, or one of their SQLite sidecars).
 */
export function isOpsDbEntryName(name: string): boolean {
  return (
    name === LEGACY_OPS_DB_FILENAME ||
    name.startsWith(`${LEGACY_OPS_DB_FILENAME}-`) ||
    name.startsWith(`${OPS_DB_FILENAME_PREFIX}-`)
  );
}

function isPreservedEntryName(entryName: string, preserveFilename: string | null): boolean {
  if (!preserveFilename) {
    return false;
  }
  return entryName === preserveFilename || entryName.startsWith(`${preserveFilename}-`);
}

function getBaseFilename(entryName: string): string {
  for (const suffix of SIDECAR_SUFFIXES) {
    if (suffix && entryName.endsWith(suffix)) {
      return entryName.slice(0, -suffix.length);
    }
  }
  return entryName;
}

function getStorage(): Storage | null {
  try {
    return typeof window !== 'undefined' ? window.localStorage : null;
  } catch {
    return null;
  }
}

/** Reads the last recorded workbench storage owner key from `localStorage`, or `null`. */
export function readOpsStorageOwner(): string | null {
  try {
    return getStorage()?.getItem(OPS_STORAGE_OWNER_KEY) ?? null;
  } catch {
    return null;
  }
}

/** Reads the deduplicated list of tracked workbench OPFS database filenames from `localStorage`. */
export function readTrackedOpsDbFiles(): string[] {
  try {
    const raw = getStorage()?.getItem(OPS_STORAGE_FILES_KEY);
    if (!raw) {
      return [];
    }
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) {
      return [];
    }
    return Array.from(
      new Set(parsed.filter((item): item is string => typeof item === 'string' && item.length > 0)),
    );
  } catch {
    return [];
  }
}

function writeTrackedOpsDbFiles(files: readonly string[]): void {
  try {
    const storage = getStorage();
    if (!storage) {
      return;
    }
    const unique = Array.from(new Set(files.filter((file) => file.length > 0)));
    if (unique.length === 0) {
      storage.removeItem(OPS_STORAGE_FILES_KEY);
    } else {
      storage.setItem(OPS_STORAGE_FILES_KEY, JSON.stringify(unique));
    }
  } catch {
    // Storage may be unavailable or restricted.
  }
}

function removeOpsStorageOwner(): void {
  try {
    getStorage()?.removeItem(OPS_STORAGE_OWNER_KEY);
  } catch {
    // Storage may be unavailable or restricted.
  }
}

/**
 * Records the active workbench session owner key and OPFS database filename in `localStorage`
 * so subsequent sign-outs, session expirations, or cross-identity sign-ins outside `/ops` can
 * reliably clean up cached files even if OPFS directory enumeration is unavailable.
 */
export function recordOpsStorageOwner(sessionKey: string, dbFilename: string): void {
  try {
    const storage = getStorage();
    if (!storage) {
      return;
    }
    storage.setItem(OPS_STORAGE_OWNER_KEY, sessionKey);
    const existing = readTrackedOpsDbFiles();
    if (!existing.includes(dbFilename)) {
      writeTrackedOpsDbFiles([...existing, dbFilename]);
    }
  } catch {
    // Storage may be unavailable or restricted.
  }
}

function getErrorName(err: unknown): string {
  if (err && typeof err === 'object' && 'name' in err && typeof err.name === 'string') {
    return err.name;
  }
  return '';
}

function getErrorText(err: unknown): string {
  if (err instanceof Error && err.message) {
    return err.message;
  }
  return String(err);
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => {
    setTimeout(resolve, ms);
  });
}

async function removeOpfsEntryWithRetry(
  root: OpfsDirectoryLike,
  entryName: string,
  retryDelaysMs: readonly number[],
): Promise<void> {
  for (let attempt = 0; ; attempt += 1) {
    try {
      await root.removeEntry(entryName, { recursive: true });
      return;
    } catch (err) {
      const name = getErrorName(err);
      if (name === 'NotFoundError') {
        return;
      }
      if (HELD_HANDLE_ERROR_NAMES.has(name) && attempt < retryDelaysMs.length) {
        await sleep(retryDelaysMs[attempt]);
        continue;
      }
      throw err;
    }
  }
}

async function listOpfsEntryNames(root: OpfsDirectoryLike): Promise<string[]> {
  const names: string[] = [];
  if (typeof root.entries === 'function') {
    for await (const [name] of root.entries()) {
      names.push(name);
    }
    return names;
  }
  if (typeof root.keys === 'function') {
    for await (const name of root.keys()) {
      names.push(name);
    }
  }
  return names;
}

/**
 * Releases any open in-tab workbench databases (except `options.preserveFilename`), removes
 * matching `kinet-ops*` SQLite databases and sidecars (including the legacy `kinet-ops.db`)
 * directly through the standard browser OPFS API (`navigator.storage.getDirectory()`), and
 * updates `localStorage` owner tracking.
 *
 * Uses zero WebAssembly or sync-SDK dependencies so it can be called safely from shared auth,
 * portal, and platform code without impacting bundle isolation.
 *
 * Throws an `Error` if releasing an active database or deleting an existing OPFS entry fails.
 */
export async function clearOpsOpfsDatabases(options: ClearOpsOpfsOptions = {}): Promise<void> {
  const preserveFilename = options.preserveFilename ?? null;
  const targetFilenames = options.targetFilenames ? Array.from(new Set(options.targetFilenames)) : null;
  const retryDelaysMs = options.heldRetryDelaysMs ?? DEFAULT_HELD_RETRY_DELAYS_MS;
  const failures: string[] = [];
  const failedBaseFiles = new Set<string>();

  for (const cleaner of Array.from(activeDatabaseCleaners)) {
    try {
      await cleaner({ preserveFilename, targetFilenames: targetFilenames ?? undefined });
    } catch (err) {
      failures.push(`active-db: ${getErrorText(err)}`);
    }
  }

  const trackedFiles = readTrackedOpsDbFiles();
  const candidates = new Set<string>();
  const seedBaseFiles = targetFilenames
    ? [LEGACY_OPS_DB_FILENAME, ...targetFilenames]
    : [LEGACY_OPS_DB_FILENAME, ...trackedFiles];

  for (const base of seedBaseFiles) {
    for (const suffix of SIDECAR_SUFFIXES) {
      candidates.add(`${base}${suffix}`);
    }
  }

  if (
    typeof navigator !== 'undefined' &&
    navigator.storage &&
    typeof navigator.storage.getDirectory === 'function'
  ) {
    let root: OpfsDirectoryLike | null = null;
    try {
      root = (await navigator.storage.getDirectory()) as unknown as OpfsDirectoryLike;
    } catch (err) {
      if (getErrorName(err) !== 'SecurityError') {
        failures.push(`opfs-root: ${getErrorText(err)}`);
      }
    }

    if (root) {
      if (!targetFilenames) {
        try {
          const discovered = await listOpfsEntryNames(root);
          for (const entryName of discovered) {
            if (isOpsDbEntryName(entryName)) {
              candidates.add(entryName);
            }
          }
        } catch (err) {
          failures.push(`opfs-list: ${getErrorText(err)}`);
        }
      }

      for (const entryName of candidates) {
        if (isPreservedEntryName(entryName, preserveFilename)) {
          continue;
        }
        try {
          await removeOpfsEntryWithRetry(root, entryName, retryDelaysMs);
        } catch (err) {
          failures.push(`${entryName}: ${getErrorText(err)}`);
          failedBaseFiles.add(getBaseFilename(entryName));
        }
      }
    }
  }

  const targetBaseSet = targetFilenames ? new Set(targetFilenames) : null;
  const remainingFiles = trackedFiles.filter((file) => {
    if (file === preserveFilename || failedBaseFiles.has(file)) {
      return true;
    }
    return targetBaseSet !== null && !targetBaseSet.has(file);
  });
  for (const failed of failedBaseFiles) {
    if (failed !== LEGACY_OPS_DB_FILENAME && !remainingFiles.includes(failed)) {
      remainingFiles.push(failed);
    }
  }
  writeTrackedOpsDbFiles(remainingFiles);

  if (failures.length === 0) {
    if (!preserveFilename && !targetBaseSet) {
      removeOpsStorageOwner();
    } else {
      const currentOwner = readOpsStorageOwner();
      if (currentOwner) {
        try {
          const ownerFilename = getOpsDbFilename(currentOwner);
          if (targetBaseSet) {
            if (targetBaseSet.has(ownerFilename) && ownerFilename !== preserveFilename) {
              removeOpsStorageOwner();
            }
          } else if (ownerFilename !== preserveFilename) {
            removeOpsStorageOwner();
          }
        } catch {
          removeOpsStorageOwner();
        }
      }
    }
  } else {
    throw new Error(`Failed to clear local workspace storage: ${failures.join('; ')}`);
  }
}
