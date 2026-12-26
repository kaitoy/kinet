import { useCallback, useState } from 'react';
import { getErrorMessage } from '@/shared/api';

/** Result of {@link useAsyncAction}. */
export interface AsyncAction {
  /** Runs `action`; resolves `false` (and sets `error`, with `fallback` as a last resort) when it fails. */
  run: (action: () => Promise<unknown>, fallback: string) => Promise<boolean>;
  /** Whether an action is in flight. */
  pending: boolean;
  /** Message of the last failed action, cleared when the next one starts. */
  error: string | null;
}

/** Pending/error state for actions the user starts, such as saving a form. */
export function useAsyncAction(): AsyncAction {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = useCallback(async (action: () => Promise<unknown>, fallback: string) => {
    setPending(true);
    setError(null);
    try {
      await action();
      return true;
    } catch (err) {
      setError(getErrorMessage(err, fallback));
      return false;
    } finally {
      setPending(false);
    }
  }, []);
  return { run, pending, error };
}
