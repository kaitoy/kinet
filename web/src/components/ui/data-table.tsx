import { observeElementRect, useVirtualizer } from '@tanstack/react-virtual';
import {
  type MutableRefObject,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from 'react';
import type { VisibilityColumnMeta } from '@/lib/useColumnVisibility';
import { cn } from '@/lib/utils';
import { Skeleton } from './skeleton';
import {
  type TableHeaderCheckboxOption,
  type TableHeaderFilterOption,
  TableHeaderMenu,
} from './table-header-menu';
import { TooltipProvider } from './tooltip';
import { TruncatedCell } from './truncated-cell';

/** Active sort specification for {@link DataTable}. */
export interface DataTableSort {
  /** Sort key matching a column's `sortKey`. */
  field: string;
  /** Active sort direction. */
  direction: 'asc' | 'desc';
}

/** Column filter value map keyed by column `filterKey` (or `id`). */
export type DataTableFilterValues = Record<string, string | string[] | undefined>;

/** Filter specification attached to a {@link DataTableColumnDef}. */
export type DataTableColumnFilter =
  | {
      kind: 'text';
      placeholder?: string;
    }
  | {
      kind: 'select';
      options: readonly TableHeaderFilterOption[];
      allLabel?: string;
    }
  | {
      kind: 'multi_select';
      options: readonly TableHeaderCheckboxOption[];
    };

/** Definition of a single {@link DataTable} column. */
export interface DataTableColumnDef<T> extends VisibilityColumnMeta {
  /** Stable unique identifier used for column widths, visibility persistence, and default filter key. */
  id: string;
  /** Visible column header label. */
  header: string;
  /** Renders the body cell content for a row. */
  cell: (row: T) => ReactNode;
  /** Optional class names merged onto each body `<td>`. */
  className?: string;
  /** Optional class names merged onto the header `<th>`. */
  headerClassName?: string;
  /**
   * Disables the default {@link TruncatedCell} wrapper and prevents auto-fit
   * from shrinking this column (unless `shrinkable` is also set).
   */
  noTruncate?: boolean;
  /** Allows auto-fit to shrink a `noTruncate` column that handles its own overflow. */
  shrinkable?: boolean;
  /** Explicit initial width in pixels; when omitted, natural width is measured from DOM. */
  width?: number;
  /** Sort key emitted to `onSortChange`. Omit for non-sortable columns. */
  sortKey?: string;
  /** Column filter key read from `filters` and emitted to `onFilterChange`. Defaults to `id`. */
  filterKey?: string;
  /** Column filter control rendered inside {@link TableHeaderMenu}. */
  filter?: DataTableColumnFilter;
  /** Column picker participation (`'always'`, `'default'`, or `'optional'`). Defaults to `'default'`. */
  visibility?: 'always' | 'default' | 'optional';
}

/** Shared select filter options for boolean columns (`Yes` / `No`). */
export const BOOL_FILTER_OPTIONS: readonly TableHeaderFilterOption[] = [
  { label: 'Yes', value: 'true' },
  { label: 'No', value: 'false' },
];

/**
 * Formats a boolean cell cleanly as a checkmark (`✓`) for `true`, em dash (`—`)
 * for `false`, and empty em dash (`—`) when null/undefined.
 */
export function boolCell(value: boolean | null | undefined): string {
  if (value === true) {
    return '✓';
  }
  return '—';
}

/** Props for {@link DataTable}. */
export interface DataTableProps<T> {
  /** Visible columns to render in display order. */
  columns: readonly DataTableColumnDef<T>[];
  /** Data rows to render. */
  rows: readonly T[];
  /** Accessible table caption text (rendered as `sr-only` `<caption>` and linked via `aria-labelledby`). */
  caption: string;
  /** Extracts a stable unique key for each row. */
  getRowKey: (row: T) => string;
  /** Whether the table is loading initial data (renders column-aligned skeleton rows). */
  loading?: boolean;
  /** Accessible loading label announced via `role="status"` while `loading` is true. */
  loadingLabel?: string;
  /** Number of skeleton placeholder rows shown while `loading`. Defaults to `5`. */
  skeletonRows?: number;
  /** Message displayed when `rows` is empty and not loading. */
  emptyMessage?: string;
  /** Active sort directive (controlled). */
  sort?: DataTableSort | null;
  /** Called when the user selects or clears a column sort. */
  onSortChange?: (next: DataTableSort | null) => void;
  /** Active per-column filter values keyed by `col.filterKey ?? col.id`. */
  filters?: DataTableFilterValues;
  /** Called when a column filter value changes (or is cleared via `undefined`). */
  onFilterChange?: (filterKey: string, value: string | string[] | undefined) => void;
  /** Row key currently selected or highlighted (e.g. via click or `j`/`k`). */
  selectedRowKey?: string | null;
  /** Called when a user clicks a non-interactive area of a row. */
  onRowClick?: (row: T) => void;
  /** Optional extra classes merged onto each `<tr>`. */
  rowClassName?: (row: T, isSelected: boolean) => string | undefined | false;
  /** Enables `@tanstack/react-virtual` row virtualization using spacer `<tr>` rows inside `<tbody>`. */
  virtualize?: boolean;
  /** Estimated row height in pixels when `virtualize` is true. Defaults to `40`. */
  estimatedRowHeight?: number;
  /** Optional ref populated with a `scrollToIndex(index)` helper when `virtualize` is true. */
  scrollToIndexRef?: MutableRefObject<((index: number) => void) | null>;
  /**
   * Number of all matching rows when `rows` holds only the first part of them.
   * Used for `aria-rowcount` and sort announcements.
   */
  totalRows?: number;
  /**
   * Called when `virtualize` is true and the rendered rows come close to the end of `rows`, so the
   * caller can load more. May be called repeatedly; the caller ignores calls it does not need.
   */
  onEndReached?: () => void;
  /** Optional class names merged onto the scrollable table region container. */
  containerClassName?: string;
  /** Optional class names merged onto the `<table>` element. */
  tableClassName?: string;
}

const SKELETON_WIDTHS = ['w-24', 'w-32', 'w-20', 'w-28', 'w-16'];
const MIN_WIDTH = 60;
/** Distance from the last row, in rows, at which `onEndReached` fires. */
const END_REACHED_THRESHOLD = 200;
/** Horizontal padding of a header cell (`px-3.5` = 14px * 2). */
const TH_PADDING_X = 28;
/** Clearance for the right-edge resize strip. */
const RESIZE_HANDLE_ALLOWANCE = 2;
/** Interactive header button horizontal chrome (`ps-1` 4px + `pe-2.5` 10px). */
const TRIGGER_ALLOWANCE = 14;

function widthCeiling(widths: number[], budget: number): number {
  const ascending = [...widths].sort((a, b) => a - b);
  let remaining = budget;
  for (let i = 0; i < ascending.length; i++) {
    const ceiling = remaining / (ascending.length - i);
    if (ceiling <= ascending[i]) {
      return ceiling;
    }
    remaining -= ascending[i];
  }
  return remaining;
}

function isInteractiveClickTarget(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) {
    return false;
  }
  return Boolean(
    target.closest('button, a, input, select, textarea, [role="button"], [role="checkbox"]'),
  );
}

function hasColumnControls<T>(
  col: DataTableColumnDef<T>,
  onSortChange?: (next: DataTableSort | null) => void,
  onFilterChange?: (filterKey: string, value: string | string[] | undefined) => void,
) {
  const sortable = Boolean(col.sortKey && onSortChange);
  const filterable = Boolean(col.filter && onFilterChange);
  return {
    sortable,
    filterable,
    interactive: sortable || filterable,
  };
}

/**
 * Water-filling column width fitter: ensures every column meets its `headerMin`
 * (so headers never ellipsize) and `MIN_WIDTH` floor, then caps only the widest
 * flexible columns when the total exceeds `available` width.
 */
export function fitColumnWidths<T>(
  columns: readonly DataTableColumnDef<T>[],
  natural: Record<string, number>,
  available: number,
  headerMin?: Record<string, number>,
): Record<string, number> {
  if (!available || available <= 0) {
    return natural;
  }

  const floorOf = (col: DataTableColumnDef<T>) => Math.max(MIN_WIDTH, headerMin?.[col.id] ?? 0);

  const fitted: Record<string, number> = { ...natural };
  for (const col of columns) {
    if (col.width !== undefined) {
      fitted[col.id] = col.width;
      continue;
    }
    fitted[col.id] = Math.max(natural[col.id] ?? 0, floorOf(col));
  }

  const total = columns.reduce((sum, col) => sum + (fitted[col.id] ?? 0), 0);
  if (total <= available) {
    return fitted;
  }

  const flexible = columns.filter(
    (col) => (!col.noTruncate || col.shrinkable) && col.width === undefined,
  );
  if (flexible.length === 0) {
    return fitted;
  }

  const flexibleWidths = flexible.map((col) => fitted[col.id] ?? 0);
  const fixedTotal = total - flexibleWidths.reduce((sum, w) => sum + w, 0);
  const budget = available - fixedTotal;
  const ceiling = widthCeiling(flexibleWidths, budget);

  for (const col of flexible) {
    const nextWidth = Math.min(fitted[col.id] ?? 0, ceiling);
    fitted[col.id] = Math.max(floorOf(col), Math.floor(nextWidth));
  }

  return fitted;
}

/**
 * Unified semantic data table supporting sticky headers, per-column sort &
 * filter menus, automatic water-filling column sizing, drag column resizing,
 * single-line overflow tooltips, and optional row virtualization.
 */
export function DataTable<T>({
  columns,
  rows,
  caption,
  getRowKey,
  loading = false,
  loadingLabel = 'Loading table data',
  skeletonRows = 5,
  emptyMessage = 'No records match the current filters.',
  sort = null,
  onSortChange,
  filters,
  onFilterChange,
  selectedRowKey = null,
  onRowClick,
  rowClassName,
  virtualize = false,
  estimatedRowHeight = 40,
  scrollToIndexRef,
  totalRows,
  onEndReached,
  containerClassName,
  tableClassName,
}: DataTableProps<T>) {
  const captionId = useId();
  const wrapperRef = useRef<HTMLDivElement | null>(null);
  const thRefs = useRef(new Map<string, HTMLTableCellElement>());
  const sizerRefs = useRef(new Map<string, HTMLSpanElement>());
  const naturalRef = useRef<Record<string, number> | null>(null);
  const naturalCacheRef = useRef<Record<string, number>>({});
  const headerMinRef = useRef<Record<string, number> | null>(null);
  const manualRef = useRef(false);
  const columnsRef = useRef(columns);
  columnsRef.current = columns;

  const [widths, setWidths] = useState<Record<string, number> | null>(null);
  const [sortAnnouncement, setSortAnnouncement] = useState('');

  const columnsKey = columns.map((col) => col.id).join('\0');

  // Reset layout whenever the visible column set changes while retaining natural width cache.
  useEffect(() => {
    naturalRef.current = null;
    headerMinRef.current = null;
    manualRef.current = false;
    setWidths(null);
  }, [columnsKey]);

  // Drop any sort or column filter targeting a column that is no longer visible.
  useEffect(() => {
    const current = columnsRef.current;
    if (onSortChange && sort && !current.some((col) => col.sortKey === sort.field)) {
      onSortChange(null);
    }
    if (onFilterChange && filters) {
      for (const [key, value] of Object.entries(filters)) {
        const isActive = Array.isArray(value)
          ? value.length > 0
          : typeof value === 'string' && value.length > 0;
        if (!isActive) {
          continue;
        }
        const stillVisible = current.some(
          (col) => col.filter && (col.filterKey ?? col.id) === key,
        );
        if (!stillVisible) {
          onFilterChange(key, undefined);
        }
      }
    }
  }, [columnsKey, sort, filters, onSortChange, onFilterChange]);

  // Measure natural column widths once real rows paint, then fit to available container width.
  useEffect(() => {
    if (widths || loading || rows.length === 0) {
      return;
    }
    const cache = naturalCacheRef.current;
    const measured: Record<string, number> = {};
    const headerMin: Record<string, number> = {};
    for (const col of columns) {
      if (col.width !== undefined) {
        measured[col.id] = col.width;
      } else if (cache[col.id] !== undefined) {
        measured[col.id] = cache[col.id];
      } else {
        const el = thRefs.current.get(col.id);
        if (el && el.offsetWidth > 0) {
          measured[col.id] = el.offsetWidth;
        }
      }
      const { interactive } = hasColumnControls(col, onSortChange, onFilterChange);
      const sizerWidth = Math.ceil(sizerRefs.current.get(col.id)?.offsetWidth ?? 0);
      headerMin[col.id] =
        sizerWidth + TH_PADDING_X + RESIZE_HANDLE_ALLOWANCE + (interactive ? TRIGGER_ALLOWANCE : 0);
    }

    if (columns.some((col) => measured[col.id] === undefined)) {
      return;
    }

    naturalCacheRef.current = { ...cache, ...measured };
    naturalRef.current = measured;
    headerMinRef.current = headerMin;
    const available = wrapperRef.current?.clientWidth ?? 0;
    if (available > 0) {
      setWidths(fitColumnWidths(columns, measured, available, headerMin));
    }
  }, [columns, widths, loading, rows.length, onSortChange, onFilterChange]);

  // Refit columns whenever the scroll container resizes (until manually dragged).
  useEffect(() => {
    const el = wrapperRef.current;
    if (!el || typeof ResizeObserver === 'undefined') {
      return;
    }
    const observer = new ResizeObserver(() => {
      const natural = naturalRef.current;
      if (!natural || manualRef.current || el.clientWidth <= 0) {
        return;
      }
      setWidths(
        fitColumnWidths(
          columnsRef.current,
          natural,
          el.clientWidth,
          headerMinRef.current ?? undefined,
        ),
      );
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const startResize = useCallback(
    (colId: string, event: ReactPointerEvent<HTMLSpanElement>) => {
      event.preventDefault();
      event.stopPropagation();
      manualRef.current = true;
      const startX = event.clientX;
      const startW = thRefs.current.get(colId)?.offsetWidth ?? widths?.[colId] ?? MIN_WIDTH;
      const floor = Math.max(MIN_WIDTH, headerMinRef.current?.[colId] ?? 0);

      // Snapshot every column's current width so unresized siblings keep their widths when switching to manual mode.
      const baseWidths: Record<string, number> = {};
      for (const col of columnsRef.current) {
        baseWidths[col.id] =
          widths?.[col.id] ?? thRefs.current.get(col.id)?.offsetWidth ?? col.width ?? MIN_WIDTH;
      }

      const onMove = (moveEvent: PointerEvent) => {
        const nextWidth = Math.max(floor, Math.round(startW + (moveEvent.clientX - startX)));
        setWidths((prev) => ({ ...(prev ?? baseWidths), [colId]: nextWidth }));
      };
      const onUp = () => {
        window.removeEventListener('pointermove', onMove);
        window.removeEventListener('pointerup', onUp);
      };
      window.addEventListener('pointermove', onMove);
      window.addEventListener('pointerup', onUp);
    },
    [widths],
  );

  const announcedRowCount = totalRows ?? rows.length;
  const handleColumnSort = useCallback(
    (col: DataTableColumnDef<T>, direction: 'asc' | 'desc' | null) => {
      if (!onSortChange || !col.sortKey) {
        return;
      }
      onSortChange(direction ? { field: col.sortKey, direction } : null);
      if (direction) {
        setSortAnnouncement(
          `Sorted by ${col.header}, ${direction === 'asc' ? 'ascending' : 'descending'}, ${announcedRowCount} ${announcedRowCount === 1 ? 'row' : 'rows'}`,
        );
      } else {
        setSortAnnouncement(`Cleared sort on ${col.header}`);
      }
    },
    [announcedRowCount, onSortChange],
  );

  const virtualizer = useVirtualizer({
    count: virtualize ? rows.length : 0,
    getScrollElement: () => wrapperRef.current,
    estimateSize: () => estimatedRowHeight,
    getItemKey: (index) => {
      const row = rows[index];
      return row ? getRowKey(row) : index;
    },
    overscan: 10,
    initialRect: { width: 960, height: 640 },
    observeElementRect: (instance, cb) =>
      observeElementRect(instance, (rect) => {
        const isJsdom =
          typeof navigator !== 'undefined' && /jsdom/i.test(navigator.userAgent);
        const effectiveRect =
          rect.height === 0 &&
          rect.width === 0 &&
          (typeof ResizeObserver === 'undefined' || isJsdom)
            ? { width: 960, height: 640 }
            : rect;
        cb(effectiveRect);
      }),
  });

  useEffect(() => {
    if (!scrollToIndexRef) {
      return;
    }
    if (!virtualize) {
      scrollToIndexRef.current = null;
      return;
    }
    scrollToIndexRef.current = (index: number) => {
      virtualizer.scrollToIndex(index, { align: 'auto' });
    };
    return () => {
      scrollToIndexRef.current = null;
    };
  }, [scrollToIndexRef, virtualize, virtualizer]);

  const virtualItems = virtualize ? virtualizer.getVirtualItems() : [];
  const lastVirtualIndex = virtualItems[virtualItems.length - 1]?.index;
  useEffect(() => {
    if (lastVirtualIndex !== undefined && lastVirtualIndex >= rows.length - END_REACHED_THRESHOLD) {
      onEndReached?.();
    }
  }, [lastVirtualIndex, onEndReached, rows.length]);

  const totalVirtualHeight = virtualize ? virtualizer.getTotalSize() : 0;
  const paddingTop = virtualize && virtualItems.length > 0 ? virtualItems[0].start : 0;
  const paddingBottom =
    virtualize && virtualItems.length > 0
      ? Math.max(0, totalVirtualHeight - virtualItems[virtualItems.length - 1].end)
      : 0;

  const renderedEntries = useMemo<Array<{ row: T; index: number }>>(() => {
    if (virtualize) {
      const list: Array<{ row: T; index: number }> = [];
      for (const item of virtualItems) {
        if (item.index >= 0 && item.index < rows.length) {
          list.push({ row: rows[item.index], index: item.index });
        }
      }
      return list;
    }
    return rows.map((row, index) => ({ row, index }));
  }, [rows, virtualItems, virtualize]);

  const colSpan = Math.max(1, columns.length);

  return (
    <TooltipProvider delayDuration={200}>
      <div
        ref={wrapperRef}
        tabIndex={0}
        role="region"
        aria-labelledby={captionId}
        className={cn(
          'relative min-h-0 w-full overflow-auto overscroll-contain [scrollbar-gutter:stable] focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-inset focus-visible:ring-ring',
          containerClassName,
        )}
      >
        <div
          role={sortAnnouncement ? 'status' : undefined}
          aria-live="polite"
          aria-atomic="true"
          className="sr-only"
        >
          {sortAnnouncement}
        </div>
        {loading && (
          <div role="status" aria-busy="true" aria-label={loadingLabel} className="sr-only">
            {loadingLabel}...
          </div>
        )}

        <table
          data-slot="data-table"
          aria-rowcount={totalRows === undefined ? undefined : totalRows + 1}
          className={cn(
            'w-full border-separate border-spacing-0 text-[0.8125rem] leading-[1.3846]',
            widths ? 'table-fixed' : 'table-auto',
            tableClassName,
          )}
        >
          <caption id={captionId} className="sr-only">
            {caption}
          </caption>

          <colgroup>
            {columns.map((col) => (
              <col
                key={col.id}
                style={
                  widths && widths[col.id] !== undefined
                    ? { width: `${widths[col.id]}px` }
                    : col.width !== undefined
                      ? { width: `${col.width}px` }
                      : undefined
                }
              />
            ))}
          </colgroup>

          <thead className="sticky top-0 z-10 bg-muted">
            <tr>
              {columns.map((col) => {
                const { sortable, filterable, interactive } = hasColumnControls(
                  col,
                  onSortChange,
                  onFilterChange,
                );
                const filterKey = col.filterKey ?? col.id;
                const direction: 'asc' | 'desc' | null =
                  sortable && sort !== null && sort.field === col.sortKey ? sort.direction : null;
                const ariaSort =
                  direction === 'asc'
                    ? 'ascending'
                    : direction === 'desc'
                      ? 'descending'
                      : undefined;
                const rawFilterVal = filters?.[filterKey];
                const isMulti = col.filter?.kind === 'multi_select';
                const scalarFilterVal =
                  typeof rawFilterVal === 'string' ? rawFilterVal : '';
                const multiFilterVal = Array.isArray(rawFilterVal) ? rawFilterVal : [];

                return (
                  <th
                    key={col.id}
                    scope="col"
                    aria-sort={ariaSort}
                    ref={(el) => {
                      if (el) {
                        thRefs.current.set(col.id, el);
                      } else {
                        thRefs.current.delete(col.id);
                      }
                    }}
                    className={cn(
                      'relative h-9 border-b border-border bg-muted px-3.5 text-start align-middle text-xs font-semibold whitespace-nowrap text-muted-foreground [&:not(:last-child)]:border-e [&:not(:last-child)]:border-e-border/70',
                      col.headerClassName,
                    )}
                  >
                    {interactive ? (
                      <TableHeaderMenu
                        label={col.header}
                        testId={`data-table-header-${col.id}`}
                        sortDirection={sortable ? direction : undefined}
                        onSortChange={
                          sortable ? (dir) => handleColumnSort(col, dir) : undefined
                        }
                        filterValue={
                          filterable && !isMulti ? scalarFilterVal : undefined
                        }
                        onFilterChange={
                          filterable && !isMulti
                            ? (nextVal) =>
                                onFilterChange?.(filterKey, nextVal || undefined)
                            : undefined
                        }
                        filterPlaceholder={
                          col.filter?.kind === 'text' ? col.filter.placeholder : undefined
                        }
                        filterOptions={
                          col.filter?.kind === 'select' ? col.filter.options : undefined
                        }
                        filterAllLabel={
                          col.filter?.kind === 'select' ? col.filter.allLabel : undefined
                        }
                        filterValues={filterable && isMulti ? multiFilterVal : undefined}
                        onFilterValuesChange={
                          filterable && isMulti
                            ? (nextVals) =>
                                onFilterChange?.(
                                  filterKey,
                                  nextVals.length > 0 ? nextVals : undefined,
                                )
                            : undefined
                        }
                        filterCheckboxOptions={
                          col.filter?.kind === 'multi_select'
                            ? col.filter.options
                            : undefined
                        }
                      />
                    ) : (
                      <span className="block truncate">{col.header}</span>
                    )}

                    <span
                      aria-hidden="true"
                      data-header-sizer="true"
                      data-label={col.header}
                      ref={(el) => {
                        if (el) {
                          sizerRefs.current.set(col.id, el);
                        } else {
                          sizerRefs.current.delete(col.id);
                        }
                      }}
                      className="pointer-events-none invisible absolute top-0 start-0 inline-block whitespace-nowrap before:content-[attr(data-label)]"
                    />

                    <span
                      aria-hidden="true"
                      data-resize-handle="true"
                      onPointerDown={(event) => startResize(col.id, event)}
                      className="absolute top-0 end-0 z-10 h-full w-1.5 cursor-col-resize touch-none select-none transition-colors hover:bg-primary/40"
                    />
                  </th>
                );
              })}
            </tr>
          </thead>

          <tbody className="[&_tr:not(:last-child)>td]:border-b [&_tr:not(:last-child)>th]:border-b [&_tr>*]:border-border">
            {loading ? (
              Array.from({ length: skeletonRows }, (_, rowIndex) => (
                <tr key={`skeleton-${rowIndex}`} aria-hidden="true">
                  {columns.map((col, colIndex) => (
                    <td
                      key={col.id}
                      className="h-10 px-3.5 py-2 align-middle [&:not(:last-child)]:border-e [&:not(:last-child)]:border-e-border/50"
                    >
                      <Skeleton
                        className={cn(
                          'h-3.5',
                          SKELETON_WIDTHS[colIndex % SKELETON_WIDTHS.length],
                        )}
                      />
                    </td>
                  ))}
                </tr>
              ))
            ) : rows.length === 0 ? (
              <tr>
                <td
                  colSpan={colSpan}
                  className="px-4 py-10 text-center text-sm text-muted-foreground"
                >
                  {emptyMessage}
                </td>
              </tr>
            ) : (
              <>
                {paddingTop > 0 && (
                  <tr aria-hidden="true" data-virtual-spacer="top">
                    <td
                      colSpan={colSpan}
                      style={{ height: `${paddingTop}px`, padding: 0, border: 0 }}
                    />
                  </tr>
                )}

                {renderedEntries.map(({ row, index }) => {
                  const key = getRowKey(row);
                  const isSelected = selectedRowKey === key;

                  return (
                    <tr
                      key={key}
                      data-index={index}
                      aria-rowindex={totalRows === undefined ? undefined : index + 2}
                      data-row-key={key}
                      data-testid="data-table-row"
                      data-state={isSelected ? 'selected' : undefined}
                      onClick={
                        onRowClick
                          ? (event) => {
                              // React bubbles clicks from portaled overlays (e.g. a cell's
                              // Select options) through the row; only real row clicks count.
                              if (
                                !(event.target instanceof Node) ||
                                !event.currentTarget.contains(event.target) ||
                                isInteractiveClickTarget(event.target)
                              ) {
                                return;
                              }
                              onRowClick(row);
                            }
                          : undefined
                      }
                      className={cn(
                        'transition-colors duration-[var(--motion-duration-fast)] even:bg-muted/25 hover:bg-muted/70',
                        onRowClick && 'cursor-pointer',
                        isSelected && 'bg-accent/50! hover:bg-accent/60!',
                        rowClassName?.(row, isSelected),
                      )}
                    >
                      {columns.map((col, colIndex) => (
                        <td
                          key={col.id}
                          className={cn(
                            'h-10 overflow-hidden px-3.5 py-1.5 align-middle whitespace-nowrap [@media(pointer:coarse)]:h-11 [&:not(:last-child)]:border-e [&:not(:last-child)]:border-e-border/50',
                            colIndex === 0 &&
                              selectedRowKey !== null &&
                              (isSelected
                                ? 'border-s-[3px] border-s-primary! forced-colors:border-s-[Highlight]!'
                                : 'border-s-[3px] border-s-transparent!'),
                            col.className,
                          )}
                        >
                          {col.noTruncate ? (
                            col.cell(row)
                          ) : (
                            <TruncatedCell>{col.cell(row)}</TruncatedCell>
                          )}
                        </td>
                      ))}
                    </tr>
                  );
                })}

                {paddingBottom > 0 && (
                  <tr aria-hidden="true" data-virtual-spacer="bottom">
                    <td
                      colSpan={colSpan}
                      style={{ height: `${paddingBottom}px`, padding: 0, border: 0 }}
                    />
                  </tr>
                )}
              </>
            )}
          </tbody>
        </table>
      </div>
    </TooltipProvider>
  );
}
