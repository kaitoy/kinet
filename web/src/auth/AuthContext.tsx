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
  clearAuthSession,
  ensureFreshToken,
  getAccessToken,
  getCurrentUser,
  getSessionEpoch,
  refreshSession,
  subscribeAuthSession,
  updateCurrentUser,
} from '../shared/api';
import type { AuthSessionResponse, AvatarStyle, CurrentUser } from '../shared/types';

export interface AuthContextValue {
  user: CurrentUser | null;
  accessToken: string | null;
  loading: boolean;
  /** Sign in to the tenant with the given name. */
  login: (tenant: string, email: string, password: string) => Promise<CurrentUser>;
  logout: () => Promise<void>;
  /** Persist a new seed-avatar style for the signed-in user via `PATCH /api/v1/auth/me`. */
  updateAvatarStyle: (style: AvatarStyle) => Promise<CurrentUser>;
  /** Upload or replace the signed-in user's custom avatar image via `PUT /api/v1/auth/me/avatar`. */
  uploadAvatar: (file: File) => Promise<CurrentUser>;
  /** Remove the signed-in user's custom avatar image via `DELETE /api/v1/auth/me/avatar`. */
  deleteAvatar: () => Promise<CurrentUser>;
  ensureFreshToken: () => Promise<string>;
}

const AuthContext = createContext<AuthContextValue | null>(null);

export function AuthProvider({ children }: { children: ReactNode }) {
  const [user, setUser] = useState<CurrentUser | null>(() => getCurrentUser());
  const [accessToken, setAccessTokenState] = useState<string | null>(() => getAccessToken());
  const [loading, setLoading] = useState<boolean>(true);

  useEffect(() => {
    let active = true;

    const unsubscribe = subscribeAuthSession((session) => {
      if (!active) {
        return;
      }
      setUser(session?.user ?? null);
      setAccessTokenState(session?.access_token ?? null);
    });

    setUser(getCurrentUser());
    setAccessTokenState(getAccessToken());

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
    return session.user;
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

  const value = useMemo<AuthContextValue>(
    () => ({
      user,
      accessToken,
      loading,
      login,
      logout,
      updateAvatarStyle,
      uploadAvatar,
      deleteAvatar,
      ensureFreshToken,
    }),
    [user, accessToken, loading, login, logout, updateAvatarStyle, uploadAvatar, deleteAvatar],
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
