import { useCallback, useEffect, useState } from 'react';
import { apiFetch, getErrorMessage } from '@/shared/api';

/** Result of {@link usePlatformResource}. */
export interface PlatformResource<T> {
  /** Last loaded response, or `null` before the first one. */
  data: T | null;
  error: string | null;
  reload: () => void;
}

/** Loads a platform endpoint and reloads it when `path` changes, ignoring stale responses. */
export function usePlatformResource<T>(path: string): PlatformResource<T> {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [version, setVersion] = useState(0);

  useEffect(() => {
    let current = true;
    apiFetch<T>(path).then(
      (next) => {
        if (current) {
          setData(next);
          setError(null);
        }
      },
      (err: unknown) => {
        if (current) {
          setError(getErrorMessage(err, 'The data could not be loaded.'));
        }
      },
    );
    return () => {
      current = false;
    };
  }, [path, version]);

  return { data, error, reload: useCallback(() => setVersion((prev) => prev + 1), []) };
}
