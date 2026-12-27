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
  clearAuthSession,
  ensureFreshToken,
  getAuthSession,
  getCurrentTenant,
  getSessionEpoch,
  refreshSession,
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

export interface AuthContextValue {
  user: CurrentUser | null;
  /** The user's tenant, or the one a super admin is browsing read-only. */
  tenant: TenantSummary | null;
  /** The super admin acting as `user`, if any. */
  impersonatedBy: ImpersonatorSummary | null;
  accessToken: string | null;
  loading: boolean;
  /** Sign in to the tenant with the given name. */
  login: (tenant: string, email: string, password: string) => Promise<CurrentUser>;
  /** Create the tenant a sign-up link stands for and sign in as its admin, with `password`. */
  completeSignup: (token: string, password: string) => Promise<void>;
  logout: () => Promise<void>;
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

  useEffect(() => {
    let active = true;

    const unsubscribe = subscribeAuthSession(setSession);
    setSession(getAuthSession());

    void refreshSession()
      .catch(() => undefined)
      .finally(() => {
        if (active) {
          setLoading(false);
        }
      });

    return () => {
      active = false;
      unsubscribe();
    };
  }, []);

  const login = useCallback(async (tenant: string, email: string, password: string): Promise<CurrentUser> => {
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
    const tenant = getCurrentTenant();
    if (tenant) {
      rememberTenant(tenant.slug);
    }
  }, []);

  const logout = useCallback(async (): Promise<void> => {
    clearAuthSession();
    await apiFetch<void>('/api/v1/auth/logout', { method: 'POST' });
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
      login,
      completeSignup,
      logout,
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
      login,
      completeSignup,
      logout,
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
