import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Textarea } from '@/components/ui/textarea';
import { cn, fromSelectValue, toSelectValue } from '@/lib/utils';
import {
  formatDetailOptionLabel,
  getDetailFieldOptions,
  getDetailFields,
  type DetailDraftValue,
} from '@/shared/ticketSchema';
import { validateDetailTextLength } from '@/shared/ticketTextLimits';
import type { FieldSuggestion, TicketFieldDefinition, TicketType } from '@/shared/types';
import { useOpsTicketSchema } from '../TicketSchemaContext';
import { buildDetailSelectOptions } from '../ticketFieldMeta';
import { SuggestionChip } from './SuggestionChip';

/**
 * Props for {@link TicketDetailsFields}.
 */
export interface TicketDetailsFieldsProps {
  /** DOM ID prefix used to associate labels with form controls. */
  idPrefix: string;
  /** Ticket type whose type-specific detail schema is rendered. */
  ticketType: TicketType;
  /** Current draft values keyed by detail field key. */
  values: Record<string, DetailDraftValue>;
  /** Callback invoked when an input, select, or checkbox group value changes. */
  onChange: (key: string, value: DetailDraftValue) => void;
  /** Optional explicit list of resolved field definitions (defaults to synced Operator schema). */
  fields?: readonly TicketFieldDefinition[];
  /** Existing persisted details used to retain inactive historical fields/options when editing. */
  existingDetails?: Record<string, unknown> | null;
  /** Disables all controls and suppresses inline suggestions when `true`. */
  disabled?: boolean;
  /** Optional Decision API suggestions keyed by detail field key. */
  suggestions?: Record<string, FieldSuggestion>;
  /** Callback invoked when an operator accepts a suggested field value. */
  onAcceptSuggestion?: (field: string, value: string) => void;
  /** Callback invoked when an operator dismisses a suggested field value. */
  onDismissSuggestion?: (field: string, value: string) => void;
}

/**
 * Renders dynamic `tickets.details` form controls across all 7 supported field kinds
 * (`text`, `textarea`, `select`, `multi_select`, `number`, `datetime`, `boolean`)
 * plus optional inline Decision API suggestions.
 */
export function TicketDetailsFields({
  idPrefix,
  ticketType,
  values,
  onChange,
  fields: fieldsProp,
  existingDetails,
  disabled = false,
  suggestions,
  onAcceptSuggestion,
  onDismissSuggestion,
}: TicketDetailsFieldsProps) {
  const schema = useOpsTicketSchema();
  const fields =
    fieldsProp ?? getDetailFields(schema, ticketType, { existingDetails: existingDetails ?? null });

  return (
    <div className="grid grid-cols-1 gap-3.5 md:grid-cols-2">
      {fields.map((field) => {
        const inputId = `${idPrefix}-${field.field_key}`;
        const rawValue = values[field.field_key];
        const stringValue = typeof rawValue === 'string' ? rawValue : '';
        const arrayValue = Array.isArray(rawValue) ? rawValue : [];
        const suggestion = suggestions?.[field.field_key];
        const isInactiveField = !field.is_active;
        const fieldDisabled = disabled || isInactiveField;
        const trimmedValue = stringValue.trim();
        const existingVal = existingDetails?.[field.field_key];
        const isGrandfathered = existingVal !== undefined && existingVal === trimmedValue;
        const lengthError =
          !fieldDisabled &&
          !isGrandfathered &&
          trimmedValue.length > 0 &&
          (field.field_kind === 'text' || field.field_kind === 'textarea')
            ? validateDetailTextLength(field.label, field.field_kind, trimmedValue)
            : null;
        const errorId = `${inputId}-error`;

        const isFullWidth = field.field_kind === 'textarea' || field.field_kind === 'multi_select';

        return (
          <div
            key={field.id}
            className={cn('flex min-w-0 flex-col gap-1.5', isFullWidth && 'md:col-span-2')}
          >
            {field.field_kind === 'multi_select' ? (
              <fieldset
                className="rounded-[var(--radius-control)] border border-border px-3 py-2.5 disabled:opacity-75"
                disabled={fieldDisabled}
              >
                <legend className="flex items-center gap-1.5 px-1 text-[0.78125rem] font-semibold text-muted-foreground">
                  <span>{field.label}</span>
                  {field.is_required && !isInactiveField && (
                    <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
                      *
                    </span>
                  )}
                  {isInactiveField && (
                    <Badge
                      variant="secondary"
                      className="font-mono text-[0.6875rem] text-muted-foreground"
                    >
                      Inactive
                    </Badge>
                  )}
                </legend>
                <div className="flex flex-wrap gap-x-4 gap-y-2 pt-1">
                  {getDetailFieldOptions(field, arrayValue).map((option) => {
                    const checked = arrayValue.includes(option.option_key);
                    const optionLabel = formatDetailOptionLabel(field, option.option_key, {
                      markInactive: true,
                    });
                    const checkboxId = `${inputId}-${option.option_key}`;
                    return (
                      <div key={option.id} className="flex items-center gap-2">
                        <Checkbox
                          id={checkboxId}
                          checked={checked}
                          disabled={fieldDisabled || (!option.is_active && !checked)}
                          onCheckedChange={(nextChecked) => {
                            const isChecked = nextChecked === true;
                            const next = isChecked
                              ? Array.from(new Set([...arrayValue, option.option_key]))
                              : arrayValue.filter((k) => k !== option.option_key);
                            onChange(field.field_key, next);
                          }}
                        />
                        <Label
                          htmlFor={checkboxId}
                          className="cursor-pointer text-sm font-normal text-foreground"
                        >
                          {optionLabel}
                        </Label>
                      </div>
                    );
                  })}
                </div>
              </fieldset>
            ) : (
              <>
                <Label
                  htmlFor={inputId}
                  className="gap-1.5 text-[0.78125rem] font-semibold text-muted-foreground"
                >
                  <span>{field.label}</span>
                  {field.is_required && !isInactiveField && (
                    <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
                      *
                    </span>
                  )}
                  {isInactiveField && (
                    <Badge
                      variant="secondary"
                      className="font-mono text-[0.6875rem] text-muted-foreground"
                    >
                      Inactive
                    </Badge>
                  )}
                </Label>

                {field.field_kind === 'select' ? (
                  <>
                    <Select
                      value={toSelectValue(stringValue)}
                      disabled={fieldDisabled}
                      required={field.is_required && !isInactiveField}
                      onValueChange={(nextValue) =>
                        onChange(field.field_key, fromSelectValue(nextValue))
                      }
                    >
                      <SelectTrigger id={inputId} className="w-full">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {buildDetailSelectOptions(field, stringValue).map((opt) => (
                          <SelectItem key={opt.value} value={toSelectValue(opt.value)}>
                            {opt.label}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                    {!fieldDisabled && suggestion && (
                      <SuggestionChip
                        fieldLabel={field.label}
                        valueLabel={formatDetailOptionLabel(field, suggestion.value)}
                        confidence={suggestion.confidence}
                        onAccept={() => onAcceptSuggestion?.(field.field_key, suggestion.value)}
                        onDismiss={() => onDismissSuggestion?.(field.field_key, suggestion.value)}
                      />
                    )}
                  </>
                ) : field.field_kind === 'boolean' ? (
                  <Select
                    value={toSelectValue(stringValue)}
                    disabled={fieldDisabled}
                    required={field.is_required && !isInactiveField}
                    onValueChange={(nextValue) =>
                      onChange(field.field_key, fromSelectValue(nextValue))
                    }
                  >
                    <SelectTrigger id={inputId} className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {buildDetailSelectOptions(field, stringValue).map((opt) => (
                        <SelectItem key={opt.value} value={toSelectValue(opt.value)}>
                          {opt.label}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                ) : field.field_kind === 'textarea' ? (
                  <>
                    <Textarea
                      id={inputId}
                      name={field.field_key}
                      className="min-h-[4.5rem]"
                      rows={3}
                      value={stringValue}
                      placeholder={field.placeholder ?? undefined}
                      disabled={fieldDisabled}
                      required={field.is_required && !isInactiveField}
                      aria-invalid={lengthError ? true : undefined}
                      aria-describedby={lengthError ? errorId : undefined}
                      onChange={(event) => onChange(field.field_key, event.target.value)}
                    />
                    {lengthError && (
                      <p
                        id={errorId}
                        className="text-xs font-medium text-[var(--color-critical-fg)] tabular-nums"
                      >
                        {lengthError}
                      </p>
                    )}
                  </>
                ) : field.field_kind === 'number' ? (
                  <Input
                    id={inputId}
                    name={field.field_key}
                    type="number"
                    step="any"
                    className="tabular-nums"
                    value={stringValue}
                    placeholder={field.placeholder ?? undefined}
                    disabled={fieldDisabled}
                    required={field.is_required && !isInactiveField}
                    onChange={(event) => onChange(field.field_key, event.target.value)}
                  />
                ) : (
                  <>
                    <Input
                      id={inputId}
                      name={field.field_key}
                      type="text"
                      className={cn(
                        field.field_kind === 'datetime' &&
                          'font-mono text-[0.8125rem] tabular-nums',
                      )}
                      value={stringValue}
                      placeholder={
                        field.placeholder ||
                        (field.field_kind === 'datetime'
                          ? 'YYYY-MM-DD or 2026-12-05T09:00:00Z'
                          : undefined)
                      }
                      disabled={fieldDisabled}
                      required={field.is_required && !isInactiveField}
                      aria-invalid={lengthError ? true : undefined}
                      aria-describedby={lengthError ? errorId : undefined}
                      onChange={(event) => onChange(field.field_key, event.target.value)}
                    />
                    {lengthError && (
                      <p
                        id={errorId}
                        className="text-xs font-medium text-[var(--color-critical-fg)] tabular-nums"
                      >
                        {lengthError}
                      </p>
                    )}
                  </>
                )}
              </>
            )}

            {isInactiveField && !disabled && (
              <div>
                <Button
                  type="button"
                  variant="outline"
                  size="compact"
                  onClick={() =>
                    onChange(field.field_key, field.field_kind === 'multi_select' ? [] : '')
                  }
                >
                  Clear Inactive Value
                </Button>
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}
