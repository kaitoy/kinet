import { useEffect, useState } from 'react';
import { apiFetchBlob, getSessionEpoch, subscribeAuthSession } from './api';

interface AvatarCacheEntry {
  key: string;
  userId: string;
  url: string | null;
  status: 'loading' | 'ready' | 'error';
  promise?: Promise<string | null>;
}

const entriesByKey = new Map<string, AvatarCacheEntry>();
const latestKeyByUser = new Map<string, string>();
const listeners = new Set<() => void>();
let cacheEpoch = getSessionEpoch();

function notifyListeners(): void {
  for (const listener of listeners) {
    listener();
  }
}

function revokeEntry(entry: AvatarCacheEntry | undefined): void {
  if (entry?.url && typeof URL !== 'undefined' && typeof URL.revokeObjectURL === 'function') {
    URL.revokeObjectURL(entry.url);
  }
}

/** Revoke all cached avatar object URLs and clear in-memory entries (e.g. on sign-out or tests). */
export function clearAvatarCache(): void {
  for (const entry of entriesByKey.values()) {
    revokeEntry(entry);
  }
  entriesByKey.clear();
  latestKeyByUser.clear();
  cacheEpoch = getSessionEpoch();
  notifyListeners();
}

subscribeAuthSession((session) => {
  const nextEpoch = getSessionEpoch();
  if (!session || nextEpoch !== cacheEpoch) {
    clearAvatarCache();
  }
});

function makeCacheKey(userId: string, avatarUpdatedAt: string): string {
  return `${userId}:${avatarUpdatedAt}`;
}

function ensureAvatarLoaded(userId: string, avatarUpdatedAt: string): AvatarCacheEntry {
  const currentEpoch = getSessionEpoch();
  if (currentEpoch !== cacheEpoch) {
    clearAvatarCache();
  }

  const key = makeCacheKey(userId, avatarUpdatedAt);
  const existing = entriesByKey.get(key);
  if (existing) {
    return existing;
  }

  // Evict any superseded custom avatar version for the same user.
  const prevKey = latestKeyByUser.get(userId);
  if (prevKey && prevKey !== key) {
    const prevEntry = entriesByKey.get(prevKey);
    revokeEntry(prevEntry);
    entriesByKey.delete(prevKey);
  }
  latestKeyByUser.set(userId, key);

  const entry: AvatarCacheEntry = {
    key,
    userId,
    url: null,
    status: 'loading',
  };
  entriesByKey.set(key, entry);

  const requestEpoch = currentEpoch;
  entry.promise = apiFetchBlob(`/api/v1/users/${encodeURIComponent(userId)}/avatar`)
    .then((blob) => {
      if (getSessionEpoch() !== requestEpoch || entriesByKey.get(key) !== entry) {
        return null;
      }
      if (typeof URL === 'undefined' || typeof URL.createObjectURL !== 'function') {
        entry.status = 'error';
        notifyListeners();
        return null;
      }
      const objectUrl = URL.createObjectURL(blob);
      entry.url = objectUrl;
      entry.status = 'ready';
      notifyListeners();
      return objectUrl;
    })
    .catch(() => {
      if (entriesByKey.get(key) === entry) {
        entry.status = 'error';
        notifyListeners();
      }
      return null;
    });

  return entry;
}

/**
 * Fetches and caches the authenticated custom avatar image object URL for a user when
 * `avatarUpdatedAt` is present. Returns `null` while loading, when no custom image is set,
 * or if fetching fails (allowing {@link UserAvatar} to fall back to its deterministic SVG).
 */
export function useAvatarImageUrl(
  userId: string | null | undefined,
  avatarUpdatedAt: string | null | undefined,
): string | null {
  const normalizedUserId = userId?.trim() || null;
  const normalizedVersion = avatarUpdatedAt?.trim() || null;
  const key =
    normalizedUserId && normalizedVersion
      ? makeCacheKey(normalizedUserId, normalizedVersion)
      : null;

  const [, setVersion] = useState(0);

  useEffect(() => {
    if (!normalizedUserId || !normalizedVersion) {
      return;
    }
    const onUpdate = () => setVersion((v) => v + 1);
    listeners.add(onUpdate);
    ensureAvatarLoaded(normalizedUserId, normalizedVersion);
    return () => {
      listeners.delete(onUpdate);
    };
  }, [normalizedUserId, normalizedVersion]);

  if (!key) {
    return null;
  }
  const entry = entriesByKey.get(key);
  return entry?.status === 'ready' ? entry.url : null;
}
