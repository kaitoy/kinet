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
