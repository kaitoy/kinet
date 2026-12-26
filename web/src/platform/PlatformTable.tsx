import { useState } from 'react';
import {
  DataTable,
  type DataTableColumnDef,
  type DataTableColumnFilter,
  type DataTableFilterValues,
  type DataTableSort,
} from '@/components/ui/data-table';
import { useDelayedPending } from '@/shared/DesignPrimitives';
import type { PlatformResource } from '@/shared/usePlatformResource';

/** Column of a {@link PlatformTable}. */
export interface PlatformColumn<T>
  extends Omit<DataTableColumnDef<T>, 'sortKey' | 'filterKey'> {
  /** Value to sort by, and to filter by without `filterValue`. Omit for a column with neither. */
  value?: (row: T) => string | number;
  /** Value to filter by when it differs from `value`. */
  filterValue?: (row: T) => string;
}

/** Column filter for `is_active`. */
export const ACTIVE_FILTER: DataTableColumnFilter = {
  kind: 'select',
  allLabel: 'All statuses',
  options: [
    { value: 'true', label: 'Active' },
    { value: 'false', label: 'Inactive' },
  ],
};

/** Props for {@link PlatformTable}. */
export interface PlatformTableProps<T> {
  list: PlatformResource<T[]>;
  columns: readonly PlatformColumn<T>[];
  /** Accessible table name. */
  caption: string;
  /** Shown once the list has loaded without rows. */
  emptyMessage: string;
}

function matches<T>(row: T, column: PlatformColumn<T>, wanted: string): boolean {
  const actual = String((column.filterValue ?? column.value)?.(row) ?? '');
  return column.filter?.kind === 'text'
    ? actual.toLowerCase().includes(wanted.trim().toLowerCase())
    : actual === wanted;
}

function compare(a: string | number, b: string | number): number {
  if (typeof a === 'string' && typeof b === 'string') {
    return a.localeCompare(b);
  }
  return a < b ? -1 : a > b ? 1 : 0;
}

/**
 * {@link DataTable} over a platform list, with its loading and empty states. Sorts and filters
 * the loaded rows in the browser.
 */
// ponytail: capped lists only sort and filter the rows they loaded; move both to the API with paging.
export function PlatformTable<T extends { id: string }>({
  list,
  columns,
  caption,
  emptyMessage,
}: PlatformTableProps<T>) {
  const loading = useDelayedPending(list.data === null && list.error === null);
  const [sort, setSort] = useState<DataTableSort | null>(null);
  const [filters, setFilters] = useState<DataTableFilterValues>({});

  const rows = (list.data ?? []).filter((row) =>
    columns.every((column) => {
      const wanted = filters[column.id];
      return typeof wanted !== 'string' || matches(row, column, wanted);
    }),
  );
  const sortValue = columns.find((column) => column.id === sort?.field)?.value;
  if (sort && sortValue) {
    const sign = sort.direction === 'asc' ? 1 : -1;
    rows.sort((a, b) => sign * compare(sortValue(a), sortValue(b)));
  }

  return (
    <DataTable
      columns={columns.map((column) => ({
        ...column,
        sortKey: column.value ? column.id : undefined,
      }))}
      rows={rows}
      caption={caption}
      getRowKey={(row) => row.id}
      loading={loading}
      loadingLabel={`Loading ${caption.toLowerCase()}`}
      emptyMessage={
        list.data?.length ? 'No records match the current filters.' : list.data ? emptyMessage : ''
      }
      sort={sort}
      onSortChange={setSort}
      filters={filters}
      onFilterChange={(key, value) => setFilters((prev) => ({ ...prev, [key]: value }))}
      containerClassName="max-h-[min(65dvh,42rem)]"
    />
  );
}
