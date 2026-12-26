import { useCallback } from 'react';
import { apiFetch } from '@/shared/api';
import { useAsyncAction } from '@/shared/useAsyncAction';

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
  const { run: runAction, pending, error } = useAsyncAction();
  const run = useCallback(
    (path: string, method: string, body?: unknown) =>
      runAction(
        () =>
          apiFetch(path, {
            method,
            body: body === undefined ? undefined : JSON.stringify(body),
          }),
        'The change could not be saved.',
      ),
    [runAction],
  );
  return { run, pending, error };
}
