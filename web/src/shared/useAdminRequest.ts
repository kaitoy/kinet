import { useCallback, useState } from 'react';
import { apiFetch, getErrorMessage } from '@/shared/api';

/** Result of {@link useAdminRequest}. */
export interface AdminRequest {
  /** Sends a JSON admin REST request; resolves `false` (and sets `error`) when it fails. */
  run: (path: string, method: string, body?: unknown) => Promise<boolean>;
  /** Whether a request is in flight. */
  pending: boolean;
  /** Message of the last failed request, cleared when the next one starts. */
  error: string | null;
}

/** Pending/error state and a request helper shared by the Operator Workbench and platform admin views. */
export function useAdminRequest(): AdminRequest {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = useCallback(async (path: string, method: string, body?: unknown) => {
    setPending(true);
    setError(null);
    try {
      await apiFetch(path, {
        method,
        body: body === undefined ? undefined : JSON.stringify(body),
      });
      return true;
    } catch (err) {
      setError(getErrorMessage(err, 'The change could not be saved.'));
      return false;
    } finally {
      setPending(false);
    }
  }, []);
  return { run, pending, error };
}
