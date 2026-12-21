import { ChevronDown, CircleAlert, Pencil } from 'lucide-react';
import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';
import { Input } from '@/components/ui/input';
import { Select, SelectContent, SelectItem, SelectTrigger } from '@/components/ui/select';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { TruncatedCell } from '@/components/ui/truncated-cell';
import { cn, fromSelectValue, toSelectValue } from '@/lib/utils';

/** Keys that open a select cell, matching Radix `Select` trigger behavior plus F2. */
const SELECT_OPEN_KEYS = new Set(['F2', 'Enter', ' ', 'ArrowDown', 'ArrowUp']);

/** Shared look of a select cell's trigger, closed (plain button) or open (Radix trigger). */
const SELECT_CELL_TRIGGER_CLASS =
  'h-7 max-w-full min-w-0 gap-1 rounded-[var(--radius-control)] border px-1 text-sm';

/** A value offered by a select-mode {@link InlineEditCell}; `''` means unset. */
export interface InlineEditOption {
  /** Stored value (`''` for unset). */
  value: string;
  /** Visible option label. */
  label: string;
}

/** Saves an edited value, resolving to an error message when rejected or `null` when saved. */
export type InlineEditCommit = (value: string) => Promise<string | null>;

interface InlineEditCellBaseProps {
  /** Accessible name of the edit control (e.g. `Edit status of INC-12`). */
  label: string;
  /** Current stored value (`''` for unset). */
  value: string;
  /** Read-only rendering shown while not editing. */
  display: ReactNode;
  /** Persists a changed value. Not called when the value is unchanged. */
  onCommit: InlineEditCommit;
}

/** Props for {@link InlineEditCell}. */
export type InlineEditCellProps = InlineEditCellBaseProps &
  (
    | { kind: 'select'; options: readonly InlineEditOption[] }
    | { kind: 'text' }
  );

function ErrorMark({ message }: { message: string }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span role="alert" className="inline-flex shrink-0 text-destructive">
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
 * Ticket table cell that edits its value in place. `select` cells open a Radix
 * `Select` from the displayed value; `text` cells show a pencil button that
 * swaps in an `Input` (Enter/Tab/blur save, Escape cancels). F2 opens either
 * editor from its focused trigger. A rejected value keeps the editor open and
 * shows the message beside it.
 */
export function InlineEditCell(props: InlineEditCellProps) {
  const { label, value, display, onCommit } = props;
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
    const message = await onCommit(next);
    savingRef.current = false;
    setError(message);
    if (message) {
      refocusRef.current = false;
    } else {
      setEditing(false);
    }
  }

  function handleTriggerKeyDown(event: KeyboardEvent<HTMLButtonElement>) {
    if (event.key === 'F2') {
      event.preventDefault();
      startEditing();
    }
  }

  function startEditing() {
    setDraft(value);
    setError(null);
    setEditing(true);
  }

  if (props.kind === 'select') {
    return (
      <div className="flex min-w-0 items-center gap-1">
        {editing ? (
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
              <span className="min-w-0 truncate">{display}</span>
            </SelectTrigger>
            <SelectContent>
              {props.options.map((opt) => (
                <SelectItem key={opt.value} value={toSelectValue(opt.value)}>
                  {opt.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        ) : (
          // A plain button until first use keeps long lists cheap; the Radix Select mounts on demand.
          <button
            ref={triggerRef}
            type="button"
            role="combobox"
            aria-expanded={false}
            aria-haspopup="listbox"
            aria-label={label}
            aria-invalid={error ? true : undefined}
            onClick={startEditing}
            onKeyDown={(event) => {
              if (SELECT_OPEN_KEYS.has(event.key)) {
                event.preventDefault();
                startEditing();
              }
            }}
            className={cn(
              SELECT_CELL_TRIGGER_CLASS,
              'group/cell flex cursor-pointer items-center border-transparent hover:border-border focus-visible:border-ring focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring',
            )}
          >
            <span className="min-w-0 truncate">{display}</span>
            <ChevronDown
              className="size-4 shrink-0 text-muted-foreground opacity-0 group-hover/cell:opacity-60 group-focus-visible/cell:opacity-60 [@media(pointer:coarse)]:opacity-60"
              aria-hidden="true"
              focusable="false"
            />
          </button>
        )}
        {error && <ErrorMark message={error} />}
      </div>
    );
  }

  if (editing) {
    return (
      <div className="flex min-w-0 items-center gap-1">
        <Input
          autoFocus
          aria-label={label}
          aria-invalid={error ? true : undefined}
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
        {error && <ErrorMark message={error} />}
      </div>
    );
  }

  return (
    <div className="group/cell flex min-w-0 items-center gap-1">
      <TruncatedCell className="min-w-0 flex-1">{display}</TruncatedCell>
      <button
        ref={triggerRef}
        type="button"
        aria-label={label}
        onClick={startEditing}
        onKeyDown={handleTriggerKeyDown}
        className="inline-flex size-6 shrink-0 cursor-pointer items-center justify-center rounded-[var(--radius-xs)] text-muted-foreground opacity-0 transition-opacity group-hover/cell:opacity-100 hover:bg-muted hover:text-foreground focus-visible:opacity-100 focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring [@media(pointer:coarse)]:opacity-100"
      >
        <Pencil className="size-3.5" aria-hidden="true" focusable="false" />
      </button>
      {error && <ErrorMark message={error} />}
    </div>
  );
}
