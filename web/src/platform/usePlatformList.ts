import { useCallback, useEffect, useState } from 'react';
import { apiFetch, getErrorMessage } from '@/shared/api';

/** Result of {@link usePlatformList}. */
export interface PlatformList<T> {
  /** Loaded rows, or `null` before the first response. */
  items: T[] | null;
  error: string | null;
  reload: () => void;
}

/** Loads a platform list endpoint and reloads it when `path` changes, ignoring stale responses. */
export function usePlatformList<T>(path: string): PlatformList<T> {
  const [items, setItems] = useState<T[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [version, setVersion] = useState(0);

  useEffect(() => {
    let current = true;
    apiFetch<T[]>(path).then(
      (rows) => {
        if (current) {
          setItems(rows);
          setError(null);
        }
      },
      (err: unknown) => {
        if (current) {
          setError(getErrorMessage(err, 'The list could not be loaded.'));
        }
      },
    );
    return () => {
      current = false;
    };
  }, [path, version]);

  return { items, error, reload: useCallback(() => setVersion((prev) => prev + 1), []) };
}
