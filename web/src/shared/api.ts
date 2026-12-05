import type { ApiErrorEnvelope, AuthSessionResponse, FieldConflict } from './types';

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
let refreshInFlight: Promise<AuthSessionResponse> | null = null;
const sessionListeners = new Set<SessionListener>();

const NO_REFRESH_PATHS = new Set([
  '/api/v1/auth/login',
  '/api/v1/auth/refresh',
  '/api/v1/auth/logout',
]);

export function getAccessToken(): string | null {
  return inMemoryAccessToken;
}

export function setAccessToken(token: string | null): void {
  inMemoryAccessToken = token;
}

export function applyAuthSession(session: AuthSessionResponse): void {
  inMemoryAccessToken = session.access_token;
  for (const listener of sessionListeners) {
    listener(session);
  }
}

export function clearAuthSession(): void {
  inMemoryAccessToken = null;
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
    if (typeof payload.exp !== 'number') {
      return false;
    }
    return payload.exp * 1000 <= Date.now() + bufferMs;
  } catch {
    return false;
  }
}

async function parseErrorEnvelope(response: Response): Promise<ApiClientError> {
  let payload: Partial<ApiErrorEnvelope> & { code?: string } = {};
  if (typeof response.json === 'function') {
    try {
      const parsed = (await response.json()) as unknown;
      if (parsed && typeof parsed === 'object') {
        payload = parsed as Partial<ApiErrorEnvelope> & { code?: string };
      }
    } catch {
      // Non-JSON error body; fall back to HTTP status message.
    }
  }

  return new ApiClientError({
    status: response.status,
    code: payload.error ?? payload.code ?? `http_${response.status}`,
    message: payload.message ?? (response.statusText || `HTTP ${response.status}`),
    conflicts: Array.isArray(payload.conflicts) ? payload.conflicts : undefined,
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
 */
export async function refreshSession(): Promise<AuthSessionResponse> {
  if (refreshInFlight) {
    return refreshInFlight;
  }

  refreshInFlight = (async () => {
    const response = await fetch('/api/v1/auth/refresh', {
      method: 'POST',
      credentials: 'include',
    });

    if (!response.ok) {
      const err = await parseErrorEnvelope(response);
      if (err.status === 401 || err.status === 403) {
        clearAuthSession();
      }
      throw err;
    }

    const session = await parseSuccessBody<AuthSessionResponse>(response);
    applyAuthSession(session);
    return session;
  })();

  try {
    return await refreshInFlight;
  } finally {
    refreshInFlight = null;
  }
}

export async function ensureFreshToken(): Promise<string> {
  if (inMemoryAccessToken && !isJwtExpiringSoon(inMemoryAccessToken, 30_000)) {
    return inMemoryAccessToken;
  }
  const session = await refreshSession();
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

export async function apiFetch<T>(path: string, init?: RequestInit): Promise<T> {
  const tokenUsed = inMemoryAccessToken;
  const response = await fetch(path, buildRequestInit(init, tokenUsed));

  if (response.status === 401 && !shouldSkipRefreshRetry(path)) {
    let nextToken: string;
    if (inMemoryAccessToken && inMemoryAccessToken !== tokenUsed) {
      nextToken = inMemoryAccessToken;
    } else {
      const session = await refreshSession();
      nextToken = session.access_token;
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
    return parseSuccessBody<T>(retryResponse);
  }

  if (!response.ok) {
    throw await parseErrorEnvelope(response);
  }

  return parseSuccessBody<T>(response);
}
