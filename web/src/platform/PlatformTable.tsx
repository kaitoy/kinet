import {
  DataTable,
  type DataTableColumnDef,
  type DataTableColumnFilter,
} from '@/components/ui/data-table';
import { ListPager } from '@/components/ui/list-pager';
import { useDelayedPending } from '@/shared/DesignPrimitives';
import type { PlatformList } from '@/shared/usePlatformList';

/** Column of a {@link PlatformTable}. */
export interface PlatformColumn<T>
  extends Omit<DataTableColumnDef<T>, 'sortKey' | 'filterKey'> {
  /** API field to sort by. Omit for a column that cannot be sorted. */
  sortField?: string;
  /** API field that `filter` applies to. */
  filterField?: string;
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
  list: PlatformList<T>;
  columns: readonly PlatformColumn<T>[];
  /** Accessible table name. */
  caption: string;
  /** Shown when the list has no rows at all. */
  emptyMessage: string;
}

/** {@link DataTable} over a page of a platform list, with its loading and empty states and pager. */
export function PlatformTable<T extends { id: string }>({
  list,
  columns,
  caption,
  emptyMessage,
}: PlatformTableProps<T>) {
  const page = list.data;
  const loading = useDelayedPending(page === null && list.error === null);
  const operator = (field: string) =>
    columns.find((column) => column.filterField === field)?.filter?.kind === 'text' ? 'like' : 'eq';

  return (
    <>
      <DataTable
        columns={columns.map((column) => ({
          ...column,
          sortKey: column.sortField,
          filterKey: column.filterField,
        }))}
        rows={page?.items ?? []}
        caption={caption}
        getRowKey={(row) => row.id}
        loading={loading}
        loadingLabel={`Loading ${caption.toLowerCase()}`}
        emptyMessage={
          !page ? '' : list.filtered ? 'No records match the current filters.' : emptyMessage
        }
        sort={list.sort}
        onSortChange={list.setSort}
        filters={list.filters}
        onFilterChange={(field, value) =>
          list.setFilter(field, operator(field), typeof value === 'string' ? value : '')
        }
        containerClassName="max-h-[min(65dvh,42rem)]"
      />
      {page && (
        <ListPager page={page} disabled={list.loading} onOffsetChange={list.setOffset} />
      )}
    </>
  );
}
