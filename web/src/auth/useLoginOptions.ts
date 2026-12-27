import { useEffect, useState } from 'react';
import { apiFetch } from '@/shared/api';
import type { LoginOptionsResponse } from '@/shared/types';

const NO_OPTIONS: LoginOptionsResponse = { tenant: null, signup: false };

/**
 * Loads the sign-in options of this address: `null` until they are known. A failed load counts as
 * no options, since the server applies the subdomain on sign-in either way.
 */
export function useLoginOptions(): LoginOptionsResponse | null {
  const [options, setOptions] = useState<LoginOptionsResponse | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    apiFetch<LoginOptionsResponse>('/api/v1/auth/login-options', { signal: controller.signal })
      .then((loaded) => setOptions(loaded ?? NO_OPTIONS))
      .catch(() => {
        if (!controller.signal.aborted) {
          setOptions(NO_OPTIONS);
        }
      });
    return () => controller.abort();
  }, []);

  return options;
}
