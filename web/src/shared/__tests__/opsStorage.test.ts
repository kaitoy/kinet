import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { applyAuthSession, clearAuthSession, refreshSession } from '../api';
import {
  LEGACY_OPS_DB_FILENAME,
  OPS_STORAGE_FILES_KEY,
  OPS_STORAGE_OWNER_KEY,
  clearOpsOpfsDatabases,
  getAuthSessionIdentityKey,
  getOpsDbFilename,
  getPreservedOpsFilenameForSession,
  getSessionIdentityKey,
  isOpsDbEntryName,
  readOpsStorageOwner,
  readTrackedOpsDbFiles,
  recordOpsStorageOwner,
  registerActiveOpsDatabaseCleaner,
} from '../opsStorage';
import { AUTH_SESSION_CHANNEL_NAME, type SessionBroadcastMessage } from '../sessionBroadcast';
import { jsonResponse } from '@/test-utils/apiResponse';

interface MockOpfsState {
  entries: Set<string>;
  removeCalls: string[];
  removeEntryMock: ReturnType<typeof vi.fn>;
  restore: () => void;
}

function installMockOpfs(
  initialEntries: readonly string[],
  customRemove?: (name: string, entries: Set<string>) => Promise<void>,
): MockOpfsState {
  const entries = new Set(initialEntries);
  const removeCalls: string[] = [];
  const removeEntryMock = vi.fn(async (name: string) => {
    removeCalls.push(name);
    if (customRemove) {
      await customRemove(name, entries);
      return;
    }
    if (!entries.has(name)) {
      throw new DOMException(`Entry ${name} not found`, 'NotFoundError');
    }
    entries.delete(name);
  });

  const mockRoot = {
    entries: async function* () {
      for (const name of Array.from(entries)) {
        yield [name, { kind: 'file', name }] as [string, unknown];
      }
    },
    removeEntry: removeEntryMock,
  };

  const originalStorage = navigator.storage;
  Object.defineProperty(navigator, 'storage', {
    configurable: true,
    value: {
      getDirectory: vi.fn(async () => mockRoot),
    },
  });

  return {
    entries,
    removeCalls,
    removeEntryMock,
    restore: () => {
      Object.defineProperty(navigator, 'storage', {
        configurable: true,
        value: originalStorage,
      });
    },
  };
}

class FakeBroadcastChannel {
  static channels = new Map<string, Set<FakeBroadcastChannel>>();
  static posted: SessionBroadcastMessage[] = [];

  readonly name: string;
  onmessage: ((event: MessageEvent<unknown>) => void) | null = null;
  private listeners = new Set<(event: MessageEvent<unknown>) => void>();
  private closed = false;

  constructor(name: string) {
    this.name = name;
    let group = FakeBroadcastChannel.channels.get(name);
    if (!group) {
      group = new Set();
      FakeBroadcastChannel.channels.set(name, group);
    }
    group.add(this);
  }

  addEventListener(type: string, listener: (event: MessageEvent<unknown>) => void): void {
    if (type === 'message') {
      this.listeners.add(listener);
    }
  }

  removeEventListener(type: string, listener: (event: MessageEvent<unknown>) => void): void {
    if (type === 'message') {
      this.listeners.delete(listener);
    }
  }

  postMessage(data: unknown): void {
    if (this.closed) {
      return;
    }
    FakeBroadcastChannel.posted.push(data as SessionBroadcastMessage);
    const group = FakeBroadcastChannel.channels.get(this.name);
    if (!group) {
      return;
    }
    for (const peer of Array.from(group)) {
      if (peer === this || peer.closed) {
        continue;
      }
      const event = { data } as MessageEvent<unknown>;
      peer.onmessage?.(event);
      for (const listener of Array.from(peer.listeners)) {
        listener(event);
      }
    }
  }

  close(): void {
    this.closed = true;
    FakeBroadcastChannel.channels.get(this.name)?.delete(this);
  }

  static reset(): void {
    FakeBroadcastChannel.channels.clear();
    FakeBroadcastChannel.posted = [];
  }
}

describe('opsStorage per-identity filenames and OPFS cleanup', () => {
  const originalFetch = globalThis.fetch;
  const originalBroadcastChannel = globalThis.BroadcastChannel;
  let opfsRestore: (() => void) | null = null;

  beforeEach(() => {
    clearAuthSession();
    window.localStorage.clear();
    FakeBroadcastChannel.reset();
  });

  afterEach(() => {
    clearAuthSession();
    window.localStorage.clear();
    opfsRestore?.();
    opfsRestore = null;
    globalThis.fetch = originalFetch;
    globalThis.BroadcastChannel = originalBroadcastChannel;
    FakeBroadcastChannel.reset();
    vi.restoreAllMocks();
  });

  it('derives distinct, collision-free, path-safe OPFS filenames per user, tenant, and impersonation identity', () => {
    const opTenantA = getSessionIdentityKey(
      { id: '01950000-0000-7000-8000-000000000010', role: 'operator' },
      { id: '01950000-0000-7000-8000-000000000001' },
    );
    const opTenantB = getSessionIdentityKey(
      { id: '01950000-0000-7000-8000-000000000010', role: 'operator' },
      { id: '01950000-0000-7000-8000-000000000002' },
    );
    const impersonatedOpA = getSessionIdentityKey(
      { id: '01950000-0000-7000-8000-000000000010', role: 'operator' },
      { id: '01950000-0000-7000-8000-000000000001' },
      { id: '01950000-0000-7000-8000-000000000099' },
    );
    const superAdminTenantA = getSessionIdentityKey(
      { id: '01950000-0000-7000-8000-000000000099', role: 'super_admin' },
      { id: '01950000-0000-7000-8000-000000000001' },
    );
    const superAdminNoTenant = getSessionIdentityKey(
      { id: '01950000-0000-7000-8000-000000000099', role: 'super_admin' },
      null,
    );

    const filenames = [
      opTenantA,
      opTenantB,
      impersonatedOpA,
      superAdminTenantA,
      superAdminNoTenant,
    ].map(getOpsDbFilename);

    expect(new Set(filenames).size).toBe(filenames.length);
    for (const filename of filenames) {
      expect(filename).not.toBe(LEGACY_OPS_DB_FILENAME);
      expect(filename.startsWith('kinet-ops-')).toBe(true);
      expect(filename.endsWith('.db')).toBe(true);
      expect(filename).not.toMatch(/[/\\]|\.\./);
      expect(isOpsDbEntryName(filename)).toBe(true);
      // PowerSync refuses to open a database with a longer filename.
      expect(filename.length).toBeLessThanOrEqual(112);
    }

    // Impersonation filenames must fit even for the largest UUID, and differ per impersonator.
    const maxUuid = 'ffffffff-ffff-ffff-ffff-ffffffffffff';
    const largest = getOpsDbFilename(`${maxUuid}:t=${maxUuid}:imp=${maxUuid}`);
    expect(largest.length).toBeLessThanOrEqual(112);
    expect(getOpsDbFilename(`${maxUuid}:t=${maxUuid}:imp=${maxUuid.slice(0, -1)}e`)).not.toBe(largest);

    expect(getOpsDbFilename('../evil/path')).not.toMatch(/[/\\]|\.\./);
    expect(() => getOpsDbFilename('   ')).toThrow(/empty session key/i);
  });

  it('returns preserved filename only for workbench-capable sessions', () => {
    const requesterSession = {
      user: {
        id: 'u-req',
        display_name: 'Req',
        email: 'req@example.com',
        role: 'requester' as const,
        avatar_style: 'emblem' as const,
      },
      tenant: { id: 't-1', slug: 'acme', display_name: 'Acme' },
    };
    expect(getPreservedOpsFilenameForSession(requesterSession)).toBeNull();

    const superAdminPlatformSession = {
      user: {
        id: 'u-sa',
        display_name: 'SA',
        email: 'sa@example.com',
        role: 'super_admin' as const,
        avatar_style: 'emblem' as const,
      },
      tenant: null,
    };
    expect(getPreservedOpsFilenameForSession(superAdminPlatformSession)).toBeNull();

    const operatorSession = {
      user: {
        id: 'u-op',
        display_name: 'Op',
        email: 'op@example.com',
        role: 'operator' as const,
        avatar_style: 'emblem' as const,
      },
      tenant: { id: 't-1', slug: 'acme', display_name: 'Acme' },
    };
    expect(getPreservedOpsFilenameForSession(operatorSession)).toBe(
      getOpsDbFilename(getAuthSessionIdentityKey(operatorSession)),
    );
  });

  it('removes legacy kinet-ops.db, tracked prior databases, and sidecars while keeping unrelated files and optional preserved DB', async () => {
    const fileA = getOpsDbFilename('user-a:t=tenant-a');
    const fileB = getOpsDbFilename('user-b:t=tenant-b');
    recordOpsStorageOwner('user-a:t=tenant-a', fileA);

    const opfs = installMockOpfs([
      LEGACY_OPS_DB_FILENAME,
      `${LEGACY_OPS_DB_FILENAME}-wal`,
      fileA,
      `${fileA}-wal`,
      `${fileA}-journal`,
      fileB,
      `${fileB}-wal`,
      'unrelated-app-file.txt',
    ]);
    opfsRestore = opfs.restore;

    const cleaner = vi.fn(async () => undefined);
    const unregister = registerActiveOpsDatabaseCleaner(cleaner);

    try {
      await clearOpsOpfsDatabases({ preserveFilename: fileB, heldRetryDelaysMs: [0] });

      expect(cleaner).toHaveBeenCalledWith({ preserveFilename: fileB });
      expect(Array.from(opfs.entries).sort()).toEqual(
        [fileB, `${fileB}-wal`, 'unrelated-app-file.txt'].sort(),
      );
      expect(readOpsStorageOwner()).toBeNull();
      expect(readTrackedOpsDbFiles()).toEqual([]);

      // Now clear all without preserving fileB.
      recordOpsStorageOwner('user-b:t=tenant-b', fileB);
      await clearOpsOpfsDatabases({ heldRetryDelaysMs: [0] });

      expect(Array.from(opfs.entries)).toEqual(['unrelated-app-file.txt']);
      expect(window.localStorage.getItem(OPS_STORAGE_OWNER_KEY)).toBeNull();
      expect(window.localStorage.getItem(OPS_STORAGE_FILES_KEY)).toBeNull();
    } finally {
      unregister();
    }
  });

  it('retries transiently locked OPFS entries and propagates persistent deletion failures while keeping failed files tracked', async () => {
    const fileA = getOpsDbFilename('user-a:t=tenant-a');
    recordOpsStorageOwner('user-a:t=tenant-a', fileA);

    let attemptsForA = 0;
    const opfs = installMockOpfs([fileA], async (name, entries) => {
      if (name === fileA) {
        attemptsForA += 1;
        if (attemptsForA < 2) {
          throw new DOMException('File handle currently held', 'NoModificationAllowedError');
        }
      }
      if (!entries.has(name)) {
        throw new DOMException('Not found', 'NotFoundError');
      }
      entries.delete(name);
    });
    opfsRestore = opfs.restore;

    await clearOpsOpfsDatabases({ heldRetryDelaysMs: [0, 0] });
    expect(attemptsForA).toBe(2);
    expect(opfs.entries.size).toBe(0);
    opfs.restore();
    opfsRestore = null;

    // Now simulate a permanent deletion failure.
    const fileLocked = getOpsDbFilename('user-locked:t=tenant-x');
    recordOpsStorageOwner('user-locked:t=tenant-x', fileLocked);
    const lockedOpfs = installMockOpfs([fileLocked], async (name) => {
      if (name === fileLocked) {
        throw new DOMException('Still held by another worker', 'NoModificationAllowedError');
      }
      throw new DOMException('Not found', 'NotFoundError');
    });
    opfsRestore = lockedOpfs.restore;

    await expect(
      clearOpsOpfsDatabases({ heldRetryDelaysMs: [0] }),
    ).rejects.toThrow(/Failed to clear local workspace storage/i);
    expect(readOpsStorageOwner()).toBe('user-locked:t=tenant-x');
    expect(readTrackedOpsDbFiles()).toContain(fileLocked);
  });

  it('clears OPFS databases and broadcasts signed_out when refreshSession receives 401/403, but preserves them on network errors', async () => {
    globalThis.BroadcastChannel = FakeBroadcastChannel as unknown as typeof BroadcastChannel;

    const opKey = getSessionIdentityKey(
      { id: '01950000-0000-7000-8000-000000000010', role: 'operator' },
      { id: '01950000-0000-7000-8000-000000000001' },
    );
    const opFile = getOpsDbFilename(opKey);
    recordOpsStorageOwner(opKey, opFile);

    const opfs = installMockOpfs([opFile, `${opFile}-wal`, LEGACY_OPS_DB_FILENAME]);
    opfsRestore = opfs.restore;

    applyAuthSession({
      access_token: 'op-token',
      token_type: 'Bearer',
      expires_in: 900,
      attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
      user: {
        id: '01950000-0000-7000-8000-000000000010',
        display_name: 'Ops User',
        email: 'ops@kinet.local',
        role: 'operator',
        avatar_style: 'emblem',
      },
      tenant: { id: '01950000-0000-7000-8000-000000000001', slug: 'acme', display_name: 'Acme' },
    });

    // Offline / network error must NOT clear local OPFS data.
    globalThis.fetch = vi.fn(async () => {
      throw new TypeError('Failed to fetch');
    }) as typeof fetch;
    await expect(refreshSession()).rejects.toThrow('Failed to fetch');
    expect(opfs.entries.has(opFile)).toBe(true);
    expect(FakeBroadcastChannel.posted).toEqual([]);

    // Explicit 401/403 from server (revoked/downgraded/expired) MUST wipe OPFS and broadcast signed_out.
    globalThis.fetch = vi.fn(async () =>
      jsonResponse({ code: 'unauthorized', message: 'Revoked' }, 401),
    ) as typeof fetch;
    await expect(refreshSession()).rejects.toMatchObject({ status: 401 });

    await vi.waitFor(() => {
      expect(opfs.entries.size).toBe(0);
    });
    expect(readOpsStorageOwner()).toBeNull();
    expect(
      FakeBroadcastChannel.posted.some((msg) => msg.type === 'signed_out'),
    ).toBe(true);
    expect(AUTH_SESSION_CHANNEL_NAME).toBe('kinet-auth-session');
  });

  it('clears cached workbench OPFS databases when refreshSession resolves to a requester or super_admin without tenant', async () => {
    const opKey = getSessionIdentityKey(
      { id: '01950000-0000-7000-8000-000000000010', role: 'operator' },
      { id: '01950000-0000-7000-8000-000000000001' },
    );
    const opFile = getOpsDbFilename(opKey);
    recordOpsStorageOwner(opKey, opFile);

    const opfs = installMockOpfs([opFile, `${opFile}-wal`]);
    opfsRestore = opfs.restore;

    globalThis.fetch = vi.fn(async () =>
      jsonResponse({
        access_token: 'req-token',
        token_type: 'Bearer',
        expires_in: 900,
        attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
        user: {
          id: '01950000-0000-7000-8000-000000000010',
          display_name: 'Downgraded User',
          email: 'ops@kinet.local',
          role: 'requester',
          avatar_style: 'emblem',
        },
        tenant: { id: '01950000-0000-7000-8000-000000000001', slug: 'acme', display_name: 'Acme' },
      }),
    ) as typeof fetch;

    await refreshSession();

    await vi.waitFor(() => {
      expect(opfs.entries.size).toBe(0);
    });
    expect(readOpsStorageOwner()).toBeNull();
  });
});
