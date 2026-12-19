import type {
  AttachmentSettings,
  AuthSessionResponse,
  CurrentUser,
  FieldConflict,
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

export function clearAuthSession(): void {
  sessionEpoch += 1;
  inMemoryAccessToken = null;
  inMemoryCurrentUser = null;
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

async function parseErrorEnvelope(response: Response): Promise<ApiClientError> {
  let payload: Record<string, unknown> = {};
  if (typeof response.json === 'function') {
    try {
      const parsed = (await response.json()) as unknown;
      if (parsed && typeof parsed === 'object') {
        payload = parsed as Record<string, unknown>;
      }
    } catch {
      // Non-JSON error body; fall back to HTTP status message.
    }
  }

  // Support both `{ meta, data: null, error: { code, message, details } }`
  // and legacy `{ error: string, message: string, conflicts? }` shapes.
  const nestedError =
    payload.error && typeof payload.error === 'object' && !Array.isArray(payload.error)
      ? (payload.error as Record<string, unknown>)
      : null;

  const code =
    (typeof nestedError?.code === 'string' && nestedError.code) ||
    (typeof payload.error === 'string' && payload.error) ||
    (typeof payload.code === 'string' && payload.code) ||
    `http_${response.status}`;

  const message =
    (typeof nestedError?.message === 'string' && nestedError.message) ||
    (typeof payload.message === 'string' && payload.message) ||
    (response.statusText || `HTTP ${response.status}`);

  const nestedDetails =
    nestedError?.details && typeof nestedError.details === 'object'
      ? (nestedError.details as Record<string, unknown>)
      : null;
  const conflicts = Array.isArray(payload.conflicts)
    ? (payload.conflicts as FieldConflict[])
    : Array.isArray(nestedDetails?.conflicts)
      ? (nestedDetails.conflicts as FieldConflict[])
      : undefined;

  return new ApiClientError({
    status: response.status,
    code,
    message,
    conflicts,
  });
}

async function parseSuccessBody<T>(response: Response): Promise<T> {
  if (response.status === 204 || response.headers?.get('content-length') === '0') {
    return undefined as T;
  }
  if (typeof response.text === 'function') {
    const text = await response.text();
    if (!text) {
      return undefined as T;
    }
    return JSON.parse(text) as T;
  }
  return (await response.json()) as T;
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

/** Performs an authenticated request and parses the successful JSON body as `T`. */
export async function apiFetch<T>(path: string, init?: RequestInit): Promise<T> {
  return parseSuccessBody<T>(await apiFetchResponse(path, init));
}

/** Downloads an authenticated binary payload (e.g. an attachment) as a `Blob`. */
export async function apiFetchBlob(path: string, init?: RequestInit): Promise<Blob> {
  return (await apiFetchResponse(path, init)).blob();
}
