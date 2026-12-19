import { useCallback, useEffect, useMemo, useState } from 'react';

const STORAGE_PREFIX = 'kinet.columns.';

type Overrides = Record<string, boolean>;

/** Minimal column metadata needed by {@link useColumnVisibility}. */
export interface VisibilityColumnMeta {
  /** Stable unique identifier for the column (persisted in `localStorage`). */
  id: string;
  /** Visible column header label shown in the column picker. */
  header: string;
  /** Visibility participation mode (`'always'`, `'default'`, or `'optional'`). */
  visibility?: 'always' | 'default' | 'optional';
}

/** Checkbox option rendered inside {@link ColumnPicker}. */
export interface ColumnPickerOption {
  /** Stable column `id`. */
  value: string;
  /** Human-readable column header label. */
  label: string;
}

/** Return value of {@link useColumnVisibility}. */
export interface UseColumnVisibilityResult<T extends VisibilityColumnMeta> {
  /** Filtered list of currently visible columns in declaration order. */
  visibleColumns: T[];
  /** Toggleable column options in declaration order for {@link ColumnPicker}. */
  options: ColumnPickerOption[];
  /** Column `id`s among toggleable columns that are currently visible. */
  selected: string[];
  /** Replaces the set of shown toggleable column `id`s and persists departures. */
  setSelected: (next: string[]) => void;
  /** Resets all stored overrides for `storageKey` back to column defaults. */
  reset: () => void;
  /** Whether any toggleable column currently differs from its declared default. */
  customized: boolean;
}

function isToggleable(column: VisibilityColumnMeta): boolean {
  return column.visibility !== 'always';
}

function isDefaultVisible(column: VisibilityColumnMeta): boolean {
  return column.visibility !== 'optional';
}

function readOverrides(storageKey: string): Overrides {
  if (typeof window === 'undefined') {
    return {};
  }
  try {
    const raw = window.localStorage.getItem(STORAGE_PREFIX + storageKey);
    if (!raw) {
      return {};
    }
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
      return {};
    }
    return Object.fromEntries(
      Object.entries(parsed as Record<string, unknown>).filter(
        ([, value]) => typeof value === 'boolean',
      ),
    ) as Overrides;
  } catch {
    return {};
  }
}

function writeOverrides(storageKey: string, overrides: Overrides): void {
  if (typeof window === 'undefined') {
    return;
  }
  try {
    if (Object.keys(overrides).length === 0) {
      window.localStorage.removeItem(STORAGE_PREFIX + storageKey);
    } else {
      window.localStorage.setItem(STORAGE_PREFIX + storageKey, JSON.stringify(overrides));
    }
  } catch {
    // Ignore storage write errors in restricted browsing modes.
  }
}

/**
 * Manages per-table column visibility with `localStorage` persistence under
 * `kinet.columns.<storageKey>`, storing only departures from each column's
 * declared `visibility` (`'always' | 'default' | 'optional'`).
 */
export function useColumnVisibility<T extends VisibilityColumnMeta>(
  storageKey: string,
  columns: readonly T[],
): UseColumnVisibilityResult<T> {
  const [overrides, setOverrides] = useState<Overrides>(() => readOverrides(storageKey));

  useEffect(() => {
    setOverrides(readOverrides(storageKey));
  }, [storageKey]);

  const columnsKey = columns
    .map((col) => `${col.id}:${col.header}:${col.visibility ?? 'default'}`)
    .join('\0');

  const toggleable = useMemo(
    () => columns.filter(isToggleable),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [columnsKey],
  );

  const isVisible = useCallback(
    (column: VisibilityColumnMeta) =>
      !isToggleable(column) || (overrides[column.id] ?? isDefaultVisible(column)),
    [overrides],
  );

  const visibleColumns = useMemo(
    () => columns.filter(isVisible),
    [columns, isVisible],
  );

  const selected = useMemo(
    () => toggleable.filter(isVisible).map((col) => col.id),
    [toggleable, isVisible],
  );

  const options = useMemo<ColumnPickerOption[]>(
    () => toggleable.map((col) => ({ value: col.id, label: col.header })),
    [toggleable],
  );

  const setSelected = useCallback(
    (next: string[]) => {
      const shown = new Set(next);
      const updated: Overrides = {};
      for (const col of toggleable) {
        const visible = shown.has(col.id);
        if (visible !== isDefaultVisible(col)) {
          updated[col.id] = visible;
        }
      }
      setOverrides(updated);
      writeOverrides(storageKey, updated);
    },
    [toggleable, storageKey],
  );

  const reset = useCallback(() => {
    setOverrides({});
    writeOverrides(storageKey, {});
  }, [storageKey]);

  const customized = toggleable.some((col) => overrides[col.id] !== undefined);

  return { visibleColumns, options, selected, setSelected, reset, customized };
}
