import { ArrowDown, ArrowUp, ChevronDown, Funnel, X } from 'lucide-react';
import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useAnchoredPanel } from '@/lib/useAnchoredPanel';
import { useDialogA11y } from '@/lib/useDialogA11y';
import { cn, fromSelectValue, toSelectValue } from '@/lib/utils';
import { Checkbox } from './checkbox';
import { Input } from './input';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from './select';
import { Separator } from './separator';

/** Single choice rendered in the select variant of {@link TableHeaderMenu}. */
export interface TableHeaderFilterOption {
  /** Visible option label. */
  label: string;
  /** Underlying filter value. */
  value: string;
}

/** Checkbox choice rendered in the multi-select variant of {@link TableHeaderMenu}. */
export interface TableHeaderCheckboxOption {
  /** Visible option label. */
  label: string;
  /** Underlying filter value. */
  value: string;
}

/** Props for {@link TableHeaderMenu}. */
export interface TableHeaderMenuProps {
  /** Column header text serving as trigger label and accessible dialog name. */
  label: string;
  /** Optional `data-testid` applied to the header button (`<testId>-filter` on text input). */
  testId?: string;
  /** Active sort direction on this column, or `null`. Omit when column is not sortable. */
  sortDirection?: 'asc' | 'desc' | null;
  /** Called with the chosen sort direction (or `null` when toggled off). */
  onSortChange?: (direction: 'asc' | 'desc' | null) => void;
  /** Current scalar filter value (`""` when inactive). Omit when not scalar-filterable. */
  filterValue?: string;
  /** Called when the scalar filter changes (debounced for free-text inputs). */
  onFilterChange?: (value: string) => void;
  /** Placeholder text for the free-text filter input. */
  filterPlaceholder?: string;
  /** When provided, renders a Radix {@link Select} instead of a text input. */
  filterOptions?: readonly TableHeaderFilterOption[];
  /** Label for the empty `"All"` option in select filters. Defaults to `"All"`. */
  filterAllLabel?: string;
  /** Selected values for the conjunctive multi-select checkbox filter variant. */
  filterValues?: readonly string[];
  /** Called when the multi-select checkbox filter changes. */
  onFilterValuesChange?: (next: string[]) => void;
  /** Options for the multi-select checkbox filter variant. */
  filterCheckboxOptions?: readonly TableHeaderCheckboxOption[];
}

const PANEL_WIDTH = 228;
const PANEL_MAX_HEIGHT = 380;
const DEBOUNCE_MS = 250;

const MENU_ACTION_CLASSES =
  'flex w-full cursor-pointer items-center gap-2 rounded-[var(--radius-control)] px-2.5 py-1.5 text-start text-xs font-medium text-popover-foreground transition-colors hover:bg-muted focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring';

/**
 * Unified interactive table column header button opening a portaled opaque
 * `role="dialog"` popover with explicit sort actions and a column filter
 * (debounced text input, Radix Select, or conjunctive multi-select checkboxes).
 *
 * A single 16px status indicator is positioned in the header cell's right
 * padding so interactive headers stay compact and labels never shift as sort
 * or filter states change.
 */
export function TableHeaderMenu({
  label,
  testId,
  sortDirection,
  onSortChange,
  filterValue,
  onFilterChange,
  filterPlaceholder,
  filterOptions,
  filterAllLabel = 'All',
  filterValues,
  onFilterValuesChange,
  filterCheckboxOptions,
}: TableHeaderMenuProps) {
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState(filterValue ?? '');
  const panelId = `kinet-table-header-menu-${useId()}`;
  const filterInputId = `${panelId}-input`;

  const sortable = sortDirection !== undefined && Boolean(onSortChange);
  const multi = filterValues !== undefined && Boolean(onFilterValuesChange);
  const filterable = (filterValue !== undefined && Boolean(onFilterChange)) || multi;
  const filterActive = (filterValue ?? '') !== '' || (filterValues?.length ?? 0) > 0;

  const indicatorState = sortDirection
    ? filterActive
      ? 'sort-filter'
      : 'sort'
    : filterActive
      ? 'filter'
      : 'idle';

  useEffect(() => {
    setDraft(filterValue ?? '');
  }, [filterValue]);

  useEffect(() => {
    return () => {
      if (timerRef.current) {
        clearTimeout(timerRef.current);
      }
    };
  }, []);

  const coords = useAnchoredPanel({
    open,
    anchorRef: buttonRef,
    width: PANEL_WIDTH,
    align: 'start',
    preferredMaxHeight: PANEL_MAX_HEIGHT,
  });

  useDialogA11y({
    open,
    onClose: () => setOpen(false),
    anchorRef: buttonRef,
    panelId,
    ready: coords !== null,
  });

  const handleTextChange = useCallback(
    (next: string) => {
      setDraft(next);
      if (timerRef.current) {
        clearTimeout(timerRef.current);
      }
      timerRef.current = setTimeout(() => {
        onFilterChange?.(next);
      }, DEBOUNCE_MS);
    },
    [onFilterChange],
  );

  const handleClearText = useCallback(() => {
    if (timerRef.current) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    setDraft('');
    onFilterChange?.('');
  }, [onFilterChange]);

  const chooseSort = useCallback(
    (direction: 'asc' | 'desc') => {
      onSortChange?.(sortDirection === direction ? null : direction);
      setOpen(false);
    },
    [onSortChange, sortDirection],
  );

  const toggleCheckboxValue = useCallback(
    (optionValue: string, checked: boolean) => {
      const current = new Set(filterValues ?? []);
      if (checked) {
        current.add(optionValue);
      } else {
        current.delete(optionValue);
      }
      onFilterValuesChange?.(Array.from(current));
    },
    [filterValues, onFilterValuesChange],
  );

  return (
    <>
      <button
        ref={buttonRef}
        type="button"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-description={sortable ? 'Sortable' : undefined}
        data-testid={testId}
        onClick={() => setOpen((prev) => !prev)}
        className={cn(
          'group relative flex min-h-6 w-full min-w-0 cursor-pointer items-center rounded-[var(--radius-xs)] py-0.5 ps-1 pe-2.5 text-start font-semibold transition-colors hover:bg-background/60 focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring [@media(pointer:coarse)]:min-h-8',
          sortDirection || filterActive
            ? 'text-primary'
            : 'text-muted-foreground hover:text-foreground',
        )}
      >
        <span className="min-w-0 flex-1 truncate">{label}</span>
        <span
          aria-hidden="true"
          data-header-indicator={indicatorState}
          className="pointer-events-none absolute -end-2 top-1/2 inline-flex size-4 -translate-y-1/2 items-center justify-center"
        >
          {sortDirection === 'asc' ? (
            <ArrowUp className="size-3.5 text-primary" />
          ) : sortDirection === 'desc' ? (
            <ArrowDown className="size-3.5 text-primary" />
          ) : filterActive ? (
            <Funnel className="size-3 text-primary" />
          ) : (
            <ChevronDown className="size-3.5 text-muted-foreground/50 transition-colors group-hover:text-muted-foreground" />
          )}
          {filterActive && (
            <span className="absolute -top-0.5 -end-0.5 size-1.5 rounded-full bg-primary" />
          )}
        </span>
      </button>

      {open &&
        coords &&
        typeof document !== 'undefined' &&
        createPortal(
          <div
            id={panelId}
            role="dialog"
            tabIndex={-1}
            aria-label={`${label} column menu`}
            style={{
              position: 'fixed',
              top: coords.top,
              bottom: coords.bottom,
              left: coords.left,
              width: coords.width,
              maxHeight: coords.maxHeight,
            }}
            className="z-50 flex flex-col overflow-hidden rounded-[var(--radius-panel)] border border-border bg-popover p-2 text-popover-foreground shadow-[var(--surfaces-shadow-dialog)]"
          >
            {sortable && (
              <div className="flex shrink-0 flex-col gap-0.5">
                <button
                  type="button"
                  aria-pressed={sortDirection === 'asc'}
                  onClick={() => chooseSort('asc')}
                  className={cn(
                    MENU_ACTION_CLASSES,
                    sortDirection === 'asc' && 'bg-accent text-accent-foreground',
                  )}
                >
                  <ArrowUp className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                  <span>Sort ascending</span>
                </button>
                <button
                  type="button"
                  aria-pressed={sortDirection === 'desc'}
                  onClick={() => chooseSort('desc')}
                  className={cn(
                    MENU_ACTION_CLASSES,
                    sortDirection === 'desc' && 'bg-accent text-accent-foreground',
                  )}
                >
                  <ArrowDown className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                  <span>Sort descending</span>
                </button>
              </div>
            )}

            {sortable && filterable && <Separator className="my-1.5 shrink-0" />}

            {filterable && (
              <div className="flex min-h-0 flex-1 flex-col gap-1.5">
                <div className="flex items-center justify-between gap-2 px-1">
                  <span className="text-[0.71875rem] font-semibold text-muted-foreground">
                    {multi ? 'Filter (all of)' : 'Filter'}
                  </span>
                  {multi && (filterValues?.length ?? 0) > 0 && (
                    <button
                      type="button"
                      onClick={() => onFilterValuesChange?.([])}
                      className="cursor-pointer rounded-[var(--radius-xs)] px-1.5 py-0.5 text-[0.71875rem] font-medium text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring"
                    >
                      Clear
                    </button>
                  )}
                </div>

                {multi ? (
                  <div className="min-h-0 max-h-56 overflow-y-auto overscroll-contain pe-0.5">
                    {(filterCheckboxOptions?.length ?? 0) === 0 ? (
                      <p className="px-1.5 py-2 text-xs text-muted-foreground">
                        No options available.
                      </p>
                    ) : (
                      <ul className="flex flex-col gap-1">
                        {(filterCheckboxOptions ?? []).map((opt) => {
                          const checked = (filterValues ?? []).includes(opt.value);
                          const itemId = `${panelId}-opt-${opt.value}`;
                          return (
                            <li key={opt.value}>
                              <label
                                htmlFor={itemId}
                                className="flex cursor-pointer items-center gap-2 rounded-[var(--radius-xs)] px-1.5 py-1 text-xs text-popover-foreground transition-colors hover:bg-muted"
                              >
                                <Checkbox
                                  id={itemId}
                                  checked={checked}
                                  onCheckedChange={(state) =>
                                    toggleCheckboxValue(opt.value, state === true)
                                  }
                                />
                                <span className="min-w-0 flex-1 truncate">{opt.label}</span>
                              </label>
                            </li>
                          );
                        })}
                      </ul>
                    )}
                  </div>
                ) : filterOptions ? (
                  <Select
                    value={toSelectValue(filterValue ?? '')}
                    onValueChange={(nextValue) => onFilterChange?.(fromSelectValue(nextValue))}
                  >
                    <SelectTrigger
                      aria-label={`Filter ${label}`}
                      size="compact"
                      className="w-full"
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value={toSelectValue('')}>{filterAllLabel}</SelectItem>
                      {filterOptions.map((opt) => (
                        <SelectItem key={opt.value} value={toSelectValue(opt.value)}>
                          {opt.label}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                ) : (
                  <div className="relative">
                    <Input
                      id={filterInputId}
                      type="text"
                      aria-label={`Filter ${label}`}
                      data-testid={testId ? `${testId}-filter` : undefined}
                      placeholder={filterPlaceholder ?? `Filter ${label.toLowerCase()}...`}
                      value={draft}
                      onChange={(event) => handleTextChange(event.target.value)}
                      className="h-8 pe-7 text-xs [@media(pointer:coarse)]:h-[var(--control-height)]"
                    />
                    {draft && (
                      <button
                        type="button"
                        aria-label={`Clear ${label} filter`}
                        onClick={handleClearText}
                        className="absolute end-1.5 top-1/2 flex size-5 -translate-y-1/2 cursor-pointer items-center justify-center rounded-[var(--radius-xs)] text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring"
                      >
                        <X className="size-3" aria-hidden="true" focusable="false" />
                      </button>
                    )}
                  </div>
                )}
              </div>
            )}
          </div>,
          document.body,
        )}
    </>
  );
}
