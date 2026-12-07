import type { FieldSuggestion, TicketType } from '../../shared/types';
import { TICKET_DETAIL_FIELDS, formatSnakeLabel } from '../ticketFieldMeta';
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
  values: Record<string, string>;
  /** Callback invoked when an input or select field value changes. */
  onChange: (key: string, value: string) => void;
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
 * Renders the type-specific `details` form controls and optional inline enum suggestions
 * for a ticket type.
 */
export function TicketDetailsFields({
  idPrefix,
  ticketType,
  values,
  onChange,
  disabled = false,
  suggestions,
  onAcceptSuggestion,
  onDismissSuggestion,
}: TicketDetailsFieldsProps) {
  const fields = TICKET_DETAIL_FIELDS[ticketType];

  return (
    <div className="ops-details-grid">
      {fields.map((field) => {
        const inputId = `${idPrefix}-${field.key}`;
        const value = values[field.key] ?? '';
        const suggestion = suggestions?.[field.key];

        return (
          <div
            key={field.key}
            className={field.kind === 'textarea' ? 'ops-field ops-field-full' : 'ops-field'}
          >
            <label htmlFor={inputId} className="ops-field-label">
              {field.label}
            </label>

            {field.kind === 'enum' ? (
              <>
                <select
                  id={inputId}
                  name={field.key}
                  className="ops-input"
                  value={value}
                  disabled={disabled}
                  onChange={(event) => onChange(field.key, event.target.value)}
                >
                  <option value="">Not set</option>
                  {field.options?.map((option) => (
                    <option key={option} value={option}>
                      {formatSnakeLabel(option)}
                    </option>
                  ))}
                </select>
                {!disabled && suggestion && (
                  <SuggestionChip
                    fieldLabel={field.label}
                    valueLabel={formatSnakeLabel(suggestion.value)}
                    confidence={suggestion.confidence}
                    disabled={disabled}
                    onAccept={() => onAcceptSuggestion?.(field.key, suggestion.value)}
                    onDismiss={() => onDismissSuggestion?.(field.key, suggestion.value)}
                  />
                )}
              </>
            ) : field.kind === 'textarea' ? (
              <textarea
                id={inputId}
                name={field.key}
                className="ops-textarea"
                rows={3}
                value={value}
                placeholder={field.placeholder}
                disabled={disabled}
                onChange={(event) => onChange(field.key, event.target.value)}
              />
            ) : (
              <input
                id={inputId}
                name={field.key}
                type="text"
                className="ops-input"
                value={value}
                placeholder={field.placeholder}
                disabled={disabled}
                onChange={(event) => onChange(field.key, event.target.value)}
              />
            )}
          </div>
        );
      })}
    </div>
  );
}
