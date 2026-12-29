import { ChevronDown, CircleAlert, Pencil } from 'lucide-react';
import { useEffect, useId, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Select, SelectContent, SelectItem, SelectTrigger } from '@/components/ui/select';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { TruncatedCell } from '@/components/ui/truncated-cell';
import { cn, fromSelectValue, toSelectValue } from '@/lib/utils';
import type { FieldSelectOption } from '../ticketFieldMeta';

/** Keys that open a select cell, matching Radix `Select` trigger behavior plus F2. */
const SELECT_OPEN_KEYS = new Set(['F2', 'Enter', ' ', 'ArrowDown', 'ArrowUp']);
/** Keys that open a text cell from its pencil button (Enter/Space already click it). */
const TEXT_OPEN_KEYS = new Set(['F2']);

/** Shared look of a select cell's trigger, closed (plain button) or open (Radix trigger). */
const SELECT_CELL_TRIGGER_CLASS =
  'h-7 max-w-full min-w-0 gap-1 rounded-[var(--radius-control)] border px-1 text-sm';

/** Props for {@link InlineEditCell}. */
export interface InlineEditCellProps {
  /** Accessible name of the edit control (e.g. `Edit status of INC-12`). */
  label: string;
  /** Current stored value (`''` for unset). */
  value: string;
  /** Read-only rendering shown while not editing. */
  display: ReactNode;
  /**
   * Persists a changed value; rejecting keeps the editor open and shows the
   * error message. Not called when the value is unchanged.
   */
  onCommit: (value: string) => Promise<void>;
  /**
   * Makes the cell a select, offering these values. Called only when the
   * editor opens. Omit for a free-text cell.
   */
  options?: () => readonly FieldSelectOption[];
}

function ErrorMark({ id, message }: { id: string; message: string }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span id={id} role="alert" className="inline-flex shrink-0 text-destructive">
          <CircleAlert className="size-3.5" aria-hidden="true" focusable="false" />
          <span className="sr-only">{message}</span>
        </span>
      </TooltipTrigger>
      <TooltipContent>
        <span aria-hidden="true">{message}</span>
      </TooltipContent>
    </Tooltip>
  );
}

/**
 * Ticket table cell that edits its value in place. With `options` it opens a
 * Radix `Select` from the displayed value; without, it shows a pencil button
 * that swaps in an `Input` (Enter/Tab/blur save, Escape cancels). F2 opens
 * either editor from its focused trigger. A rejected value keeps the editor
 * open and shows the message beside it.
 */
export function InlineEditCell({ label, value, display, onCommit, options }: InlineEditCellProps) {
  const errorId = useId();
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState('');
  const [error, setError] = useState<string | null>(null);
  const savingRef = useRef(false);
  const refocusRef = useRef(false);
  const triggerRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (!editing && refocusRef.current) {
      refocusRef.current = false;
      triggerRef.current?.focus();
    }
  }, [editing]);

  async function save(next: string): Promise<void> {
    if (savingRef.current) {
      return;
    }
    if (next === value) {
      setError(null);
      setEditing(false);
      return;
    }
    savingRef.current = true;
    let message: string | null = null;
    try {
      await onCommit(next);
    } catch (err) {
      message = err instanceof Error ? err.message : 'Update failed.';
    }
    savingRef.current = false;
    setError(message);
    if (message) {
      refocusRef.current = false;
    } else {
      setEditing(false);
    }
  }

  function startEditing() {
    setDraft(value);
    setError(null);
    setEditing(true);
  }

  const openKeys = options ? SELECT_OPEN_KEYS : TEXT_OPEN_KEYS;
  function handleTriggerKeyDown(event: KeyboardEvent<HTMLButtonElement>) {
    if (openKeys.has(event.key)) {
      event.preventDefault();
      startEditing();
    }
  }

  let control: ReactNode;
  if (options && editing) {
    control = (
      <Select
        open
        onOpenChange={(open) => {
          if (!open) {
            refocusRef.current = true;
            setEditing(false);
          }
        }}
        value={toSelectValue(value)}
        onValueChange={(next) => void save(fromSelectValue(next))}
      >
        <SelectTrigger
          ref={triggerRef}
          size="compact"
          aria-label={label}
          className={cn(SELECT_CELL_TRIGGER_CLASS, 'border-border bg-transparent')}
        >
          <span className="min-w-0 flex-1 truncate text-start">{display}</span>
        </SelectTrigger>
        <SelectContent>
          {options().map((opt) => (
            <SelectItem key={opt.value} value={toSelectValue(opt.value)}>
              {opt.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    );
  } else if (options) {
    // A plain button until first use keeps long lists cheap; the Radix Select mounts on demand.
    control = (
      <button
        ref={triggerRef}
        type="button"
        role="combobox"
        aria-expanded={false}
        aria-haspopup="listbox"
        aria-label={label}
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? errorId : undefined}
        onClick={startEditing}
        onKeyDown={handleTriggerKeyDown}
        className={cn(
          SELECT_CELL_TRIGGER_CLASS,
          'group/cell flex cursor-pointer items-center border-transparent hover:border-border focus-visible:border-ring focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring',
        )}
      >
        <span className="min-w-0 flex-1 truncate text-start">{display}</span>
        <ChevronDown
          className="size-4 shrink-0 text-muted-foreground opacity-0 group-hover/cell:opacity-60 group-focus-visible/cell:opacity-60 [@media(pointer:coarse)]:opacity-60"
          aria-hidden="true"
          focusable="false"
        />
      </button>
    );
  } else if (editing) {
    control = (
      <Input
        autoFocus
        aria-label={label}
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? errorId : undefined}
        value={draft}
        onChange={(event) => setDraft(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === 'Enter') {
            event.preventDefault();
            refocusRef.current = true;
            void save(draft);
          } else if (event.key === 'Escape') {
            event.preventDefault();
            event.stopPropagation();
            refocusRef.current = true;
            setError(null);
            setEditing(false);
          } else if (event.key === 'Tab') {
            void save(draft);
          }
        }}
        onBlur={() => {
          if (refocusRef.current && !savingRef.current) {
            // Escape already closed the editor; the blur comes from unmounting.
            return;
          }
          void save(draft);
        }}
        className="h-7 px-2 text-[0.8125rem]"
      />
    );
  } else {
    control = (
      <>
        <TruncatedCell className="min-w-0 flex-1">{display}</TruncatedCell>
        <Button
          ref={triggerRef}
          type="button"
          variant="ghost"
          size="icon"
          aria-label={label}
          onClick={startEditing}
          onKeyDown={handleTriggerKeyDown}
          className="size-6 rounded-[var(--radius-xs)] text-muted-foreground opacity-0 transition-opacity group-hover/cell:opacity-100 focus-visible:opacity-100 focus-visible:ring-offset-0 [@media(pointer:coarse)]:opacity-100"
        >
          <Pencil className="size-3.5" aria-hidden="true" focusable="false" />
        </Button>
      </>
    );
  }

  return (
    <div className={cn('flex min-w-0 items-center gap-1', !options && 'group/cell')}>
      {control}
      {error && <ErrorMark id={errorId} message={error} />}
    </div>
  );
}
