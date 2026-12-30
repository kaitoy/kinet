import { useCallback, useEffect, useRef, useState, type Dispatch, type SetStateAction } from 'react';
import { apiFetch } from '@/shared/api';
import {
  buildListQuery,
  lastPageOffset,
  LIST_PAGE_SIZE,
  type ListFilter,
} from '@/shared/listQuery';
import type { Page } from '@/shared/types';
import { getPortalErrorMessage, isAbortError } from './portalFormat';

/** Result of {@link usePortalPage}. */
export interface PortalPage<T> {
  /** Page loaded last, which stays while another one is on its way. */
  page: Page<T> | null;
  setPage: Dispatch<SetStateAction<Page<T> | null>>;
  loading: boolean;
  error: string | null;
  /** Loads the page at an offset. */
  load: (offset: number) => void;
  /** Loads the page requested last again. */
  reload: () => void;
}

const NO_FILTERS: readonly ListFilter[] = [];

/**
 * Loads a portal list endpoint page by page, starting with the first page on mount and whenever
 * `filters` changes. Pass a constant, not an inline array.
 */
export function usePortalPage<T>(
  path: string,
  errorFallback: string,
  filters: readonly ListFilter[] = NO_FILTERS,
): PortalPage<T> {
  const [page, setPage] = useState<Page<T> | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const controllerRef = useRef<AbortController | null>(null);
  const offsetRef = useRef(0);

  const load = useCallback(
    (offset: number) => {
      offsetRef.current = offset;
      controllerRef.current?.abort();
      const controller = new AbortController();
      controllerRef.current = controller;
      setLoading(true);
      setError(null);
      const query = buildListQuery({ filters, limit: LIST_PAGE_SIZE, offset });
      void apiFetch<Page<T>>(`${path}?${query}`, { signal: controller.signal })
        .then((data) => {
          if (controller.signal.aborted) {
            return;
          }
          const lastOffset = lastPageOffset(data);
          if (lastOffset === null) {
            setPage(data);
          } else {
            load(lastOffset);
          }
        })
        .catch((err) => {
          if (!isAbortError(err) && !controller.signal.aborted) {
            setError(getPortalErrorMessage(err, errorFallback));
          }
        })
        .finally(() => {
          if (!controller.signal.aborted) {
            setLoading(false);
          }
        });
    },
    [path, errorFallback, filters],
  );
  const reload = useCallback(() => load(offsetRef.current), [load]);

  useEffect(() => {
    load(0);
    return () => {
      controllerRef.current?.abort();
    };
  }, [load]);

  return { page, setPage, loading, error, load, reload };
}
