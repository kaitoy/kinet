import type { CommonPowerSyncDatabase, CrudEntry, CrudTransaction } from '@powersync/web';
import { UpdateType, queryResultWithoutRows } from '@powersync/web';
import { PowerSyncContext } from '@powersync/react';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { createElement } from 'react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import App from '../../App';
import {
  ApiClientError,
  applyAuthSession,
  clearAuthSession,
  getAccessToken,
  refreshSession,
} from '../../shared/api';
import {
  LEGACY_OPS_DB_FILENAME,
  getOpsDbFilename,
  getSessionIdentityKey,
  readOpsStorageOwner,
  recordOpsStorageOwner,
} from '../../shared/opsStorage';
import OpsApp, {
  LAST_OPERATOR_META_ID,
  ensureOperatorDatabaseSession,
  getOpsDatabase,
  useOpsConnector,
} from '../OpsApp';
import { closeAndClearAllOpsDatabases, getOpsDatabaseFilename } from '../sync/database';
import { KinetPowerSyncConnector, type SyncRejectEvent } from '../sync/connector';
import {
  addCommentOptimistic,
  addLinkOptimistic,
  createTicketOptimistic,
  deleteLinkOptimistic,
  editCommentOptimistic,
  updateTicketOptimistic,
} from '../sync/mutations';
import {
  aggregateTicketCountsByType,
  buildActiveTicketsQuery,
  buildTicketSummariesByIdsQuery,
  mapCommentRow,
  mapLinkRow,
  mapTicketRow,
  mapUserRow,
  useActiveTicketCountsByType,
  useActiveTickets,
  useTicketDetail,
  useTicketSummariesByIds,
  useUsersDirectory,
} from '../sync/queries';
import { AppSchema } from '../sync/schema';
import { jsonResponse } from '@/test-utils/apiResponse';

const UUID_V7_REGEX =
  /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

function makeCrudEntry(overrides: Partial<CrudEntry>): CrudEntry {
  return {
    clientId: 1,
    id: '01950000-0000-7000-8000-000000000101',
    op: UpdateType.PATCH,
    table: 'tickets',
    opData: { status: 'resolved' },
    previousValues: { status: 'in_progress', version: 2 },
    transactionId: 10,
    toJSON() {
      return this;
    },
    equals(other: CrudEntry) {
      return other.clientId === this.clientId && other.id === this.id;
    },
    toComparisonArray() {
      return [this.clientId, this.id];
    },
    ...overrides,
  };
}

function makeTransaction(
  crud: CrudEntry[],
  transactionId = 10,
): CrudTransaction & { complete: ReturnType<typeof vi.fn> } {
  const complete = vi.fn(async () => undefined);
  return {
    crud,
    transactionId,
    haveMore: false,
    complete,
  } as unknown as CrudTransaction & { complete: ReturnType<typeof vi.fn> };
}

function makeQueueDatabase(transactions: Array<CrudTransaction | null>): CommonPowerSyncDatabase {
  const queue = [...transactions];
  return {
    getNextCrudTransaction: vi.fn(async () => (queue.length > 0 ? queue.shift()! : null)),
  } as unknown as CommonPowerSyncDatabase;
}

describe('KinetPowerSyncConnector', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('completes rejected 409/400/403/405 transactions, emits conflict event, and proceeds to next valid batch', async () => {
    const tx1 = makeTransaction(
      [
        makeCrudEntry({
          id: '01950000-0000-7000-8000-000000000201',
          op: UpdateType.PATCH,
          opData: { status: 'resolved' },
          previousValues: { status: 'in_progress', version: 1 },
          transactionId: 11,
        }),
      ],
      11,
    );
    const tx2 = makeTransaction(
      [
        makeCrudEntry({
          clientId: 2,
          id: '01950000-0000-7000-8000-000000000202',
          op: UpdateType.PUT,
          opData: {
            ticket_type: 'incident',
            title: 'Follow-up outage',
            requester_email: 'ops@kinet.local',
          },
          previousValues: undefined,
          transactionId: 12,
        }),
      ],
      12,
    );

    const db = makeQueueDatabase([tx1, tx2, null]);
    const syncErrors: SyncRejectEvent[] = [];
    const fetchMock = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(
        jsonResponse(
          {
            code: 'conflict',
            message: 'Conflict',
            details: {
              conflicts: [
                {
                  field: 'status',
                  server_value: 'mitigated',
                  client_value: 'resolved',
                },
              ],
            },
          },
          409,
        ),
      )
      .mockResolvedValueOnce(
        jsonResponse(
          {
            ok: true,
            ticket_keys: { '01950000-0000-7000-8000-000000000202': 'INC-42' },
          },
          200,
        ),
      );

    const connector = new KinetPowerSyncConnector({
      ensureFreshToken: async () => 'op-jwt-token',
      onSyncError: (event) => syncErrors.push(event),
      fetchImpl: fetchMock,
    });

    await connector.uploadData(db);

    expect(tx1.complete).toHaveBeenCalledTimes(1);
    expect(tx2.complete).toHaveBeenCalledTimes(1);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(syncErrors).toEqual([
      {
        status: 409,
        code: 'conflict',
        message: 'Conflict',
        conflicts: [
          {
            field: 'status',
            server_value: 'mitigated',
            client_value: 'resolved',
          },
        ],
        transactionId: 11,
      },
    ]);

    for (const status of [400, 403, 405] as const) {
      const rejectedTx = makeTransaction([makeCrudEntry({ transactionId: status })], status);
      const validTx = makeTransaction([makeCrudEntry({ transactionId: status + 100 })], status + 100);
      const loopDb = makeQueueDatabase([rejectedTx, validTx, null]);
      const loopErrors: SyncRejectEvent[] = [];

      const loopFetch = vi
        .fn<typeof fetch>()
        .mockResolvedValueOnce(
          jsonResponse(
            {
              code: `err_${status}`,
              message: `Rejected ${status}`,
            },
            status,
          ),
        )
        .mockResolvedValueOnce(jsonResponse({ ok: true, ticket_keys: {} }, 200));

      const loopConnector = new KinetPowerSyncConnector({
        ensureFreshToken: async () => 'op-jwt-token',
        onSyncError: (event) => loopErrors.push(event),
        fetchImpl: loopFetch,
      });

      await loopConnector.uploadData(loopDb);

      expect(rejectedTx.complete).toHaveBeenCalledTimes(1);
      expect(validTx.complete).toHaveBeenCalledTimes(1);
      expect(loopErrors).toEqual([
        {
          status,
          code: `err_${status}`,
          message: `Rejected ${status}`,
          conflicts: undefined,
          transactionId: status,
        },
      ]);
    }
  });

  it('throws on 503 or network failure without completing transaction so PowerSync retries', async () => {
    const tx503 = makeTransaction([makeCrudEntry({ transactionId: 21 })], 21);
    const db503 = makeQueueDatabase([tx503, null]);
    const onSyncError503 = vi.fn();
    const connector503 = new KinetPowerSyncConnector({
      ensureFreshToken: async () => 'op-jwt-token',
      onSyncError: onSyncError503,
      fetchImpl: vi.fn(async () =>
        jsonResponse({ code: 'service_unavailable', message: 'Service Unavailable' }, 503),
      ),
    });

    await expect(connector503.uploadData(db503)).rejects.toThrow(/503|service unavailable/i);
    expect(tx503.complete).not.toHaveBeenCalled();
    expect(onSyncError503).not.toHaveBeenCalled();

    const txNet = makeTransaction([makeCrudEntry({ transactionId: 22 })], 22);
    const dbNet = makeQueueDatabase([txNet, null]);
    const onSyncErrorNet = vi.fn();
    const connectorNet = new KinetPowerSyncConnector({
      ensureFreshToken: async () => 'op-jwt-token',
      onSyncError: onSyncErrorNet,
      fetchImpl: vi.fn(async () => {
        throw new TypeError('Failed to fetch');
      }),
    });

    await expect(connectorNet.uploadData(dbNet)).rejects.toThrow('Failed to fetch');
    expect(txNet.complete).not.toHaveBeenCalled();
    expect(onSyncErrorNet).not.toHaveBeenCalled();
  });

  it('sends previousValues and expected_version from PowerSync CrudEntry on PATCH', async () => {
    const entry = makeCrudEntry({
      id: '01950000-0000-7000-8000-000000000301',
      op: UpdateType.PATCH,
      table: 'tickets',
      opData: {
        status: 'resolved',
        details: '{"severity":"sev1","affected_service":"gateway"}',
      },
      previousValues: {
        status: 'in_progress',
        details: '{"severity":"sev2","affected_service":"gateway"}',
        version: '7',
      },
      transactionId: 42,
    });
    const tx = makeTransaction([entry], 42);
    const db = makeQueueDatabase([tx, null]);

    let capturedUrl = '';
    let capturedInit: RequestInit | undefined;
    const fetchMock = vi.fn<typeof fetch>(async (input, init) => {
      capturedUrl = typeof input === 'string' ? input : input.toString();
      capturedInit = init;
      return jsonResponse({ ok: true, ticket_keys: {} }, 200);
    });

    const connector = new KinetPowerSyncConnector({
      ensureFreshToken: async () => 'jwt-abc',
      fetchImpl: fetchMock,
    });

    await connector.uploadData(db);

    expect(capturedUrl).toBe('/api/v1/sync/upload');
    expect(capturedInit?.method).toBe('POST');
    expect(capturedInit?.credentials).toBe('include');

    const headers = new Headers(capturedInit?.headers);
    expect(headers.get('Authorization')).toBe('Bearer jwt-abc');
    expect(headers.get('Content-Type')).toBe('application/json');

    const parsedBody = JSON.parse(String(capturedInit?.body));
    expect(parsedBody).toEqual({
      transaction_id: 42,
      request_id: expect.any(String),
      ops: [
        {
          op: 'PATCH',
          table: 'tickets',
          id: '01950000-0000-7000-8000-000000000301',
          data: {
            status: 'resolved',
            details: '{"severity":"sev1","affected_service":"gateway"}',
          },
          previous: {
            status: 'in_progress',
            details: '{"severity":"sev2","affected_service":"gateway"}',
            version: '7',
          },
          expected_version: 7,
        },
      ],
    });
    expect(tx.complete).toHaveBeenCalledTimes(1);
  });

  it('refreshes token once on 401 and retries upload, throwing without completing if retry still fails', async () => {
    const tx = makeTransaction([makeCrudEntry({ transactionId: 51 })], 51);
    const db = makeQueueDatabase([tx, null]);
    const ensureFreshToken = vi
      .fn<() => Promise<string>>()
      .mockResolvedValueOnce('expired-token')
      .mockResolvedValueOnce('refreshed-token');

    const seenAuth: Array<string | null> = [];
    const fetchMock = vi.fn<typeof fetch>(async (_input, init) => {
      const auth = new Headers(init?.headers).get('Authorization');
      seenAuth.push(auth);
      if (auth === 'Bearer expired-token') {
        return jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      return jsonResponse({ ok: true, ticket_keys: {} }, 200);
    });

    const connector = new KinetPowerSyncConnector({
      ensureFreshToken,
      fetchImpl: fetchMock,
    });

    await connector.uploadData(db);

    expect(ensureFreshToken).toHaveBeenCalledTimes(2);
    expect(seenAuth).toEqual(['Bearer expired-token', 'Bearer refreshed-token']);
    expect(tx.complete).toHaveBeenCalledTimes(1);

    const failTx = makeTransaction([makeCrudEntry({ transactionId: 52 })], 52);
    const failDb = makeQueueDatabase([failTx, null]);
    const failConnector = new KinetPowerSyncConnector({
      ensureFreshToken: vi.fn(async () => 'still-bad-token'),
      fetchImpl: vi.fn(async () =>
        jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401),
      ),
    });

    await expect(failConnector.uploadData(failDb)).rejects.toThrow(/401|unauthorized/i);
    expect(failTx.complete).not.toHaveBeenCalled();
  });

  it('fetchCredentials returns endpoint + token, returns null on 401, and notifies subscribed sync error listeners', async () => {
    const connector = new KinetPowerSyncConnector({
      ensureFreshToken: async () => 'valid-token',
      powersyncUrl: 'https://ops.kinet.local/powersync',
    });

    expect(await connector.fetchCredentials()).toEqual({
      endpoint: 'https://ops.kinet.local/powersync',
      token: 'valid-token',
    });

    const signedOutConnector = new KinetPowerSyncConnector({
      ensureFreshToken: async () => {
        throw new ApiClientError({
          status: 401,
          code: 'unauthorized',
          message: 'Session expired',
        });
      },
      powersyncUrl: 'https://ops.kinet.local/powersync',
    });
    expect(await signedOutConnector.fetchCredentials()).toBeNull();

    const received: SyncRejectEvent[] = [];
    const subConnector = new KinetPowerSyncConnector({
      ensureFreshToken: async () => 'valid-token',
      fetchImpl: vi.fn(async () =>
        jsonResponse({ code: 'validation_error', message: 'Bad title' }, 400),
      ),
    });
    const unsubscribe = subConnector.onSyncError((evt) => received.push(evt));

    const tx = makeTransaction([makeCrudEntry({ transactionId: 61 })], 61);
    await subConnector.uploadData(makeQueueDatabase([tx, null]));
    expect(received).toHaveLength(1);
    expect(received[0].status).toBe(400);

    unsubscribe();
    const txAfterUnsub = makeTransaction([makeCrudEntry({ transactionId: 62 })], 62);
    await subConnector.uploadData(makeQueueDatabase([txAfterUnsub, null]));
    expect(received).toHaveLength(1);
  });

  it('does not adopt User B token or replay User A uploadData batch when session switches during an in-flight 401', async () => {
    clearAuthSession();
    const futureExp = Math.floor(Date.now() / 1000) + 600;
    const makeToken = (sub: string) => {
      const header = Buffer.from(JSON.stringify({ alg: 'RS256', typ: 'JWT' })).toString('base64url');
      const payload = Buffer.from(JSON.stringify({ sub, exp: futureExp })).toString('base64url');
      return `${header}.${payload}.sig`;
    };
    const tokenA = makeToken('ops-a');
    const tokenB = makeToken('ops-b');

    applyAuthSession({
      access_token: tokenA,
      token_type: 'Bearer',
      expires_in: 900,
      attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
      user: {
        id: '01950000-0000-7000-8000-000000000010',
        display_name: 'Ops A',
        email: 'ops-a@kinet.local',
        role: 'operator',
        avatar_style: 'emblem',
      },
    });

    const tx = makeTransaction([makeCrudEntry({ transactionId: 71 })], 71);
    const db = makeQueueDatabase([tx, null]);

    let resolveUpload!: (value: Response) => void;
    const uploadDeferred = new Promise<Response>((resolve) => {
      resolveUpload = resolve;
    });
    const seenAuth: Array<string | null> = [];
    const fetchMock = vi.fn<typeof fetch>(async (_input, init) => {
      seenAuth.push(new Headers(init?.headers).get('Authorization'));
      return uploadDeferred;
    });

    const connector = new KinetPowerSyncConnector({
      fetchImpl: fetchMock,
    });

    const uploadPromise = connector.uploadData(db);

    await vi.waitFor(() => {
      expect(fetchMock).toHaveBeenCalledTimes(1);
    });

    clearAuthSession();
    applyAuthSession({
      access_token: tokenB,
      token_type: 'Bearer',
      expires_in: 900,
      attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
      user: {
        id: '01950000-0000-7000-8000-000000000011',
        display_name: 'Ops B',
        email: 'ops-b@kinet.local',
        role: 'operator',
        avatar_style: 'emblem',
      },
    });

    resolveUpload(jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401));

    await expect(uploadPromise).rejects.toMatchObject({
      name: 'ApiClientError',
      status: 401,
      code: 'unauthorized',
    });
    expect(tx.complete).not.toHaveBeenCalled();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(seenAuth).toEqual([`Bearer ${tokenA}`]);
    expect(getAccessToken()).toBe(tokenB);
  });

  it('does not replay User A uploadData batch when session switches while refreshSession is in flight', async () => {
    clearAuthSession();
    const futureExp = Math.floor(Date.now() / 1000) + 600;
    const makeToken = (sub: string) => {
      const header = Buffer.from(JSON.stringify({ alg: 'RS256', typ: 'JWT' })).toString('base64url');
      const payload = Buffer.from(JSON.stringify({ sub, exp: futureExp })).toString('base64url');
      return `${header}.${payload}.sig`;
    };
    const tokenA = makeToken('ops-a');
    const tokenB = makeToken('ops-b');

    applyAuthSession({
      access_token: tokenA,
      token_type: 'Bearer',
      expires_in: 900,
      attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
      user: {
        id: '01950000-0000-7000-8000-000000000010',
        display_name: 'Ops A',
        email: 'ops-a@kinet.local',
        role: 'operator',
        avatar_style: 'emblem',
      },
    });

    const tx = makeTransaction([makeCrudEntry({ transactionId: 72 })], 72);
    const db = makeQueueDatabase([tx, null]);

    let resolveRefresh!: (value: Response) => void;
    const refreshDeferred = new Promise<Response>((resolve) => {
      resolveRefresh = resolve;
    });
    const originalFetch = globalThis.fetch;
    try {
      const refreshFetchMock = vi.fn(async () => refreshDeferred);
      globalThis.fetch = refreshFetchMock as typeof fetch;

      const uploadFetchMock = vi.fn<typeof fetch>(async () =>
        jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401),
      );
      const connector = new KinetPowerSyncConnector({
        fetchImpl: uploadFetchMock,
      });

      const uploadPromise = connector.uploadData(db);

      await vi.waitFor(() => {
        expect(uploadFetchMock).toHaveBeenCalledTimes(1);
        expect(refreshFetchMock).toHaveBeenCalledTimes(1);
      });

      clearAuthSession();
      applyAuthSession({
        access_token: tokenB,
        token_type: 'Bearer',
        expires_in: 900,
        attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
        user: {
          id: '01950000-0000-7000-8000-000000000011',
          display_name: 'Ops B',
          email: 'ops-b@kinet.local',
          role: 'operator',
          avatar_style: 'emblem',
        },
      });

      resolveRefresh(
        jsonResponse(
          {
            access_token: makeToken('ops-a-refreshed'),
            token_type: 'Bearer',
            expires_in: 900,
            attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
            user: {
              id: '01950000-0000-7000-8000-000000000010',
              display_name: 'Ops A',
              email: 'ops-a@kinet.local',
              role: 'operator',
            },
          },
          200,
        ),
      );

      await expect(uploadPromise).rejects.toMatchObject({
        name: 'ApiClientError',
        status: 401,
        code: 'unauthorized',
      });
      expect(tx.complete).not.toHaveBeenCalled();
      expect(uploadFetchMock).toHaveBeenCalledTimes(1);
      expect(getAccessToken()).toBe(tokenB);
    } finally {
      globalThis.fetch = originalFetch;
    }
  });

  it('rejects uploadData and returns null from fetchCredentials when active session identity mismatches expectedSessionKey', async () => {
    clearAuthSession();
    const tenantASessionKey = getSessionIdentityKey(
      { id: '01950000-0000-7000-8000-000000000010', role: 'operator' },
      { id: '01950000-0000-7000-8000-000000000001' },
    );

    applyAuthSession({
      access_token: 'tenant-b-token',
      token_type: 'Bearer',
      expires_in: 900,
      attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
      user: {
        id: '01950000-0000-7000-8000-000000000020',
        display_name: 'Tenant B Operator',
        email: 'ops-b@kinet.local',
        role: 'operator',
        avatar_style: 'emblem',
      },
      tenant: { id: '01950000-0000-7000-8000-000000000002', slug: 'beta', display_name: 'Beta' },
    });

    const tx = makeTransaction([makeCrudEntry({ transactionId: 88 })], 88);
    const db = makeQueueDatabase([tx, null]);
    const fetchMock = vi.fn<typeof fetch>();

    const connector = new KinetPowerSyncConnector({
      ensureFreshToken: async () => 'tenant-b-token',
      expectedSessionKey: tenantASessionKey,
      fetchImpl: fetchMock,
    });

    expect(await connector.fetchCredentials()).toBeNull();
    await expect(connector.uploadData(db)).rejects.toMatchObject({
      name: 'ApiClientError',
      status: 401,
      code: 'unauthorized',
    });
    expect(fetchMock).not.toHaveBeenCalled();
    expect(tx.complete).not.toHaveBeenCalled();
  });
});

describe('AppSchema', () => {
  it('defines all fourteen synced tables matching sync-rules.yaml, tracks previous values, and includes local-only ops_meta', () => {
    expect(() => AppSchema.validate()).not.toThrow();

    const tableByName = new Map(AppSchema.tables.map((t) => [t.name, t]));
    expect(Array.from(tableByName.keys()).sort()).toEqual([
      'ops_meta',
      'ticket_approval_decisions',
      'ticket_approvals',
      'ticket_attachments',
      'ticket_comments',
      'ticket_external_refs',
      'ticket_field_definitions',
      'ticket_field_options',
      'ticket_links',
      'ticket_queues',
      'ticket_watchers',
      'tickets',
      'user_group_members',
      'user_groups',
      'users',
    ]);

    const opsMeta = tableByName.get('ops_meta')!;
    expect(opsMeta.localOnly).toBe(true);
    expect(opsMeta.columns.map((c) => c.name)).toEqual(['value']);

    const tickets = tableByName.get('tickets')!;
    expect(tickets.trackPrevious).toBe(true);
    expect(tickets.columns.map((c) => c.name)).toEqual([
      'ticket_key',
      'ticket_type',
      'title',
      'description',
      'status',
      'priority',
      'requester_id',
      'requester_email',
      'requester_name',
      'assignee_id',
      'assignee_group_id',
      'details',
      'version',
      'created_at',
      'updated_at',
      'closed_at',
    ]);
    expect(tickets.columns.find((c) => c.name === 'version')?.type).toBe('INTEGER');

    const comments = tableByName.get('ticket_comments')!;
    expect(comments.trackPrevious).toBe(true);
    expect(comments.columns.map((c) => c.name)).toEqual([
      'ticket_id',
      'author_id',
      'visibility',
      'body',
      'created_at',
      'updated_at',
    ]);

    const links = tableByName.get('ticket_links')!;
    expect(links.columns.map((c) => c.name)).toEqual([
      'source_ticket_id',
      'target_ticket_id',
      'link_type',
      'created_by',
      'created_at',
    ]);

    const users = tableByName.get('users')!;
    expect(users.columns.map((c) => c.name)).toEqual([
      'display_name',
      'email',
      'role',
      'is_active',
      'avatar_style',
      'avatar_updated_at',
      'updated_at',
    ]);
    expect(users.columns.find((c) => c.name === 'is_active')?.type).toBe('INTEGER');
  });
});

describe('Optimistic SQLite mutations', () => {
  function makeExecuteDb() {
    const execute = vi.fn(async () => ({
      rowsAffected: 1,
      insertId: undefined,
      rows: { _array: [], length: 0, item: () => undefined },
    }));
    return {
      db: { execute } as unknown as CommonPowerSyncDatabase,
      execute,
    };
  }

  it('createTicketOptimistic generates UUIDv7, placeholder key, and normalized requester fields', async () => {
    const { db, execute } = makeExecuteDb();
    const id = await createTicketOptimistic(db, {
      ticket_type: 'inquiry',
      title: '  VPN setup help  ',
      requester_id: null,
      requester_email: ' Alice@Example.COM ',
      requester_name: ' Alice ',
      details: { category: 'network', channel: 'portal' },
    });

    expect(id).toMatch(UUID_V7_REGEX);
    expect(execute).toHaveBeenCalledTimes(1);
    const [sql, params] = execute.mock.calls[0] as unknown as [string, unknown[]];
    expect(sql).toMatch(/INSERT INTO tickets/i);
    expect(params[0]).toBe(id);
    expect(params[1]).toBe('INQ-...');
    expect(params[2]).toBe('inquiry');
    expect(params[3]).toBe('VPN setup help');
    expect(params[5]).toBe('new');
    expect(params[6]).toBe('medium');
    expect(params[7]).toBeNull();
    expect(params[8]).toBe('alice@example.com');
    expect(params[9]).toBe('Alice');
    expect(params[11]).toBeNull();
    expect(params[12]).toBe('{"category":"network","channel":"portal"}');
  });

  it('updateTicketOptimistic updates only changed columns so PowerSync emits minimal PATCH', async () => {
    const { db, execute } = makeExecuteDb();
    await updateTicketOptimistic(db, '01950000-0000-7000-8000-000000000901', {
      status: 'mitigated',
      details: { severity: 'sev2' },
    });

    expect(execute).toHaveBeenCalledTimes(1);
    const [sql, params] = execute.mock.calls[0] as unknown as [string, unknown[]];
    expect(sql).toContain('UPDATE tickets SET status = ?, details = ?, updated_at = ? WHERE id = ?');
    expect(sql).not.toContain('title =');
    expect(sql).not.toContain('priority =');
    expect(params[0]).toBe('mitigated');
    expect(params[1]).toBe('{"severity":"sev2"}');
    expect(typeof params[2]).toBe('string');
    expect(params[3]).toBe('01950000-0000-7000-8000-000000000901');

    await updateTicketOptimistic(db, '01950000-0000-7000-8000-000000000901', {});
    expect(execute).toHaveBeenCalledTimes(1);
  });

  it('handles comments and links optimistic mutations while rejecting self-links', async () => {
    const { db, execute } = makeExecuteDb();

    const commentId = await addCommentOptimistic(db, {
      ticket_id: '01950000-0000-7000-8000-000000000901',
      author_id: '01950000-0000-7000-8000-000000000001',
      visibility: 'internal',
      body: '  Investigating DNS failure  ',
    });
    expect(commentId).toMatch(UUID_V7_REGEX);
    expect((execute.mock.calls[0] as unknown[])[0]).toMatch(/INSERT INTO ticket_comments/i);

    await editCommentOptimistic(db, commentId, '  Updated note  ');
    const [editSql, editParams] = execute.mock.calls[1] as unknown as [string, unknown[]];
    expect(editSql).toContain('UPDATE ticket_comments SET body = ?, updated_at = ? WHERE id = ?');
    expect(editSql).not.toContain('visibility');
    expect(editParams[0]).toBe('Updated note');
    expect(editParams[2]).toBe(commentId);

    await expect(
      addLinkOptimistic(db, {
        source_ticket_id: '01950000-0000-7000-8000-000000000901',
        target_ticket_id: '01950000-0000-7000-8000-000000000901',
        link_type: 'related_to',
        created_by: '01950000-0000-7000-8000-000000000001',
      }),
    ).rejects.toThrow(/self-link|different/i);

    const linkId = await addLinkOptimistic(db, {
      source_ticket_id: '01950000-0000-7000-8000-000000000901',
      target_ticket_id: '01950000-0000-7000-8000-000000000902',
      link_type: 'caused_by',
      created_by: '01950000-0000-7000-8000-000000000001',
    });
    expect(linkId).toMatch(UUID_V7_REGEX);
    expect((execute.mock.calls[2] as unknown[])[0]).toMatch(/INSERT INTO ticket_links/i);

    await deleteLinkOptimistic(db, linkId);
    expect(execute.mock.calls[3]).toEqual(['DELETE FROM ticket_links WHERE id = ?', [linkId]]);
  });
});

describe('SQLite queries and row mappers', () => {
  it('buildActiveTicketsQuery constructs parameterized filters, sorts, custom detail filters, and escapes LIKE wildcards', () => {
    const query = buildActiveTicketsQuery({
      ticketType: 'incident',
      status: 'in_progress',
      priority: 'urgent',
      assigneeId: 'unassigned',
      search: '100%_outage\\fix',
    });

    expect(query.sql).toContain('FROM tickets t');
    expect(query.sql).toContain('t.ticket_type = ?');
    expect(query.sql).toContain('t.status = ?');
    expect(query.sql).toContain('t.priority = ?');
    expect(query.sql).toContain('t.assignee_id IS NULL');
    expect(query.sql).toContain("ESCAPE '\\'");
    expect(query.sql).toContain('ORDER BY t.updated_at DESC, t.id DESC LIMIT 1000');
    const selectPrefix = query.sql.split('FROM tickets t')[0];
    expect(selectPrefix).not.toContain('t.description');
    expect(query.params).toEqual([
      'incident',
      'in_progress',
      'urgent',
      '%100\\%\\_outage\\\\fix%',
      '%100\\%\\_outage\\\\fix%',
      '%100\\%\\_outage\\\\fix%',
      '%100\\%\\_outage\\\\fix%',
      '%100\\%\\_outage\\\\fix%',
    ]);

    const sortedFiltered = buildActiveTicketsQuery({
      ticketType: 'incident',
      ticketKey: 'INC-4',
      title: 'checkout',
      requester: 'bob',
      customFilters: {
        severity: 'sev1',
        affected_service: 'api',
      },
      sort: { field: 'detail:affected_service', direction: 'asc' },
    });
    expect(sortedFiltered.sql).toContain('LEFT JOIN users requester_u ON requester_u.id = t.requester_id');
    expect(sortedFiltered.sql).toContain('LOWER(t.ticket_key) LIKE ?');
    expect(sortedFiltered.sql).toContain('LOWER(t.title) LIKE ?');
    expect(sortedFiltered.sql).toContain('json_extract(t.details, ?) = ?');
    expect(sortedFiltered.sql).toContain('LOWER(CAST(COALESCE(json_extract(t.details, ?)');
    expect(sortedFiltered.sql).toContain('LOWER(CAST(json_extract(t.details, ?) AS TEXT)) ASC');
    expect(sortedFiltered.params).toContain('$.severity');
    expect(sortedFiltered.params).toContain('sev1');
    expect(sortedFiltered.params).toContain('$.affected_service');
  });

  it('buildActiveTicketsQuery filters and sorts by assignee group', () => {
    const byGroup = buildActiveTicketsQuery({
      assigneeGroupId: 'g1',
      sort: { field: 'assignee_group', direction: 'asc' },
    });
    expect(byGroup.sql).toContain('t.assignee_group_id = ?');
    expect(byGroup.params).toEqual(['g1']);
    expect(byGroup.sql).toContain('LEFT JOIN user_groups assignee_g');
    expect(byGroup.sql).toContain('LOWER(COALESCE(assignee_g.name');

    const noGroup = buildActiveTicketsQuery({ assigneeGroupId: 'unassigned' });
    expect(noGroup.sql).toContain('t.assignee_group_id IS NULL');
    expect(noGroup.sql).not.toContain('user_groups');
  });

  it('maps SQLite rows for tickets, comments, links, and users cleanly', () => {
    const ticket = mapTicketRow({
      id: 't1',
      ticket_key: 'INC-7',
      ticket_type: 'incident',
      title: 'Outage',
      description: 'Details',
      status: 'new',
      priority: 'high',
      requester_id: null,
      requester_email: 'a@b.com',
      requester_name: 'Alice',
      assignee_id: null,
      assignee_group_id: 'g1',
      details: '{"severity":"sev1"}',
      version: 3,
      created_at: '2026-12-05T00:00:00Z',
      updated_at: '2026-12-05T00:01:00Z',
      closed_at: null,
    });
    expect(ticket.details).toEqual({ severity: 'sev1' });
    expect(ticket.assignee_group_id).toBe('g1');
    expect(ticket.is_archived).toBe(false);
    expect(ticket.version).toBe(3);

    const comment = mapCommentRow({
      id: 'c1',
      ticket_id: 't1',
      author_id: 'u1',
      author_display_name: 'Ops User',
      visibility: 'internal',
      body: 'Checking logs',
      created_at: '2026-12-05T00:02:00Z',
      updated_at: '2026-12-05T00:02:00Z',
    });
    expect(comment.author_display_name).toBe('Ops User');
    expect(comment.is_archived).toBe(false);

    const link = mapLinkRow({
      id: 'l1',
      source_ticket_id: 't1',
      target_ticket_id: 't2',
      link_type: 'caused_by',
      created_by: 'u1',
      created_at: '2026-12-05T00:03:00Z',
      direction: 'outgoing',
      peer_ticket_id: 't2',
      peer_ticket_key: null,
      peer_title: null,
      peer_ticket_type: null,
      peer_status: null,
    });
    expect(link.peer_ticket_key).toBe('ARCHIVED');
    expect(link.peer_title).toBe('Archived or unsynced ticket');

    const user = mapUserRow({
      id: 'u1',
      display_name: 'Ops User',
      email: 'ops@kinet.local',
      role: 'operator',
      is_active: 1,
      updated_at: '2026-12-05T00:00:00Z',
    });
    expect(user.is_active).toBe(true);
  });

  it('aggregates active ticket counts by type and builds parameterized tab summary queries', () => {
    const aggregated = aggregateTicketCountsByType([
      { ticket_type: 'incident', count: 4 },
      { ticket_type: 'problem', count: '2' },
    ]);
    expect(aggregated.total).toBe(6);
    expect(aggregated.countsByType).toEqual({
      incident: 4,
      change_request: 0,
      inquiry: 0,
      problem: 2,
      release: 0,
      request: 0,
    });

    const emptyQuery = buildTicketSummariesByIdsQuery([]);
    expect(emptyQuery.active).toBe(false);
    expect(emptyQuery.params).toEqual([]);

    const summaryQuery = buildTicketSummariesByIdsQuery(['id-1', 'id-2', 'id-1']);
    expect(summaryQuery.active).toBe(true);
    expect(summaryQuery.sql).toContain('WHERE id IN (?, ?)');
    expect(summaryQuery.params).toEqual(['id-1', 'id-2']);
  });
});

describe('PowerSync React hooks and OpsApp lifecycle', () => {
  const originalFetch = globalThis.fetch;

  afterEach(async () => {
    cleanup();
    clearAuthSession();
    window.localStorage.clear();
    await closeAndClearAllOpsDatabases().catch(() => undefined);
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('provisions isolated per-identity PowerSyncDatabase instances with distinct dbFilenames', () => {
    const keyTenantA = getSessionIdentityKey(
      { id: '01950000-0000-7000-8000-000000000010', role: 'operator' },
      { id: '01950000-0000-7000-8000-000000000001' },
    );
    const keyTenantB = getSessionIdentityKey(
      { id: '01950000-0000-7000-8000-000000000020', role: 'operator' },
      { id: '01950000-0000-7000-8000-000000000002' },
    );

    const dbA = getOpsDatabase(keyTenantA);
    const dbA2 = getOpsDatabase(keyTenantA);
    const dbB = getOpsDatabase(keyTenantB);

    expect(dbA).toBe(dbA2);
    expect(dbA).not.toBe(dbB);
    expect(getOpsDatabaseFilename(dbA)).toBe(getOpsDbFilename(keyTenantA));
    expect(getOpsDatabaseFilename(dbB)).toBe(getOpsDbFilename(keyTenantB));
    expect(getOpsDatabaseFilename(dbA)).not.toBe(LEGACY_OPS_DB_FILENAME);
    expect(getOpsDatabaseFilename(dbB)).not.toBe(LEGACY_OPS_DB_FILENAME);
  });

  it('renders reactive query hooks inside PowerSyncContext.Provider without throwing', async () => {
    const db = getOpsDatabase();

    function HookProbe() {
      const { tickets } = useActiveTickets({ ticketType: 'incident' });
      const { total, countsByType } = useActiveTicketCountsByType();
      const { summariesById } = useTicketSummariesByIds([]);
      const { ticket, comments, links } = useTicketDetail(null);
      const { users, usersById, operators } = useUsersDirectory();
      return createElement('div', {
        'data-testid': 'probe',
        'data-tickets': tickets.length,
        'data-total-counts': total,
        'data-incident-count': countsByType.incident,
        'data-summaries': summariesById.size,
        'data-has-ticket': String(ticket !== null),
        'data-comments': comments.length,
        'data-links': links.length,
        'data-users': users.length,
        'data-map-size': usersById.size,
        'data-operators': operators.length,
      });
    }

    render(
      createElement(
        PowerSyncContext.Provider,
        { value: db },
        createElement(HookProbe),
      ),
    );

    const probe = await screen.findByTestId('probe');
    expect(probe.getAttribute('data-tickets')).toBe('0');
    expect(probe.getAttribute('data-total-counts')).toBe('0');
    expect(probe.getAttribute('data-incident-count')).toBe('0');
    expect(probe.getAttribute('data-summaries')).toBe('0');
    expect(probe.getAttribute('data-has-ticket')).toBe('false');
    expect(probe.getAttribute('data-comments')).toBe('0');
    expect(probe.getAttribute('data-links')).toBe('0');
    expect(probe.getAttribute('data-users')).toBe('0');
    expect(probe.getAttribute('data-map-size')).toBe('0');
    expect(probe.getAttribute('data-operators')).toBe('0');
  });

  it('connects per-identity PowerSyncDatabase on operator session and clears local DB on Sign Out', async () => {
    const operatorKey = '01950000-0000-7000-8000-000000000010';
    const db = getOpsDatabase(operatorKey);
    const connectSpy = vi.spyOn(db, 'connect');
    const clearSpy = vi.spyOn(db, 'disconnectAndClear');
    // The no-op test database cannot count; without unsent edits, signing out needs no confirmation.
    vi.spyOn(db, 'getUploadQueueStats').mockResolvedValue({ count: 0 } as never);

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse(
          {
            access_token: 'ops-token',
            token_type: 'Bearer',
            expires_in: 900,
            attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
            user: {
              id: operatorKey,
              display_name: 'Ops Admin',
              email: 'ops@kinet.local',
              role: 'operator',
            },
          },
          200,
        );
      }
      if (url === '/api/v1/auth/logout') {
        return new Response(null, { status: 204 });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      createElement(
        MemoryRouter,
        { initialEntries: ['/ops'] },
        createElement(App),
      ),
    );

    await screen.findByRole('heading', { name: /operator workbench/i });
    await waitFor(() => {
      expect(connectSpy).toHaveBeenCalledTimes(1);
    });
    expect(connectSpy.mock.calls[0][0]).toBeInstanceOf(KinetPowerSyncConnector);
    expect(readOpsStorageOwner()).toBe(operatorKey);

    fireEvent.keyDown(screen.getByTestId('user-menu-button'), { key: 'Enter' });
    fireEvent.click(await screen.findByRole('menuitem', { name: /sign out/i }));

    await waitFor(() => {
      expect(screen.getByRole('heading', { name: /sign in/i })).toBeTruthy();
    });
    expect(clearSpy).toHaveBeenCalled();
    expect(readOpsStorageOwner()).toBeNull();
    expect(OpsApp).toBeDefined();
    expect(useOpsConnector).toBeDefined();
  });

  it('ensureOperatorDatabaseSession clears persisted OPFS data before connect when reloading as a different operator and preserves it for same operator', async () => {
    const persistedMeta = new Map<string, string | null>([[LAST_OPERATOR_META_ID, 'operator-a']]);
    let persistedTickets = [{ id: 't1', title: 'Operator A cached ticket' }];
    let persistedCrudQueue = [{ id: 1, table: 'tickets' }];
    const callOrder: string[] = [];

    const mockDb = {
      waitForReady: vi.fn(async () => undefined),
      getOptional: vi.fn(async (sql: string, params?: unknown[]) => {
        if (sql.includes('FROM ops_meta')) {
          const key = String(params?.[0] ?? '');
          return persistedMeta.has(key) ? { value: persistedMeta.get(key) ?? null } : null;
        }
        return null;
      }),
      execute: vi.fn(async (sql: string, params?: unknown[]) => {
        if (sql.startsWith('INSERT INTO ops_meta')) {
          persistedMeta.set(String(params?.[0]), (params?.[1] as string | null) ?? null);
        } else if (sql.startsWith('UPDATE ops_meta')) {
          persistedMeta.set(String(params?.[1]), (params?.[0] as string | null) ?? null);
        }
        return {
          rowsAffected: 1,
          insertId: undefined,
          rows: { _array: [], length: 0, item: () => undefined },
        };
      }),
      disconnectAndClear: vi.fn(async () => {
        callOrder.push('disconnectAndClear');
        persistedMeta.clear();
        persistedTickets = [];
        persistedCrudQueue = [];
      }),
      connect: vi.fn(async () => {
        callOrder.push('connect');
        // Verify pending ps_crud from previous operator is already wiped before connect() runs.
        expect(persistedTickets).toEqual([]);
        expect(persistedCrudQueue).toEqual([]);
        expect(persistedMeta.get(LAST_OPERATOR_META_ID)).toBe('operator-b');
      }),
    } as unknown as CommonPowerSyncDatabase;

    const connector = new KinetPowerSyncConnector({ ensureFreshToken: async () => 'tok-b' });

    // Cross-reload switch: Operator A closed tab without signing out, then Operator B logs in.
    await ensureOperatorDatabaseSession(mockDb, connector, 'operator-b');
    expect(callOrder).toEqual(['disconnectAndClear', 'connect']);
    expect(persistedMeta.get(LAST_OPERATOR_META_ID)).toBe('operator-b');

    // Same-operator reload: Operator B reloads the page; OPFS cache must NOT be cleared.
    callOrder.length = 0;
    persistedTickets = [{ id: 't2', title: 'Operator B cached ticket' }];
    persistedCrudQueue = [{ id: 2, table: 'tickets' }];
    mockDb.connect = vi.fn(async () => {
      callOrder.push('connect');
    });

    await ensureOperatorDatabaseSession(mockDb, connector, 'operator-b');
    expect(callOrder).toEqual(['connect']);
    expect(mockDb.disconnectAndClear).toHaveBeenCalledTimes(1);
    expect(persistedTickets).toHaveLength(1);
    expect(persistedCrudQueue).toHaveLength(1);
  });

  it('OpsApp clears persisted OPFS data before connect when reloaded as a different operator and skips clear on same-operator reload', async () => {
    const operatorBKey = '01950000-0000-7000-8000-000000000020';
    const db = getOpsDatabase(operatorBKey);
    const persistedMeta = new Map<string, string | null>([[LAST_OPERATOR_META_ID, '01950000-0000-7000-8000-000000000010']]);
    const events: string[] = [];

    vi.spyOn(db, 'getOptional').mockImplementation((async (sql: string, params?: unknown[]) => {
      if (sql.includes('FROM ops_meta')) {
        const key = String(params?.[0] ?? '');
        return persistedMeta.has(key) ? { value: persistedMeta.get(key) ?? null } : null;
      }
      return null;
    }) as typeof db.getOptional);

    vi.spyOn(db, 'execute').mockImplementation((async (sql: string, params?: unknown[]) => {
      if (sql.startsWith('INSERT INTO ops_meta')) {
        persistedMeta.set(String(params?.[0]), (params?.[1] as string | null) ?? null);
      } else if (sql.startsWith('UPDATE ops_meta')) {
        persistedMeta.set(String(params?.[1]), (params?.[0] as string | null) ?? null);
      }
      return queryResultWithoutRows({ rowsAffected: 1 });
    }) as typeof db.execute);

    const clearSpy = vi.spyOn(db, 'disconnectAndClear').mockImplementation(async () => {
      events.push('disconnectAndClear');
      persistedMeta.clear();
    });
    const connectSpy = vi.spyOn(db, 'connect').mockImplementation(async () => {
      events.push(`connect:${persistedMeta.get(LAST_OPERATOR_META_ID)}`);
    });

    // 1. Reload as Operator B while persisted ops_meta still belongs to Operator A.
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse(
          {
            access_token: 'ops-b-token',
            token_type: 'Bearer',
            expires_in: 900,
            attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
            user: {
              id: operatorBKey,
              display_name: 'Operator B',
              email: 'ops-b@kinet.local',
              role: 'operator',
            },
          },
          200,
        );
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      createElement(
        MemoryRouter,
        { initialEntries: ['/ops'] },
        createElement(App),
      ),
    );

    await screen.findByRole('heading', { name: /operator workbench/i });
    await waitFor(() => {
      expect(events).toEqual([
        'disconnectAndClear',
        'connect:01950000-0000-7000-8000-000000000020',
      ]);
    });
    expect(clearSpy).toHaveBeenCalledTimes(1);
    expect(connectSpy).toHaveBeenCalledTimes(1);

    // 2. Simulate page reload as Operator B again -> must preserve OPFS DB without disconnectAndClear.
    cleanup();
    clearAuthSession();
    events.length = 0;

    render(
      createElement(
        MemoryRouter,
        { initialEntries: ['/ops'] },
        createElement(App),
      ),
    );

    await screen.findByRole('heading', { name: /operator workbench/i });
    await waitFor(() => {
      expect(events).toEqual(['connect:01950000-0000-7000-8000-000000000020']);
    });
    expect(clearSpy).toHaveBeenCalledTimes(1);
    expect(connectSpy).toHaveBeenCalledTimes(2);
  });

  it('gates workbench rendering until DB verification completes and surfaces errors without rendering cached rows when clearing fails', async () => {
    const operatorKey = '01950000-0000-7000-8000-000000000033';
    const db = getOpsDatabase(operatorKey);
    const persistedMeta = new Map<string, string | null>([
      [LAST_OPERATOR_META_ID, '01950000-0000-7000-8000-000000000010'],
    ]);

    let resolveClear!: () => void;
    let rejectClear!: (err: Error) => void;
    let clearAttempt = 0;

    vi.spyOn(db, 'getOptional').mockImplementation((async (sql: string, params?: unknown[]) => {
      if (sql.includes('FROM ops_meta')) {
        const key = String(params?.[0] ?? '');
        return persistedMeta.has(key) ? { value: persistedMeta.get(key) ?? null } : null;
      }
      return null;
    }) as typeof db.getOptional);

    vi.spyOn(db, 'execute').mockImplementation((async (sql: string, params?: unknown[]) => {
      if (sql.startsWith('INSERT INTO ops_meta')) {
        persistedMeta.set(String(params?.[0]), (params?.[1] as string | null) ?? null);
      }
      return queryResultWithoutRows({ rowsAffected: 1 });
    }) as typeof db.execute);

    vi.spyOn(db, 'disconnectAndClear').mockImplementation(async () => {
      clearAttempt += 1;
      if (clearAttempt === 1) {
        await new Promise<void>((resolve, reject) => {
          resolveClear = resolve;
          rejectClear = reject;
        });
      }
      persistedMeta.clear();
    });

    const connectSpy = vi.spyOn(db, 'connect').mockResolvedValue(undefined);

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse(
          {
            access_token: 'ops-33-token',
            token_type: 'Bearer',
            expires_in: 900,
            attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
            user: {
              id: operatorKey,
              display_name: 'Operator 33',
              email: 'ops-33@kinet.local',
              role: 'operator',
            },
          },
          200,
        );
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      createElement(
        MemoryRouter,
        { initialEntries: ['/ops'] },
        createElement(App),
      ),
    );

    // While owner verification/clear is still pending, shell must NOT mount.
    await screen.findByRole('status', { name: /preparing local workspace/i });
    await waitFor(() => {
      expect(rejectClear).toBeTypeOf('function');
    });
    expect(screen.queryByTestId('user-menu-button')).toBeNull();
    expect(connectSpy).not.toHaveBeenCalled();

    // Fail the clear attempt: OpsApp must surface an alert and still NOT mount the workbench shell.
    rejectClear(new Error('OPFS database handle locked'));
    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toMatch(/local workspace storage could not be prepared/i);
    expect(alert.textContent).toMatch(/OPFS database handle locked/i);
    expect(screen.queryByTestId('user-menu-button')).toBeNull();
    expect(connectSpy).not.toHaveBeenCalled();

    // Retry succeeds and now mounts the workbench shell cleanly.
    fireEvent.click(screen.getByRole('button', { name: /retry/i }));
    await screen.findByTestId('user-menu-button');
    expect(connectSpy).toHaveBeenCalledTimes(1);
    expect(resolveClear).toBeDefined();
  });

  it('clears local database and OPFS files when an active operator session ends with 401 refresh failure', async () => {
    const operatorKey = '01950000-0000-7000-8000-000000000044';
    const opFile = getOpsDbFilename(operatorKey);
    const db = getOpsDatabase(operatorKey);
    const clearSpy = vi.spyOn(db, 'disconnectAndClear');
    vi.spyOn(db, 'connect').mockResolvedValue(undefined);

    const opfsEntries = new Set<string>([opFile, `${opFile}-wal`]);
    const originalStorage = navigator.storage;
    Object.defineProperty(navigator, 'storage', {
      configurable: true,
      value: {
        getDirectory: vi.fn(async () => ({
          entries: async function* () {
            for (const name of Array.from(opfsEntries)) {
              yield [name, { kind: 'file', name }] as [string, unknown];
            }
          },
          removeEntry: vi.fn(async (name: string) => {
            if (!opfsEntries.has(name)) {
              throw new DOMException('Not found', 'NotFoundError');
            }
            opfsEntries.delete(name);
          }),
        })),
      },
    });

    let refreshCount = 0;
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        refreshCount += 1;
        if (refreshCount === 1) {
          return jsonResponse(
            {
              access_token: 'ops-44-token',
              token_type: 'Bearer',
              expires_in: 900,
              attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
              user: {
                id: operatorKey,
                display_name: 'Operator 44',
                email: 'ops-44@kinet.local',
                role: 'operator',
              },
            },
            200,
          );
        }
        return jsonResponse({ code: 'unauthorized', message: 'Account deactivated' }, 401);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    try {
      recordOpsStorageOwner(operatorKey, opFile);
      render(
        createElement(
          MemoryRouter,
          { initialEntries: ['/ops'] },
          createElement(App),
        ),
      );

      await screen.findByTestId('user-menu-button');

      // Trigger session revocation/expiry on next refresh.
      await expect(refreshSession()).rejects.toMatchObject({ status: 401 });

      await screen.findByRole('heading', { name: /sign in/i });
      await waitFor(() => {
        expect(clearSpy).toHaveBeenCalled();
        expect(opfsEntries.size).toBe(0);
      });
      expect(readOpsStorageOwner()).toBeNull();
    } finally {
      Object.defineProperty(navigator, 'storage', {
        configurable: true,
        value: originalStorage,
      });
    }
  });
});
