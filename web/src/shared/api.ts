import type {
  ApiEnvelope,
  ApiEnvelopeError,
  AttachmentSettings,
  AuthSessionResponse,
  CurrentUser,
  FieldConflict,
  ImpersonatorSummary,
  TenantSummary,
} from './types';

/** Returns a user-facing message for an unknown thrown value, or `fallback` when it has none. */
export function getErrorMessage(err: unknown, fallback: string): string {
  return err instanceof Error && err.message ? err.message : fallback;
}

export class ApiClientError extends Error {
  readonly status: number;
  readonly code: string;
  readonly conflicts?: FieldConflict[];

  constructor(params: {
    status: number;
    code: string;
    message: string;
    conflicts?: FieldConflict[];
  }) {
    super(params.message);
    this.name = 'ApiClientError';
    this.status = params.status;
    this.code = params.code;
    this.conflicts = params.conflicts;
  }
}

type SessionListener = (session: AuthSessionResponse | null) => void;

// Strictly in-memory token storage (never localStorage or sessionStorage).
let inMemoryAccessToken: string | null = null;
let inMemoryCurrentUser: CurrentUser | null = null;
let inMemoryTenant: TenantSummary | null = null;
let inMemoryImpersonator: ImpersonatorSummary | null = null;
let inMemoryAttachmentSettings: AttachmentSettings | null = null;
let sessionEpoch = 0;
let refreshInFlight: Promise<AuthSessionResponse | null> | null = null;
const sessionListeners = new Set<SessionListener>();

const NO_REFRESH_PATHS = new Set([
  '/api/v1/auth/login',
  '/api/v1/auth/refresh',
  '/api/v1/auth/logout',
]);

export function getAccessToken(): string | null {
  return inMemoryAccessToken;
}

export function getCurrentUser(): CurrentUser | null {
  return inMemoryCurrentUser;
}

/** The user's tenant, or the one a super admin is browsing read-only. */
export function getCurrentTenant(): TenantSummary | null {
  return inMemoryTenant;
}

/** Attachment settings from the current session, or `null` when signed out. */
export function getAttachmentSettings(): AttachmentSettings | null {
  return inMemoryAttachmentSettings;
}

export function getSessionEpoch(): number {
  return sessionEpoch;
}

function commitSessionState(session: AuthSessionResponse): void {
  inMemoryAccessToken = session.access_token;
  inMemoryCurrentUser = session.user;
  inMemoryTenant = session.tenant ?? null;
  inMemoryImpersonator = session.impersonated_by ?? null;
  inMemoryAttachmentSettings = session.attachments ?? null;
  refreshInFlight = null;
  for (const listener of sessionListeners) {
    listener(session);
  }
}

export function setAccessToken(token: string | null): void {
  sessionEpoch += 1;
  inMemoryAccessToken = token;
  refreshInFlight = null;
}

export function applyAuthSession(session: AuthSessionResponse): void {
  sessionEpoch += 1;
  commitSessionState(session);
}

/**
 * Merges a partial profile update into the in-memory signed-in user without bumping
 * `sessionEpoch` or disturbing the active access token. Ignores the update when signed
 * out or when `expectedEpoch` no longer matches the current session epoch.
 */
export function updateCurrentUser(patch: Partial<CurrentUser>, expectedEpoch?: number): void {
  if (!inMemoryCurrentUser || !inMemoryAccessToken) {
    return;
  }
  if (expectedEpoch !== undefined && expectedEpoch !== sessionEpoch) {
    return;
  }
  inMemoryCurrentUser = { ...inMemoryCurrentUser, ...patch };
  const snapshot: AuthSessionResponse = {
    access_token: inMemoryAccessToken,
    token_type: 'Bearer',
    expires_in: 0,
    user: inMemoryCurrentUser,
    tenant: inMemoryTenant,
    impersonated_by: inMemoryImpersonator,
    attachments: inMemoryAttachmentSettings ?? {
      enabled: false,
      max_bytes: 0,
      part_bytes: 0,
      single_upload_max_bytes: 0,
    },
  };
  for (const listener of sessionListeners) {
    listener(snapshot);
  }
}

export function clearAuthSession(): void {
  sessionEpoch += 1;
  inMemoryAccessToken = null;
  inMemoryCurrentUser = null;
  inMemoryTenant = null;
  inMemoryImpersonator = null;
  inMemoryAttachmentSettings = null;
  refreshInFlight = null;
  for (const listener of sessionListeners) {
    listener(null);
  }
}

export function subscribeAuthSession(listener: SessionListener): () => void {
  sessionListeners.add(listener);
  return () => {
    sessionListeners.delete(listener);
  };
}

function isJwtExpiringSoon(token: string, bufferMs: number): boolean {
  const parts = token.split('.');
  if (parts.length !== 3) {
    return false;
  }
  try {
    const base64 = parts[1].replace(/-/g, '+').replace(/_/g, '/');
    const padded = base64.padEnd(base64.length + ((4 - (base64.length % 4)) % 4), '=');
    const bytes = Uint8Array.from(atob(padded), (ch) => ch.charCodeAt(0));
    const decoded = new TextDecoder().decode(bytes);
    const payload = JSON.parse(decoded) as { exp?: unknown };
    if (typeof payload.exp !== 'number' || !Number.isFinite(payload.exp)) {
      return false;
    }
    return payload.exp * 1000 <= Date.now() + bufferMs;
  } catch {
    return false;
  }
}

/**
 * Converts a non-2xx `{ meta, data: null, error: { code, message, details } }` response into
 * an {@link ApiClientError}, falling back to HTTP status metadata for non-JSON bodies.
 * Optimistic locking collisions are read from `error.details.conflicts`.
 */
export async function parseErrorEnvelope(response: Response): Promise<ApiClientError> {
  let error: Partial<ApiEnvelopeError> | null = null;
  if (typeof response.json === 'function') {
    try {
      const parsed = (await response.json()) as Partial<ApiEnvelope<unknown>> | null;
      if (parsed?.error && typeof parsed.error === 'object') {
        error = parsed.error;
      }
    } catch {
      // Non-JSON error body; fall back to HTTP status message.
    }
  }

  const details = error?.details as { conflicts?: unknown } | undefined;
  return new ApiClientError({
    status: response.status,
    code: typeof error?.code === 'string' ? error.code : `http_${response.status}`,
    message:
      (typeof error?.message === 'string' && error.message) ||
      response.statusText ||
      `HTTP ${response.status}`,
    conflicts: Array.isArray(details?.conflicts)
      ? (details.conflicts as FieldConflict[])
      : undefined,
  });
}

/** Parses a successful `{ meta, data, error }` body and returns its `data` (`undefined` for 204). */
async function parseSuccessBody<T>(response: Response): Promise<T> {
  if (response.status === 204 || response.headers?.get('content-length') === '0') {
    return undefined as T;
  }
  let envelope: ApiEnvelope<T> | undefined;
  if (typeof response.text === 'function') {
    const text = await response.text();
    if (!text) {
      return undefined as T;
    }
    envelope = JSON.parse(text) as ApiEnvelope<T>;
  } else {
    envelope = (await response.json()) as ApiEnvelope<T>;
  }
  return envelope.data as T;
}

/**
 * Executes a single-flight POST /api/v1/auth/refresh using the HttpOnly refresh cookie.
 * Concurrent callers share the active promise so refresh token rotation never races.
 * Returns `null` if the session changed (e.g. logout or login) while the request was in flight.
 */
export async function refreshSession(): Promise<AuthSessionResponse | null> {
  if (refreshInFlight) {
    return refreshInFlight;
  }

  const startEpoch = sessionEpoch;
  const currentRefresh = (async () => {
    const response = await fetch('/api/v1/auth/refresh', {
      method: 'POST',
      credentials: 'include',
    });

    if (sessionEpoch !== startEpoch) {
      return null;
    }

    if (!response.ok) {
      const err = await parseErrorEnvelope(response);
      if (sessionEpoch === startEpoch && (err.status === 401 || err.status === 403)) {
        clearAuthSession();
      }
      throw err;
    }

    const session = await parseSuccessBody<AuthSessionResponse>(response);
    if (sessionEpoch !== startEpoch) {
      return null;
    }

    commitSessionState(session);
    return session;
  })();

  refreshInFlight = currentRefresh;
  try {
    return await currentRefresh;
  } finally {
    if (refreshInFlight === currentRefresh) {
      refreshInFlight = null;
    }
  }
}

/**
 * Posts to an endpoint that rotates the refresh cookie into a different session (tenant
 * selection or impersonation) and switches to the returned session.
 *
 * It takes the refresh slot, so no refresh can present the cookie it is replacing: the server
 * treats a reused refresh token as stolen and ends every session of the user.
 */
export async function changeSession(
  path: '/api/v1/auth/tenant' | '/api/v1/auth/impersonate' | '/api/v1/auth/impersonate/stop',
  body?: unknown,
): Promise<void> {
  while (refreshInFlight) {
    await refreshInFlight.catch(() => undefined);
  }
  const startEpoch = sessionEpoch;
  const change = (async () => {
    const response = await fetch(path, {
      method: 'POST',
      credentials: 'include',
      headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    if (!response.ok) {
      const err = await parseErrorEnvelope(response);
      if (sessionEpoch === startEpoch && err.status === 401) {
        clearAuthSession();
      }
      throw err;
    }
    const session = await parseSuccessBody<AuthSessionResponse>(response);
    if (sessionEpoch !== startEpoch) {
      return null;
    }
    applyAuthSession(session);
    return session;
  })();
  refreshInFlight = change;
  try {
    await change;
  } finally {
    if (refreshInFlight === change) {
      refreshInFlight = null;
    }
  }
}

export async function ensureFreshToken(): Promise<string> {
  const startEpoch = sessionEpoch;
  if (inMemoryAccessToken && !isJwtExpiringSoon(inMemoryAccessToken, 30_000)) {
    return inMemoryAccessToken;
  }
  const session = await refreshSession();
  if (!session || sessionEpoch !== startEpoch) {
    throw new ApiClientError({
      status: 401,
      code: 'unauthorized',
      message: 'Session changed while refreshing token',
    });
  }
  return session.access_token;
}

function shouldSkipRefreshRetry(path: string): boolean {
  const pathname = path.split('?')[0];
  return NO_REFRESH_PATHS.has(pathname);
}

function buildRequestInit(init: RequestInit | undefined, token: string | null): RequestInit {
  const headers = new Headers(init?.headers);
  if (token && !headers.has('Authorization')) {
    headers.set('Authorization', `Bearer ${token}`);
  }
  if (typeof init?.body === 'string' && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }

  return {
    ...init,
    credentials: 'include',
    headers,
  };
}

/**
 * Performs an authenticated request (with single-flight refresh-and-retry on `401`) and
 * returns the successful `Response`, throwing {@link ApiClientError} on non-2xx statuses.
 */
async function apiFetchResponse(path: string, init?: RequestInit): Promise<Response> {
  const startEpoch = sessionEpoch;
  const tokenUsed = inMemoryAccessToken;
  const response = await fetch(path, buildRequestInit(init, tokenUsed));

  if (response.status === 401 && !shouldSkipRefreshRetry(path)) {
    if (sessionEpoch !== startEpoch) {
      throw new ApiClientError({
        status: 401,
        code: 'unauthorized',
        message: 'Session changed',
      });
    }

    let nextToken: string;
    if (inMemoryAccessToken && inMemoryAccessToken !== tokenUsed) {
      nextToken = inMemoryAccessToken;
    } else {
      const session = await refreshSession();
      if (!session || sessionEpoch !== startEpoch) {
        throw new ApiClientError({
          status: 401,
          code: 'unauthorized',
          message: 'Session changed while refreshing token',
        });
      }
      nextToken = session.access_token;
    }

    if (sessionEpoch !== startEpoch) {
      throw new ApiClientError({
        status: 401,
        code: 'unauthorized',
        message: 'Session changed',
      });
    }

    const retryHeaders = new Headers(init?.headers);
    retryHeaders.set('Authorization', `Bearer ${nextToken}`);
    const retryResponse = await fetch(
      path,
      buildRequestInit({ ...init, headers: retryHeaders }, nextToken),
    );
    if (!retryResponse.ok) {
      throw await parseErrorEnvelope(retryResponse);
    }
    return retryResponse;
  }

  if (!response.ok) {
    throw await parseErrorEnvelope(response);
  }

  return response;
}

/** Performs an authenticated request and returns the `data` of the successful `{ meta, data, error }` body. */
export async function apiFetch<T>(path: string, init?: RequestInit): Promise<T> {
  return parseSuccessBody<T>(await apiFetchResponse(path, init));
}

/** Downloads an authenticated binary payload (e.g. an attachment) as a `Blob`. */
export async function apiFetchBlob(path: string, init?: RequestInit): Promise<Blob> {
  return (await apiFetchResponse(path, init)).blob();
}
