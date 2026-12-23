import { useCallback, useEffect, useLayoutEffect, useState } from 'react';

/** Active workspace theme identifier controlling surface density, radii, and focus ring width. */
export type WorkspaceId = 'ops' | 'portal';

const useIsomorphicLayoutEffect = typeof document !== 'undefined' ? useLayoutEffect : useEffect;

/**
 * Synchronizes `document.documentElement.dataset.workspace` with the active {@link WorkspaceId}
 * so portaled Radix UI overlays mounted under `document.body` inherit the workspace's tokens.
 */
export function useWorkspaceTheme(workspace: WorkspaceId): void {
  useIsomorphicLayoutEffect(() => {
    if (typeof document !== 'undefined') {
      document.documentElement.dataset.workspace = workspace;
    }
  }, [workspace]);
}

/** LocalStorage key persisting the user's selected color theme preference. */
export const THEME_STORAGE_KEY = 'kinet.theme';

/** User-selectable color theme mode (`light`, `dark`, or OS-following `system`). */
export type ThemePreference = 'light' | 'dark' | 'system';

/** Effective rendered color theme applied to `document.documentElement.dataset.theme`. */
export type ResolvedTheme = 'light' | 'dark';

const DARK_MEDIA_QUERY = '(prefers-color-scheme: dark)';

function isThemePreference(value: string | null): value is ThemePreference {
  return value === 'light' || value === 'dark' || value === 'system';
}

/** Read the persisted theme preference from `localStorage`, defaulting to `'system'`. */
export function getStoredThemePreference(): ThemePreference {
  try {
    if (typeof window === 'undefined' || typeof window.localStorage === 'undefined') {
      return 'system';
    }
    const stored = window.localStorage.getItem(THEME_STORAGE_KEY);
    return isThemePreference(stored) ? stored : 'system';
  } catch {
    return 'system';
  }
}

/** Detect whether the host OS currently prefers dark mode. */
export function getSystemPrefersDark(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return false;
  }
  return window.matchMedia(DARK_MEDIA_QUERY).matches;
}

/** Resolve a {@link ThemePreference} against the current OS preference. */
export function resolveThemePreference(
  preference: ThemePreference,
  systemPrefersDark: boolean,
): ResolvedTheme {
  if (preference === 'dark') {
    return 'dark';
  }
  if (preference === 'light') {
    return 'light';
  }
  return systemPrefersDark ? 'dark' : 'light';
}

function syncDocumentTheme(preference: ThemePreference, systemPrefersDark: boolean): ResolvedTheme {
  const resolved = resolveThemePreference(preference, systemPrefersDark);
  if (typeof document !== 'undefined') {
    document.documentElement.dataset.theme = resolved;
    const meta = document.querySelector<HTMLMetaElement>('meta[name="color-scheme"]');
    if (meta) {
      meta.content = preference === 'light' || preference === 'dark' ? preference : 'light dark';
    }
  }
  return resolved;
}

/**
 * Persist and apply a {@link ThemePreference} to `document.documentElement.dataset.theme`
 * and `<meta name="color-scheme">`, tolerating blocked storage gracefully.
 */
export function applyThemePreference(preference: ThemePreference): ResolvedTheme {
  try {
    if (typeof window !== 'undefined' && typeof window.localStorage !== 'undefined') {
      window.localStorage.setItem(THEME_STORAGE_KEY, preference);
    }
  } catch {
    // Still apply theme to the document when site storage is restricted.
  }
  return syncDocumentTheme(preference, getSystemPrefersDark());
}

/**
 * Apply a two-state (`light` / `dark`) display mode selection.
 *
 * When `target` differs from the current OS color scheme, it is stored literally;
 * when it matches the OS color scheme, the stored override is removed so the site
 * returns to following the OS preference without pinning it against future OS shifts.
 */
export function applyDisplayMode(target: ResolvedTheme): ThemePreference {
  const systemPrefersDark = getSystemPrefersDark();
  const systemTheme: ResolvedTheme = systemPrefersDark ? 'dark' : 'light';
  const nextPreference: ThemePreference = target === systemTheme ? 'system' : target;

  try {
    if (typeof window !== 'undefined' && typeof window.localStorage !== 'undefined') {
      if (nextPreference === 'system') {
        window.localStorage.removeItem(THEME_STORAGE_KEY);
      } else {
        window.localStorage.setItem(THEME_STORAGE_KEY, nextPreference);
      }
    }
  } catch {
    // Still apply theme to the document when site storage is restricted.
  }

  syncDocumentTheme(nextPreference, systemPrefersDark);
  return nextPreference;
}

/** Return value of {@link useThemePreference}. */
export interface ThemePreferenceState {
  /** Active user preference (`'light' | 'dark' | 'system'`). */
  preference: ThemePreference;
  /** Effective rendered theme (`'light' | 'dark'`). */
  resolvedTheme: ResolvedTheme;
  /** Current OS preference (`'light' | 'dark'`) for labeling the System option. */
  systemTheme: ResolvedTheme;
  /** Update, persist, and apply a new 3-state theme preference (`'light' | 'dark' | 'system'`). */
  setPreference: (next: ThemePreference) => void;
  /** Apply a 2-state display mode (`'light' | 'dark'`), removing the override when matching OS. */
  setDisplayMode: (next: ResolvedTheme) => void;
}

/**
 * Synchronizes `kinet.theme` across `<html>[data-theme]`, `<meta name="color-scheme">`,
 * OS `prefers-color-scheme` changes, and cross-tab `storage` updates.
 */
export function useThemePreference(): ThemePreferenceState {
  const [preference, setPreferenceState] = useState<ThemePreference>(() =>
    getStoredThemePreference(),
  );
  const [systemPrefersDark, setSystemPrefersDark] = useState<boolean>(() =>
    getSystemPrefersDark(),
  );

  const resolvedTheme = resolveThemePreference(preference, systemPrefersDark);
  const systemTheme: ResolvedTheme = systemPrefersDark ? 'dark' : 'light';

  useEffect(() => {
    syncDocumentTheme(preference, systemPrefersDark);
  }, [preference, systemPrefersDark]);

  useEffect(() => {
    if (typeof window === 'undefined') {
      return;
    }

    const mediaQuery =
      typeof window.matchMedia === 'function' ? window.matchMedia(DARK_MEDIA_QUERY) : null;

    const handleMediaChange = (event: MediaQueryListEvent) => {
      setSystemPrefersDark(event.matches);
    };

    const handleStorage = (event: StorageEvent) => {
      if (event.key !== THEME_STORAGE_KEY) {
        return;
      }
      const next = isThemePreference(event.newValue) ? event.newValue : 'system';
      setPreferenceState(next);
    };

    mediaQuery?.addEventListener('change', handleMediaChange);
    window.addEventListener('storage', handleStorage);

    return () => {
      mediaQuery?.removeEventListener('change', handleMediaChange);
      window.removeEventListener('storage', handleStorage);
    };
  }, []);

  const setPreference = useCallback((next: ThemePreference) => {
    setPreferenceState(next);
    applyThemePreference(next);
  }, []);

  const setDisplayMode = useCallback((next: ResolvedTheme) => {
    const appliedPreference = applyDisplayMode(next);
    setPreferenceState(appliedPreference);
  }, []);

  return {
    preference,
    resolvedTheme,
    systemTheme,
    setPreference,
    setDisplayMode,
  };
}
