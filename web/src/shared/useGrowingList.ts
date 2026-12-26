import { useCallback, useEffect, useRef, useState } from 'react';
import { apiFetch, getErrorMessage } from './api';
import { buildListQuery, LIST_PAGE_SIZE, type ListFilter } from './listQuery';
import type { Page } from './types';

/** Load state of a list that grows page by page. */
export interface GrowingListStatus {
  /** Number of rows on the server, loaded or not. */
  total: number;
  hasMore: boolean;
  loading: boolean;
  /** Why the last page failed to load; `loadMore` tries it again. */
  error: string | null;
  loadMore: () => void;
}

/** Result of {@link useGrowingList}. */
export interface GrowingList<T> extends GrowingListStatus {
  /** Loaded rows, oldest first. */
  items: T[];
  /** Adds a row that was just created, unless `path` has changed since. */
  append: (item: T) => void;
}

/** Options of {@link useGrowingList}. */
export interface GrowingListOptions<T> {
  /** Loads the newest page first and puts older rows before it. */
  newestFirst?: boolean;
  filters?: readonly ListFilter[];
  /** Completes the rows of a page before they are shown. */
  enrich?: (items: T[], signal: AbortSignal) => Promise<T[]>;
  /** Starts over with the first page whenever it changes. */
  reloadKey?: number;
}

interface ListState<T> {
  path: string | null;
  items: T[];
  /** Whether the first page has arrived; until then `items` holds only appended rows. */
  loaded: boolean;
  /** Rows on the server when last counted. */
  total: number;
  /** Offset of the next page. */
  next: number;
  loading: boolean;
  error: string | null;
}

/**
 * Loads a list endpoint sorted by `created_at`, one page now and another per `loadMore`. A new
 * `path` or `reloadKey` starts over, and a `null` path loads nothing.
 */
export function useGrowingList<T extends { id: string; created_at: string }>(
  path: string | null,
  options: GrowingListOptions<T> = {},
): GrowingList<T> {
  const fresh: ListState<T> = {
    path,
    items: [],
    loaded: false,
    total: 0,
    next: 0,
    loading: path !== null,
    error: null,
  };
  const [stored, setStored] = useState(fresh);
  // Rows of another path must not show up, not even until the effect below has run.
  const state = stored.path === path ? stored : fresh;
  const optionsRef = useRef(options);
  optionsRef.current = options;
  const controllerRef = useRef<AbortController | null>(null);

  const load = useCallback(
    async (offset: number, knownTotal: number) => {
      controllerRef.current?.abort();
      if (path === null) {
        return;
      }
      const controller = new AbortController();
      controllerRef.current = controller;
      const { newestFirst = false, filters, enrich } = optionsRef.current;
      const update = (change: (prev: ListState<T>) => Partial<ListState<T>>) => {
        if (!controller.signal.aborted) {
          setStored((prev) => (prev.path === path ? { ...prev, ...change(prev) } : prev));
        }
      };
      update(() => ({ loading: true, error: null }));
      try {
        const fetchPage = (from: number) => {
          const query = buildListQuery({
            filters,
            sort: { field: 'created_at', direction: newestFirst ? 'desc' : 'asc' },
            limit: LIST_PAGE_SIZE,
            offset: from,
          });
          return apiFetch<Page<T>>(`${path}?${query}`, { signal: controller.signal });
        };
        let start = offset;
        let known = knownTotal;
        let page = await fetchPage(start);
        // Deleted rows move the unloaded ones forward: step back so that none is skipped.
        // ponytail: a deletion offset by a new row goes unnoticed; that needs cursor paging.
        while (start > 0 && page.total < known) {
          start = Math.max(0, start - (known - page.total));
          known = page.total;
          page = await fetchPage(start);
        }
        const rows = enrich ? await enrich(page.items, controller.signal) : page.items;
        update((prev) => {
          // Pages overlap when rows are created or deleted meanwhile, so one may arrive twice.
          const shown = new Set(prev.items.map((item) => item.id));
          const added = rows.filter((item) => !shown.has(item.id));
          const items = newestFirst
            ? [...added.reverse(), ...prev.items]
            : [...prev.items, ...added];
          // Appended rows may belong after the ones that arrive now.
          items.sort((a, b) => Date.parse(a.created_at) - Date.parse(b.created_at));
          return {
            items,
            loaded: true,
            total: page.total,
            next: start + page.items.length,
            loading: false,
          };
        });
      } catch (err) {
        update(() => ({
          loading: false,
          error: getErrorMessage(err, 'The list could not be loaded.'),
        }));
      }
    },
    [path],
  );

  useEffect(() => {
    setStored(fresh);
    void load(0, 0);
    return () => controllerRef.current?.abort();
  }, [path, load, options.reloadKey]);

  return {
    items: state.items,
    total: Math.max(state.total, state.items.length),
    hasMore: state.next < state.total,
    loading: state.loading,
    error: state.error,
    loadMore: () => void load(state.next, state.total),
    append: useCallback(
      (item: T) =>
        setStored((prev) => {
          if (prev.path !== path || prev.items.some((shown) => shown.id === item.id)) {
            return prev;
          }
          const items = [...prev.items, item];
          if (!prev.loaded) {
            return { ...prev, items };
          }
          // The row precedes the unloaded ones, or follows them when the oldest load first.
          const precedes = optionsRef.current.newestFirst || prev.next >= prev.total;
          return {
            ...prev,
            items,
            total: prev.total + 1,
            next: precedes ? prev.next + 1 : prev.next,
          };
        }),
      [path],
    ),
  };
}
