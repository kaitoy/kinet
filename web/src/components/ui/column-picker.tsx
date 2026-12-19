import { Columns3, RotateCcw } from 'lucide-react';
import { useId, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useAnchoredPanel } from '@/lib/useAnchoredPanel';
import type { ColumnPickerOption } from '@/lib/useColumnVisibility';
import { useDialogA11y } from '@/lib/useDialogA11y';
import { cn } from '@/lib/utils';
import { Button } from './button';
import { Checkbox } from './checkbox';
import { Separator } from './separator';

/** Props for {@link ColumnPicker}. */
export interface ColumnPickerProps {
  /** One option per toggleable column in declaration order (from `useColumnVisibility`). */
  options: readonly ColumnPickerOption[];
  /** Currently visible toggleable column IDs. */
  value: readonly string[];
  /** Called with the next array of visible toggleable column IDs. */
  onChange: (next: string[]) => void;
  /** Restores the table's declared default visible columns. */
  onReset: () => void;
  /** Whether the current selection differs from the declared defaults. */
  customized: boolean;
  /** Optional button label override (defaults to `"Columns"`). */
  label?: string;
}

const GRID_THRESHOLD = 8;
const NARROW_WIDTH = 228;
const WIDE_WIDTH = 400;
const GRID_MIN_WIDTH = 340;
const MAX_PANEL_HEIGHT = 420;

/**
 * Toolbar button and portaled `role="dialog"` panel letting users toggle
 * visible table columns (`Show all` / `Hide all` / `Reset to default`),
 * widening to a 2-column grid when more than 8 toggleable columns exist.
 */
export function ColumnPicker({
  options,
  value,
  onChange,
  onReset,
  customized,
  label = 'Columns',
}: ColumnPickerProps) {
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const [open, setOpen] = useState(false);
  const panelId = `kinet-column-picker-${useId()}`;

  const wide = options.length > GRID_THRESHOLD;
  const coords = useAnchoredPanel({
    open,
    anchorRef: buttonRef,
    width: wide ? WIDE_WIDTH : NARROW_WIDTH,
    align: 'end',
    preferredMaxHeight: MAX_PANEL_HEIGHT,
  });

  const twoColumn = wide && Boolean(coords && coords.width >= GRID_MIN_WIDTH);
  const allShown = options.length > 0 && value.length === options.length;

  useDialogA11y({
    open,
    onClose: () => setOpen(false),
    anchorRef: buttonRef,
    panelId,
    ready: coords !== null,
  });

  function toggleOption(optionValue: string, checked: boolean) {
    const nextSet = new Set(value);
    if (checked) {
      nextSet.add(optionValue);
    } else {
      nextSet.delete(optionValue);
    }
    onChange(Array.from(nextSet));
  }

  return (
    <>
      <Button
        ref={buttonRef}
        type="button"
        variant="outline"
        size="compact"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={label}
        className="relative [@media(pointer:coarse)]:h-[var(--control-height)]"
        onClick={() => setOpen((prev) => !prev)}
      >
        <Columns3 className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
        <span>{label}</span>
        {customized && (
          <span
            aria-hidden="true"
            className="size-1.5 shrink-0 rounded-full bg-primary"
          />
        )}
      </Button>

      {open &&
        coords &&
        typeof document !== 'undefined' &&
        createPortal(
          <div
            id={panelId}
            role="dialog"
            tabIndex={-1}
            aria-label="Column visibility"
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
            <div className="flex shrink-0 items-center justify-between gap-2 px-1.5 pb-1.5">
              <span className="text-xs font-semibold text-muted-foreground">{label}</span>
              <button
                type="button"
                disabled={options.length === 0}
                onClick={() => onChange(allShown ? [] : options.map((opt) => opt.value))}
                className="cursor-pointer rounded-[var(--radius-xs)] px-1.5 py-0.5 text-xs font-medium text-muted-foreground transition-colors hover:bg-muted hover:text-primary focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
              >
                {allShown ? 'Hide all' : 'Show all'}
              </button>
            </div>

            <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain pe-0.5">
              {options.length === 0 ? (
                <p className="px-1.5 py-2 text-xs text-muted-foreground">
                  Every column is always shown.
                </p>
              ) : (
                <ul
                  className={cn(
                    'grid gap-1',
                    twoColumn ? 'grid-cols-2' : 'grid-cols-1',
                  )}
                >
                  {options.map((opt) => {
                    const checked = value.includes(opt.value);
                    const itemId = `${panelId}-col-${opt.value}`;
                    return (
                      <li key={opt.value} className="min-w-0">
                        <label
                          htmlFor={itemId}
                          className="flex cursor-pointer items-center gap-2 rounded-[var(--radius-xs)] px-1.5 py-1 text-xs text-popover-foreground transition-colors hover:bg-muted"
                        >
                          <Checkbox
                            id={itemId}
                            checked={checked}
                            onCheckedChange={(state) => toggleOption(opt.value, state === true)}
                          />
                          <span className="min-w-0 flex-1 truncate">{opt.label}</span>
                        </label>
                      </li>
                    );
                  })}
                </ul>
              )}
            </div>

            <Separator className="my-1.5 shrink-0" />

            <button
              type="button"
              disabled={!customized}
              onClick={onReset}
              className="flex w-full shrink-0 cursor-pointer items-center gap-2 rounded-[var(--radius-control)] px-2 py-1.5 text-start text-xs font-medium text-popover-foreground transition-colors hover:bg-muted focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:bg-transparent"
            >
              <RotateCcw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Reset to default</span>
            </button>
          </div>,
          document.body,
        )}
    </>
  );
}
