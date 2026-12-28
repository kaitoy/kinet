import type {
  CommonPowerSyncDatabase,
  CrudEntry,
  PowerSyncBackendConnector,
  PowerSyncCredentials,
} from '@powersync/web';
import {
  ApiClientError,
  parseErrorEnvelope,
  ensureFreshToken as defaultEnsureFreshToken,
  getAccessToken,
  getAuthSession,
  getSessionEpoch,
  refreshSession,
} from '../../shared/api';
import { getAuthSessionIdentityKey } from '../../shared/opsStorage';
import type { FieldConflict } from '../../shared/types';
import { generateUuidV7 } from '../../shared/uuid';

export interface SyncRejectEvent {
  status: number;
  code: string;
  message: string;
  conflicts?: FieldConflict[];
  transactionId?: number;
}

export type SyncErrorListener = (event: SyncRejectEvent) => void;

export interface UploadCrudOp {
  op: 'PUT' | 'PATCH' | 'DELETE';
  table: string;
  id: string;
  data?: Record<string, unknown>;
  previous?: Record<string, unknown>;
  expected_version?: number;
}

export interface UploadRequestPayload {
  transaction_id?: number;
  request_id: string;
  ops: UploadCrudOp[];
}

/** Configuration options for {@link KinetPowerSyncConnector}. */
export interface KinetPowerSyncConnectorOptions {
  ensureFreshToken?: () => Promise<string>;
  refreshToken?: () => Promise<string>;
  powersyncUrl?: string;
  uploadUrl?: string;
  onSyncError?: SyncErrorListener;
  fetchImpl?: typeof fetch;
  /**
   * Canonical session identity key (see {@link getAuthSessionIdentityKey}) that owns the local
   * database attached to this connector. When set, every credential fetch and upload verifies
   * the currently active session still matches before sending data.
   */
  expectedSessionKey?: string;
  /** Optional resolver for the active session identity key (defaults to reading `getAuthSession`). */
  getActiveSessionKey?: () => string | null;
}

/**
 * Non-retryable 4xx upload rejections that must complete & discard the offending batch
 * so subsequent valid mutations in the PowerSync upload queue are never wedged.
 */
const PERMANENT_REJECT_STATUSES = new Set([400, 403, 404, 405, 409, 422]);

const I32_MIN = -2_147_483_648;
const I32_MAX = 2_147_483_647;

export function getDefaultPowerSyncUrl(): string {
  const configured = import.meta.env.VITE_POWERSYNC_URL;
  if (configured) {
    return configured;
  }
  if (typeof window !== 'undefined' && window.location?.origin) {
    return `${window.location.origin}/powersync`;
  }
  return '/powersync';
}

function parseExpectedVersion(
  previousValues: Record<string, unknown> | undefined,
): number | undefined {
  if (!previousValues || previousValues.version === undefined || previousValues.version === null) {
    return undefined;
  }
  const raw = previousValues.version;
  if (typeof raw === 'number') {
    return Number.isInteger(raw) && raw >= I32_MIN && raw <= I32_MAX ? raw : undefined;
  }
  if (typeof raw === 'string') {
    const trimmed = raw.trim();
    if (!/^-?\d+$/.test(trimmed)) {
      return undefined;
    }
    const parsed = Number.parseInt(trimmed, 10);
    return Number.isSafeInteger(parsed) && parsed >= I32_MIN && parsed <= I32_MAX
      ? parsed
      : undefined;
  }
  return undefined;
}

function mapCrudEntryToOp(entry: CrudEntry): UploadCrudOp {
  const expectedVersion = parseExpectedVersion(entry.previousValues);
  return {
    op: entry.op,
    table: entry.table,
    id: entry.id,
    data: entry.opData,
    previous: entry.previousValues,
    expected_version: expectedVersion,
  };
}

async function forceRefreshSharedToken(tokenUsed: string, startEpoch: number): Promise<string> {
  if (getSessionEpoch() !== startEpoch) {
    throw new ApiClientError({
      status: 401,
      code: 'unauthorized',
      message: 'Session changed',
    });
  }
  const current = getAccessToken();
  if (current && current !== tokenUsed) {
    return current;
  }
  const session = await refreshSession();
  if (!session || getSessionEpoch() !== startEpoch) {
    throw new ApiClientError({
      status: 401,
      code: 'unauthorized',
      message: 'Session changed while refreshing upload token',
    });
  }
  return session.access_token;
}

function defaultGetActiveSessionKey(): string | null {
  const session = getAuthSession();
  return session ? getAuthSessionIdentityKey(session) : null;
}

export class KinetPowerSyncConnector implements PowerSyncBackendConnector {
  private readonly ensureFreshTokenFn: () => Promise<string>;
  private readonly refreshTokenFn?: () => Promise<string>;
  private readonly powersyncUrl: string;
  private readonly uploadUrl: string;
  private readonly fetchFn: typeof fetch;
  private readonly expectedSessionKey?: string;
  private readonly getActiveSessionKeyFn: () => string | null;
  private readonly syncErrorListeners = new Set<SyncErrorListener>();

  constructor(options: KinetPowerSyncConnectorOptions = {}) {
    this.ensureFreshTokenFn = options.ensureFreshToken ?? defaultEnsureFreshToken;
    this.refreshTokenFn = options.refreshToken;
    this.powersyncUrl = options.powersyncUrl ?? getDefaultPowerSyncUrl();
    this.uploadUrl = options.uploadUrl ?? '/api/v1/sync/upload';
    this.fetchFn = options.fetchImpl ?? ((input, init) => globalThis.fetch(input, init));
    this.expectedSessionKey = options.expectedSessionKey;
    this.getActiveSessionKeyFn = options.getActiveSessionKey ?? defaultGetActiveSessionKey;
    if (options.onSyncError) {
      this.syncErrorListeners.add(options.onSyncError);
    }
  }

  private assertBoundSessionMatches(): void {
    if (!this.expectedSessionKey) {
      return;
    }
    if (this.getActiveSessionKeyFn() !== this.expectedSessionKey) {
      throw new ApiClientError({
        status: 401,
        code: 'unauthorized',
        message: 'Active session identity does not match workbench database owner',
      });
    }
  }

  onSyncError(listener: SyncErrorListener): () => void {
    this.syncErrorListeners.add(listener);
    return () => {
      this.syncErrorListeners.delete(listener);
    };
  }

  private emitSyncError(event: SyncRejectEvent): void {
    for (const listener of this.syncErrorListeners) {
      try {
        listener(event);
      } catch {
        // Never allow a UI subscriber error to wedge the upload transaction queue.
      }
    }
  }

  async fetchCredentials(): Promise<PowerSyncCredentials | null> {
    try {
      this.assertBoundSessionMatches();
      const startEpoch = getSessionEpoch();
      const token = await this.ensureFreshTokenFn();
      if (getSessionEpoch() !== startEpoch) {
        return null;
      }
      this.assertBoundSessionMatches();
      return {
        endpoint: this.powersyncUrl,
        token,
      };
    } catch (error) {
      if (error instanceof ApiClientError && (error.status === 401 || error.status === 403)) {
        return null;
      }
      throw error;
    }
  }

  async uploadData(database: CommonPowerSyncDatabase): Promise<void> {
    while (true) {
      this.assertBoundSessionMatches();
      const tx = await database.getNextCrudTransaction();
      if (!tx) {
        return;
      }

      if (tx.crud.length === 0) {
        await tx.complete();
        continue;
      }

      const requestId = generateUuidV7();
      const payload: UploadRequestPayload = {
        ...(typeof tx.transactionId === 'number' ? { transaction_id: tx.transactionId } : {}),
        request_id: requestId,
        ops: tx.crud.map(mapCrudEntryToOp),
      };
      const serializedBody = JSON.stringify(payload);

      this.assertBoundSessionMatches();
      const startEpoch = getSessionEpoch();
      const initialToken = await this.ensureFreshTokenFn();
      if (getSessionEpoch() !== startEpoch) {
        throw new ApiClientError({
          status: 401,
          code: 'unauthorized',
          message: 'Session changed',
        });
      }
      this.assertBoundSessionMatches();
      let response = await this.postUploadBatch(serializedBody, initialToken, requestId);

      if (response.status === 401) {
        if (getSessionEpoch() !== startEpoch) {
          throw new ApiClientError({
            status: 401,
            code: 'unauthorized',
            message: 'Session changed',
          });
        }
        this.assertBoundSessionMatches();
        const nextToken = await this.acquireRetryToken(initialToken, startEpoch);
        if (getSessionEpoch() !== startEpoch) {
          throw new ApiClientError({
            status: 401,
            code: 'unauthorized',
            message: 'Session changed while refreshing upload token',
          });
        }
        this.assertBoundSessionMatches();
        response = await this.postUploadBatch(serializedBody, nextToken, requestId);
      }

      if (response.ok) {
        await tx.complete();
        continue;
      }

      const parsed = await parseErrorEnvelope(response);
      if (PERMANENT_REJECT_STATUSES.has(response.status)) {
        this.emitSyncError({
          status: response.status,
          code: parsed.code,
          message: parsed.message,
          conflicts: parsed.conflicts,
          transactionId: tx.transactionId,
        });
        await tx.complete();
        continue;
      }

      throw new ApiClientError({
        status: response.status,
        code: parsed.code,
        message: parsed.message,
        conflicts: parsed.conflicts,
      });
    }
  }

  private async acquireRetryToken(previousToken: string, startEpoch: number): Promise<string> {
    if (getSessionEpoch() !== startEpoch) {
      throw new ApiClientError({
        status: 401,
        code: 'unauthorized',
        message: 'Session changed',
      });
    }
    if (this.refreshTokenFn) {
      return this.refreshTokenFn();
    }
    if (this.ensureFreshTokenFn === defaultEnsureFreshToken) {
      return forceRefreshSharedToken(previousToken, startEpoch);
    }
    return this.ensureFreshTokenFn();
  }

  private postUploadBatch(body: string, token: string, requestId: string): Promise<Response> {
    return this.fetchFn(this.uploadUrl, {
      method: 'POST',
      credentials: 'include',
      headers: {
        'Content-Type': 'application/json',
        Authorization: `Bearer ${token}`,
        'X-Request-Id': requestId,
      },
      body,
    });
  }
}
