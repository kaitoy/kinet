import { useId } from 'react';
import { Checkbox } from '@/components/ui/checkbox';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import type { TableHeaderFilterOption } from '@/components/ui/table-header-menu';
import { SELECT_EMPTY_VALUE, fromSelectValue, toSelectValue } from '@/lib/utils';
import type { TicketFieldOption } from '@/shared/types';

/** Converts ticket field options to choices of an {@link OptionSelect}. */
export function toOptions(options: readonly TicketFieldOption[]): TableHeaderFilterOption[] {
  return options.map((o) => ({ value: o.option_key, label: o.label }));
}

/** Props for {@link OptionSelect}. */
export interface OptionSelectProps {
  id: string;
  label: string;
  /** Offers a `''` choice with this label. */
  emptyLabel?: string;
  value: string;
  options: readonly TableHeaderFilterOption[];
  onChange: (value: string) => void;
}

/** Labelled select of the admin forms, optionally with an empty choice. */
export function OptionSelect({
  id,
  label,
  emptyLabel,
  value,
  options,
  onChange,
}: OptionSelectProps) {
  return (
    <div className="flex flex-col gap-1">
      <Label htmlFor={id}>{label}</Label>
      <Select
        value={emptyLabel ? toSelectValue(value) : value}
        onValueChange={(next) => onChange(fromSelectValue(next))}
      >
        <SelectTrigger id={id} className="w-full">
          <SelectValue placeholder="Choose..." />
        </SelectTrigger>
        <SelectContent>
          {emptyLabel && <SelectItem value={SELECT_EMPTY_VALUE}>{emptyLabel}</SelectItem>}
          {options.map((option) => (
            <SelectItem key={option.value} value={option.value}>
              {option.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}

/** Props for {@link OptionChecklist}. */
export interface OptionChecklistProps {
  label: string;
  options: readonly TableHeaderFilterOption[];
  value: readonly string[];
  onChange: (next: string[]) => void;
}

/** Chooses any number of options. Chosen values that are no longer offered stay visible. */
export function OptionChecklist({ label, options, value, onChange }: OptionChecklistProps) {
  const id = useId();
  const unknown = value.filter((v) => !options.some((option) => option.value === v));
  const choices = [...options, ...unknown.map((v) => ({ value: v, label: `${v} (not available)` }))];
  return (
    <fieldset className="m-0 flex min-w-0 flex-col gap-1.5 border-0 p-0">
      <legend className="mb-1 p-0 text-sm font-medium text-foreground">{label}</legend>
      <div className="flex max-h-40 flex-wrap gap-x-4 gap-y-1.5 overflow-y-auto">
        {choices.map((option) => (
          <span key={option.value} className="inline-flex items-center gap-1.5">
            <Checkbox
              id={`${id}-${option.value}`}
              checked={value.includes(option.value)}
              onCheckedChange={(checked) =>
                onChange(
                  checked === true
                    ? [...value, option.value]
                    : value.filter((v) => v !== option.value),
                )
              }
            />
            <Label htmlFor={`${id}-${option.value}`} className="font-normal">
              {option.label}
            </Label>
          </span>
        ))}
      </div>
    </fieldset>
  );
}
