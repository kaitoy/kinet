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
import {
  clearOpsOpfsDatabases,
  getAuthSessionIdentityKey,
  getPreservedOpsFilenameForSession,
} from '../shared/opsStorage';
import {
  broadcastSessionChanged,
  broadcastSignedOut,
  subscribeSessionBroadcast,
} from '../shared/sessionBroadcast';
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

async function finalizeSessionSwitch(nextSession: AuthSessionResponse | null): Promise<void> {
  if (!nextSession) {
    broadcastSignedOut();
    await clearOpsOpfsDatabases().catch(() => undefined);
    return;
  }
  const identityKey = getAuthSessionIdentityKey(nextSession);
  const preserveFilename = getPreservedOpsFilenameForSession(nextSession);
  broadcastSessionChanged(identityKey, preserveFilename);
  await clearOpsOpfsDatabases({ preserveFilename }).catch(() => undefined);
}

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
    const unsubscribeBroadcast = subscribeSessionBroadcast((message) => {
      if (message.type === 'signed_out') {
        if (getAuthSession() !== null) {
          clearAuthSession();
        }
        void clearOpsOpfsDatabases().catch(() => undefined);
        return;
      }

      const current = getAuthSession();
      if (current !== null && getAuthSessionIdentityKey(current) !== message.identityKey) {
        clearAuthSession();
        void clearOpsOpfsDatabases({ preserveFilename: message.preserveFilename }).catch(
          () => undefined,
        );
      }
    });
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
      unsubscribeBroadcast();
    };
  }, []);

  const login = useCallback(async (tenant: string, email: string, password: string): Promise<CurrentUser> => {
    const nextSession = await apiFetch<AuthSessionResponse>('/api/v1/auth/login', {
      method: 'POST',
      body: JSON.stringify({ tenant, email, password }),
    });
    const identityKey = getAuthSessionIdentityKey(nextSession);
    const preserveFilename = getPreservedOpsFilenameForSession(nextSession);
    broadcastSessionChanged(identityKey, preserveFilename);
    await clearOpsOpfsDatabases({ preserveFilename }).catch(() => undefined);
    applyAuthSession(nextSession);
    rememberTenant(tenant);
    return nextSession.user;
  }, []);

  const completeSignup = useCallback(async (token: string, password: string): Promise<void> => {
    await changeSession('/api/v1/auth/signup/complete', { token, password });
    await finalizeSessionSwitch(getAuthSession());
    const nextTenant = getCurrentTenant();
    if (nextTenant) {
      rememberTenant(nextTenant.slug);
    }
  }, []);

  const logout = useCallback(async (): Promise<void> => {
    clearAuthSession();
    broadcastSignedOut();
    await clearOpsOpfsDatabases().catch(() => undefined);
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

  const selectTenant = useCallback(async (tenantId: string | null) => {
    await changeSession('/api/v1/auth/tenant', { tenant_id: tenantId });
    await finalizeSessionSwitch(getAuthSession());
  }, []);
  const impersonate = useCallback(async (userId: string) => {
    await changeSession('/api/v1/auth/impersonate', { user_id: userId });
    await finalizeSessionSwitch(getAuthSession());
  }, []);
  const stopImpersonating = useCallback(async () => {
    await changeSession('/api/v1/auth/impersonate/stop');
    await finalizeSessionSwitch(getAuthSession());
  }, []);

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
