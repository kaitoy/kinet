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
  refreshSession,
  subscribeAuthSession,
} from '../shared/api';
import type { AuthSessionResponse, CurrentUser } from '../shared/types';

export interface AuthContextValue {
  user: CurrentUser | null;
  accessToken: string | null;
  loading: boolean;
  login: (email: string, password: string) => Promise<CurrentUser>;
  logout: () => Promise<void>;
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

  const login = useCallback(async (email: string, password: string): Promise<CurrentUser> => {
    const session = await apiFetch<AuthSessionResponse>('/api/v1/auth/login', {
      method: 'POST',
      body: JSON.stringify({ email, password }),
    });
    applyAuthSession(session);
    return session.user;
  }, []);

  const logout = useCallback(async (): Promise<void> => {
    clearAuthSession();
    await apiFetch<void>('/api/v1/auth/logout', { method: 'POST' });
  }, []);

  const value = useMemo<AuthContextValue>(
    () => ({
      user,
      accessToken,
      loading,
      login,
      logout,
      ensureFreshToken,
    }),
    [user, accessToken, loading, login, logout],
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
