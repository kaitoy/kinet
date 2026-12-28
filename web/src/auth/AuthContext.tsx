import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react';
import {
  apiFetch,
  applyAuthSession,
  changeSession,
  ensureFreshToken,
  getAuthSession,
  getCurrentTenant,
  getSessionEpoch,
  hasPendingLogout,
  logoutSession,
  refreshSession,
  retryPendingLogout,
  setPendingLogout,
  subscribeAuthSession,
  updateCurrentUser,
} from '../shared/api';
import type {
  AuthSessionResponse,
  AvatarStyle,
  CurrentUser,
  ImpersonatorSummary,
  TenantSummary,
} from '../shared/types';
import { rememberTenant } from './lastTenant';

/** User-facing warning displayed when server-side sign-out could not complete. */
export const PENDING_LOGOUT_MESSAGE =
  'Sign-out could not reach the server to revoke your session. Your local session was cleared and sign-out will be retried automatically. Retry now before leaving a shared browser.';

export interface AuthContextValue {
  user: CurrentUser | null;
  /** The user's tenant, or the one a super admin is browsing read-only. */
  tenant: TenantSummary | null;
  /** The super admin acting as `user`, if any. */
  impersonatedBy: ImpersonatorSummary | null;
  accessToken: string | null;
  loading: boolean;
  /** Whether a previous sign-out has not yet been confirmed by the server. */
  pendingLogout: boolean;
  /** Visible warning/error when the last sign-out attempt failed to reach the server. */
  logoutError: string | null;
  /** Sign in to the tenant with the given name. */
  login: (tenant: string, email: string, password: string) => Promise<CurrentUser>;
  /** Create the tenant a sign-up link stands for and sign in as its admin, with `password`. */
  completeSignup: (token: string, password: string) => Promise<void>;
  logout: () => Promise<void>;
  /** Retry a pending server-side sign-out after a prior failure. */
  retryLogout: () => Promise<void>;
  /** Persist a new seed-avatar style for the signed-in user via `PATCH /api/v1/auth/me`. */
  updateAvatarStyle: (style: AvatarStyle) => Promise<CurrentUser>;
  /** Upload or replace the signed-in user's custom avatar image via `PUT /api/v1/auth/me/avatar`. */
  uploadAvatar: (file: File) => Promise<CurrentUser>;
  /** Remove the signed-in user's custom avatar image via `DELETE /api/v1/auth/me/avatar`. */
  deleteAvatar: () => Promise<CurrentUser>;
  /** Browse a tenant read-only as a super admin, or leave it with `null`. */
  selectTenant: (tenantId: string | null) => Promise<void>;
  /** Act as a tenant user, with that user's permissions. */
  impersonate: (userId: string) => Promise<void>;
  /** Return to the super admin's own session. */
  stopImpersonating: () => Promise<void>;
  ensureFreshToken: () => Promise<string>;
}

const AuthContext = createContext<AuthContextValue | null>(null);

export function AuthProvider({ children }: { children: ReactNode }) {
  const [session, setSession] = useState<AuthSessionResponse | null>(() => getAuthSession());
  const user = session?.user ?? null;
  const tenant = session?.tenant ?? null;
  const impersonatedBy = session?.impersonated_by ?? null;
  const accessToken = session?.access_token ?? null;
  const [loading, setLoading] = useState<boolean>(true);
  const [pendingLogout, setPendingLogoutState] = useState<boolean>(() => hasPendingLogout());
  const [logoutError, setLogoutError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;

    const unsubscribe = subscribeAuthSession(setSession);
    setSession(getAuthSession());

    if (hasPendingLogout()) {
      // Never auto-sign back in via refreshSession while a previous logout is unconfirmed.
      void retryPendingLogout()
        .then(() => {
          if (active) {
            setPendingLogoutState(false);
            setLogoutError(null);
          }
        })
        .catch(() => {
          if (active) {
            setPendingLogoutState(true);
            setLogoutError(PENDING_LOGOUT_MESSAGE);
          }
        })
        .finally(() => {
          if (active) {
            setLoading(false);
          }
        });
    } else {
      void refreshSession()
        .catch(() => undefined)
        .finally(() => {
          if (active) {
            setLoading(false);
          }
        });
    }

    return () => {
      active = false;
      unsubscribe();
    };
  }, []);

  const login = useCallback(async (tenant: string, email: string, password: string): Promise<CurrentUser> => {
    if (hasPendingLogout()) {
      await retryPendingLogout();
      setPendingLogoutState(false);
      setLogoutError(null);
    }
    const session = await apiFetch<AuthSessionResponse>('/api/v1/auth/login', {
      method: 'POST',
      body: JSON.stringify({ tenant, email, password }),
    });
    applyAuthSession(session);
    rememberTenant(tenant);
    return session.user;
  }, []);

  const completeSignup = useCallback(async (token: string, password: string): Promise<void> => {
    await changeSession('/api/v1/auth/signup/complete', { token, password });
    setPendingLogout(false);
    setPendingLogoutState(false);
    setLogoutError(null);
    const tenant = getCurrentTenant();
    if (tenant) {
      rememberTenant(tenant.slug);
    }
  }, []);

  const logout = useCallback(async (): Promise<void> => {
    setPendingLogoutState(true);
    setLogoutError(null);
    try {
      await logoutSession();
      setPendingLogoutState(false);
      setLogoutError(null);
    } catch (err) {
      setPendingLogoutState(true);
      setLogoutError(PENDING_LOGOUT_MESSAGE);
      throw err;
    }
  }, []);

  const retryLogout = useCallback(async (): Promise<void> => {
    setLogoutError(null);
    try {
      await retryPendingLogout();
      setPendingLogoutState(false);
      setLogoutError(null);
    } catch (err) {
      setPendingLogoutState(true);
      setLogoutError(PENDING_LOGOUT_MESSAGE);
      throw err;
    }
  }, []);

  const updateAvatarStyle = useCallback(async (style: AvatarStyle): Promise<CurrentUser> => {
    const epoch = getSessionEpoch();
    const updated = await apiFetch<CurrentUser>('/api/v1/auth/me', {
      method: 'PATCH',
      body: JSON.stringify({ avatar_style: style }),
    });
    updateCurrentUser({ avatar_style: updated.avatar_style }, epoch);
    return updated;
  }, []);

  const uploadAvatar = useCallback(async (file: File): Promise<CurrentUser> => {
    const epoch = getSessionEpoch();
    const formData = new FormData();
    formData.append('file', file);
    const updated = await apiFetch<CurrentUser>('/api/v1/auth/me/avatar', {
      method: 'PUT',
      body: formData,
    });
    updateCurrentUser(
      {
        avatar_style: updated.avatar_style,
        avatar_updated_at: updated.avatar_updated_at ?? null,
      },
      epoch,
    );
    return updated;
  }, []);

  const deleteAvatar = useCallback(async (): Promise<CurrentUser> => {
    const epoch = getSessionEpoch();
    const updated = await apiFetch<CurrentUser>('/api/v1/auth/me/avatar', {
      method: 'DELETE',
    });
    updateCurrentUser(
      {
        avatar_style: updated.avatar_style,
        avatar_updated_at: updated.avatar_updated_at ?? null,
      },
      epoch,
    );
    return updated;
  }, []);

  const selectTenant = useCallback(
    (tenantId: string | null) => changeSession('/api/v1/auth/tenant', { tenant_id: tenantId }),
    [],
  );
  const impersonate = useCallback(
    (userId: string) => changeSession('/api/v1/auth/impersonate', { user_id: userId }),
    [],
  );
  const stopImpersonating = useCallback(
    () => changeSession('/api/v1/auth/impersonate/stop'),
    [],
  );

  const value = useMemo<AuthContextValue>(
    () => ({
      user,
      tenant,
      impersonatedBy,
      accessToken,
      loading,
      pendingLogout,
      logoutError,
      login,
      completeSignup,
      logout,
      retryLogout,
      updateAvatarStyle,
      uploadAvatar,
      deleteAvatar,
      selectTenant,
      impersonate,
      stopImpersonating,
      ensureFreshToken,
    }),
    [
      user,
      tenant,
      impersonatedBy,
      accessToken,
      loading,
      pendingLogout,
      logoutError,
      login,
      completeSignup,
      logout,
      retryLogout,
      updateAvatarStyle,
      uploadAvatar,
      deleteAvatar,
      selectTenant,
      impersonate,
      stopImpersonating,
    ],
  );

  return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
}

export function useAuth(): AuthContextValue {
  const ctx = useContext(AuthContext);
  if (!ctx) {
    throw new Error('useAuth must be used within an AuthProvider');
  }
  return ctx;
}
