import { useCallback, useEffect, useState } from 'react';
import type { DataTableSort } from '@/components/ui/data-table';
import {
  buildListQuery,
  lastPageOffset,
  LIST_PAGE_SIZE,
  type FilterOp,
  type ListFilter,
} from '@/shared/listQuery';
import type { Page } from '@/shared/types';
import { type PlatformResource, usePlatformResource } from '@/shared/usePlatformResource';

const FILTER_DEBOUNCE_MS = 250;

/** Result of {@link usePlatformList}. */
export interface PlatformList<T> extends PlatformResource<Page<T>> {
  /** Whether another page than the one in `data` is on its way. */
  loading: boolean;
  /** Whether `data` is limited by a filter or search. */
  filtered: boolean;
  sort: DataTableSort | null;
  setSort: (sort: DataTableSort | null) => void;
  /** Column filter values by API field. */
  filters: Record<string, string>;
  setFilter: (field: string, op: FilterOp, value: string) => void;
  setOffset: (offset: number) => void;
}

/**
 * Loads one page of a platform list endpoint, which also sorts and filters it. A new sort, filter
 * or `search` (matched against `name_or_email`) returns to the first page.
 */
export function usePlatformList<T>(path: string, search = ''): PlatformList<T> {
  const [sort, setSort] = useState<DataTableSort | null>(null);
  const [columnFilters, setColumnFilters] = useState<Record<string, ListFilter>>({});
  const [offset, setOffset] = useState(0);

  // Filters are typed, so they reach the API with a delay. Compared as text to skip equal ones.
  const wanted = JSON.stringify(
    [['name_or_email', 'like', search] as const, ...Object.values(columnFilters)].filter(
      ([, , value]) => value.trim(),
    ),
  );
  const [applied, setApplied] = useState(wanted);
  useEffect(() => {
    if (wanted === applied) {
      return;
    }
    const timer = window.setTimeout(() => {
      setApplied(wanted);
      setOffset(0);
    }, FILTER_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [wanted, applied]);

  const filters = JSON.parse(applied) as ListFilter[];
  const query = buildListQuery({ filters, sort, limit: LIST_PAGE_SIZE, offset });
  const resource = usePlatformResource<Page<T>>(`${path}?${query}`);
  const { data, error, reload } = resource;

  const lastOffset = data && data.offset === offset ? lastPageOffset(data) : null;
  useEffect(() => {
    if (lastOffset !== null) {
      setOffset(lastOffset);
    }
  }, [lastOffset]);

  return {
    ...resource,
    loading: data !== null && data.offset !== offset && error === null,
    filtered: filters.length > 0,
    sort,
    setSort: (next) => {
      setSort(next);
      setOffset(0);
    },
    filters: Object.fromEntries(
      Object.entries(columnFilters).map(([field, [, , value]]) => [field, value]),
    ),
    setFilter: useCallback((field, op, value) => {
      setColumnFilters((prev) => ({ ...prev, [field]: [field, op, value] }));
    }, []),
    setOffset: (next) => {
      if (next === offset) {
        // The page failed to load before; try again.
        reload();
      }
      setOffset(next);
    },
  };
}
