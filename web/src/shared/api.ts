import {
  clearOpsOpfsDatabases,
  getAuthSessionIdentityKey,
  getPreservedOpsFilenameForSession,
  readOpsStorageOwner,
  readTrackedOpsDbFiles,
} from './opsStorage';
import { broadcastSignedOut } from './sessionBroadcast';
import type {
  ApiEnvelope,
  ApiEnvelopeError,
  AttachmentSettings,
  AuthSessionResponse,
  CurrentUser,
  FieldConflict,
  LoginApiResponse,
  ManagedUserRecord,
  TenantSettings,
  TenantSummary,
  TotpChallengeResponse,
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
let inMemorySession: AuthSessionResponse | null = null;
let sessionEpoch = 0;
let refreshInFlight: Promise<AuthSessionResponse | null> | null = null;
const sessionListeners = new Set<SessionListener>();

const PENDING_LOGOUT_KEY = 'kinet:pending_logout';

const NO_REFRESH_PATHS = new Set([
  '/api/v1/auth/login',
  '/api/v1/auth/login/totp',
  '/api/v1/auth/refresh',
  '/api/v1/auth/logout',
  '/api/v1/auth/verify-email',
]);

/** Returns whether a prior sign-out failed to reach the server and still requires revocation. */
export function hasPendingLogout(): boolean {
  try {
    return typeof localStorage !== 'undefined' && localStorage.getItem(PENDING_LOGOUT_KEY) === '1';
  } catch {
    return false;
  }
}

/** Persists or clears the pending server-side sign-out flag in `localStorage`. */
export function setPendingLogout(pending: boolean): void {
  try {
    if (typeof localStorage === 'undefined') {
      return;
    }
    if (pending) {
      localStorage.setItem(PENDING_LOGOUT_KEY, '1');
    } else {
      localStorage.removeItem(PENDING_LOGOUT_KEY);
    }
  } catch {
    // Ignore storage quota/security errors; in-memory AuthContext state still tracks pending logout.
  }
}

export function getAccessToken(): string | null {
  return inMemoryAccessToken;
}

/** The current session, or `null` when signed out. */
export function getAuthSession(): AuthSessionResponse | null {
  return inMemorySession;
}

export function getCurrentUser(): CurrentUser | null {
  return inMemorySession?.user ?? null;
}

/** The user's tenant, or the one a super admin is browsing read-only. */
export function getCurrentTenant(): TenantSummary | null {
  return inMemorySession?.tenant ?? null;
}

/** Attachment settings from the current session, or `null` when signed out. */
export function getAttachmentSettings(): AttachmentSettings | null {
  return inMemorySession?.attachments ?? null;
}

export function getSessionEpoch(): number {
  return sessionEpoch;
}

function commitSessionState(session: AuthSessionResponse): void {
  inMemoryAccessToken = session.access_token;
  inMemorySession = session;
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
  if (!inMemorySession || !inMemoryAccessToken) {
    return;
  }
  if (expectedEpoch !== undefined && expectedEpoch !== sessionEpoch) {
    return;
  }
  inMemorySession = {
    ...inMemorySession,
    access_token: inMemoryAccessToken,
    user: { ...inMemorySession.user, ...patch },
  };
  for (const listener of sessionListeners) {
    listener(inMemorySession);
  }
}

export function clearAuthSession(): void {
  sessionEpoch += 1;
  inMemoryAccessToken = null;
  inMemorySession = null;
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
 * Posts to an endpoint that rotates the refresh cookie, holding the refresh slot meanwhile, and
 * hands the returned session to `commit`. Signs out on a status in `clearOn`. Returns `null` if
 * the session changed (e.g. logout or login) while the request was in flight. These endpoints
 * authenticate by the cookie; pass `token` for one that needs the access token instead.
 */
async function rotateSession(
  path: string,
  clearOn: readonly number[],
  commit: (session: AuthSessionResponse) => void,
  body?: unknown,
  token: string | null = null,
): Promise<AuthSessionResponse | null> {
  const startEpoch = sessionEpoch;
  const rotation = (async () => {
    const response = await fetch(
      path,
      buildRequestInit(
        { method: 'POST', body: body === undefined ? undefined : JSON.stringify(body) },
        token,
      ),
    );
    if (sessionEpoch !== startEpoch) {
      return null;
    }
    if (!response.ok) {
      const err = await parseErrorEnvelope(response);
      if (sessionEpoch === startEpoch && clearOn.includes(err.status)) {
        const hadSession = inMemorySession !== null;
        clearAuthSession();
        if (hadSession) {
          broadcastSignedOut();
        }
        void clearOpsOpfsDatabases().catch(() => undefined);
      }
      throw err;
    }
    const session = await parseSuccessBody<AuthSessionResponse>(response);
    if (sessionEpoch !== startEpoch) {
      return null;
    }
    commit(session);
    return session;
  })();

  refreshInFlight = rotation;
  try {
    return await rotation;
  } finally {
    if (refreshInFlight === rotation) {
      refreshInFlight = null;
    }
  }
}

/**
 * Commits a refreshed session. Tabs share the refresh cookie, so another tab may have switched
 * it to a different user or tenant. That counts as a session change: work started for the
 * previous identity, such as a queued edit, must not continue under the new one.
 */
function commitRefreshedSession(session: AuthSessionResponse): void {
  const prevKey = inMemorySession ? getAuthSessionIdentityKey(inMemorySession) : null;
  const nextKey = getAuthSessionIdentityKey(session);
  const replaced =
    inMemorySession !== null &&
    (prevKey !== nextKey || inMemorySession.user.role !== session.user.role);
  (replaced ? applyAuthSession : commitSessionState)(session);

  const preserveFilename = getPreservedOpsFilenameForSession(session);
  if (!preserveFilename) {
    void clearOpsOpfsDatabases().catch(() => undefined);
  } else {
    const storedOwner = readOpsStorageOwner();
    const hasForeignTrackedFile = readTrackedOpsDbFiles().some((file) => file !== preserveFilename);
    if (replaced || (storedOwner !== null && storedOwner !== nextKey) || hasForeignTrackedFile) {
      void clearOpsOpfsDatabases({ preserveFilename }).catch(() => undefined);
    }
  }
}

/**
 * Executes a single-flight POST /api/v1/auth/refresh using the HttpOnly refresh cookie.
 * Concurrent callers share the active promise so refresh token rotation never races.
 * Returns `null` if a logout is pending retry or if the session changed while in flight.
 */
export async function refreshSession(): Promise<AuthSessionResponse | null> {
  if (hasPendingLogout()) {
    return null;
  }
  return refreshInFlight ?? rotateSession('/api/v1/auth/refresh', [401, 403], commitRefreshedSession);
}

/**
 * Signs out the active session: records a pending-logout marker in `localStorage`, clears
 * in-memory auth state immediately, waits for any in-flight refresh to finish so the latest
 * rotated cookie is presented, and calls `POST /api/v1/auth/logout`.
 *
 * Clears the pending-logout marker only once the server confirms revocation. Throws on network
 * or non-2xx errors so callers know server-side revocation is still pending retry.
 */
export async function logoutSession(): Promise<void> {
  setPendingLogout(true);
  const pendingRefresh = refreshInFlight;
  clearAuthSession();
  if (pendingRefresh) {
    await pendingRefresh.catch(() => undefined);
  }
  await apiFetch<void>('/api/v1/auth/logout', { method: 'POST' });
  setPendingLogout(false);
}

/**
 * Retries `POST /api/v1/auth/logout` when a previous sign-out could not reach the server.
 * Clears the pending-logout marker once the server confirms revocation.
 */
export async function retryPendingLogout(): Promise<void> {
  if (!hasPendingLogout()) {
    return;
  }
  await apiFetch<void>('/api/v1/auth/logout', { method: 'POST' });
  setPendingLogout(false);
}

/**
 * Waits until no refresh is in flight. Call it before {@link rotateSession}, so that no two
 * requests present the same cookie: the server treats a reused refresh token as stolen and ends
 * every session of the user.
 */
async function waitForRefreshSlot(): Promise<void> {
  while (refreshInFlight) {
    await refreshInFlight.catch(() => undefined);
  }
}

/**
 * Posts to an endpoint that replaces the refresh cookie with a different session (tenant
 * selection, impersonation, or a completed sign-up) and switches to the returned session.
 */
export async function changeSession(
  path:
    | '/api/v1/auth/tenant'
    | '/api/v1/auth/impersonate'
    | '/api/v1/auth/impersonate/stop'
    | '/api/v1/auth/signup/complete',
  body?: unknown,
): Promise<void> {
  await waitForRefreshSlot();
  // 403 only means that the user is not a super admin, so it does not end the session.
  await rotateSession(path, [401], applyAuthSession, body);
}

/**
 * Changes the signed-in user's own password via `POST /api/v1/auth/me/password`. The server ends
 * all of the user's sessions and returns a new one for this browser, which replaces the current
 * one without counting as a session change, so queued local edits survive.
 *
 * A rejected access token (e.g. after a role change, or a password change in another tab) is
 * refreshed once and the request retried, but only for the same user.
 */
export async function changePassword(currentPassword: string, newPassword: string): Promise<void> {
  await waitForRefreshSlot();
  const token = await ensureFreshToken();
  const userId = getCurrentUser()?.id;
  // A 401 only rejects the access token here; whether the session is over is up to the refresh.
  const send = (accessToken: string) =>
    rotateSession(
      '/api/v1/auth/me/password',
      [],
      commitRefreshedSession,
      { current_password: currentPassword, new_password: newPassword },
      accessToken,
    );
  try {
    await send(token);
  } catch (err) {
    if (!(err instanceof ApiClientError) || err.status !== 401) {
      throw err;
    }
    const session = await refreshSession();
    if (!session || session.user.id !== userId) {
      throw err;
    }
    await send(session.access_token);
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

/** Returns whether a `POST /api/v1/auth/login` response requires a second TOTP step. */
export function isTotpChallengeResponse(value: LoginApiResponse): value is TotpChallengeResponse {
  return 'totp_required' in value && value.totp_required === true;
}

/**
 * Enables or disables TOTP MFA for the signed-in user via `PATCH /api/v1/auth/me/totp`,
 * confirmed by their current password.
 */
export async function updateMyTotp(
  enabled: boolean,
  currentPassword: string,
): Promise<CurrentUser> {
  return apiFetch<CurrentUser>('/api/v1/auth/me/totp', {
    method: 'PATCH',
    body: JSON.stringify({ enabled, current_password: currentPassword }),
  });
}

/** Fetches the current tenant's security settings via `GET /api/v1/tenant/settings`. */
export async function getTenantSettings(): Promise<TenantSettings> {
  return apiFetch<TenantSettings>('/api/v1/tenant/settings');
}

/** Updates the current tenant's security settings via `PATCH /api/v1/tenant/settings`. */
export async function updateTenantSettings(patch: {
  require_mfa: boolean;
}): Promise<TenantSettings> {
  return apiFetch<TenantSettings>('/api/v1/tenant/settings', {
    method: 'PATCH',
    body: JSON.stringify(patch),
  });
}

/**
 * Resets a tenant user's enrolled authenticator and revokes their active sessions via
 * `POST /api/v1/users/{id}/reset-totp`.
 */
export async function resetUserTotp(userId: string): Promise<ManagedUserRecord> {
  return apiFetch<ManagedUserRecord>(`/api/v1/users/${encodeURIComponent(userId)}/reset-totp`, {
    method: 'POST',
  });
}

/**
 * Requests a fresh email verification link for the signed-in user via
 * `POST /api/v1/auth/me/resend-verification`.
 */
export async function resendVerificationEmail(): Promise<void> {
  await apiFetch<void>('/api/v1/auth/me/resend-verification', { method: 'POST' });
}

/** Downloads an authenticated binary payload (e.g. an attachment) as a `Blob`. */
export async function apiFetchBlob(path: string, init?: RequestInit): Promise<Blob> {
  return (await apiFetchResponse(path, init)).blob();
}
