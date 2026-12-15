import {
  formatDetailOptionLabel,
  getDetailFieldOptions,
  getDetailFields,
  type DetailDraftValue,
} from '../../shared/ticketSchema';
import type { FieldSuggestion, TicketFieldDefinition, TicketType } from '../../shared/types';
import { useOpsTicketSchema } from '../TicketSchemaContext';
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
    <div className="ops-details-grid">
      {fields.map((field) => {
        const inputId = `${idPrefix}-${field.field_key}`;
        const rawValue = values[field.field_key];
        const stringValue = typeof rawValue === 'string' ? rawValue : '';
        const arrayValue = Array.isArray(rawValue) ? rawValue : [];
        const suggestion = suggestions?.[field.field_key];
        const isInactiveField = !field.is_active;
        const fieldDisabled = disabled || isInactiveField;

        const isFullWidth = field.field_kind === 'textarea' || field.field_kind === 'multi_select';

        return (
          <div
            key={field.id}
            className={isFullWidth ? 'ops-field ops-field-full' : 'ops-field'}
          >
            {field.field_kind === 'multi_select' ? (
              <fieldset className="ops-multiselect-fieldset" disabled={fieldDisabled}>
                <legend className="ops-field-label">
                  {field.label}
                  {field.is_required && !isInactiveField && (
                    <span className="ops-required-mark" aria-hidden="true">
                      {' '}
                      *
                    </span>
                  )}
                  {isInactiveField && <span className="ops-badge">Inactive</span>}
                </legend>
                <div className="ops-multiselect-options">
                  {getDetailFieldOptions(field, arrayValue).map((option) => {
                    const checked = arrayValue.includes(option.option_key);
                    const optionLabel = formatDetailOptionLabel(field, option.option_key, {
                      markInactive: true,
                    });
                    return (
                      <label key={option.id} className="ops-checkbox-row ops-multiselect-option">
                        <input
                          type="checkbox"
                          checked={checked}
                          disabled={fieldDisabled || (!option.is_active && !checked)}
                          onChange={(event) => {
                            const next = event.target.checked
                              ? Array.from(new Set([...arrayValue, option.option_key]))
                              : arrayValue.filter((k) => k !== option.option_key);
                            onChange(field.field_key, next);
                          }}
                        />
                        <span>{optionLabel}</span>
                      </label>
                    );
                  })}
                </div>
              </fieldset>
            ) : (
              <>
                <label htmlFor={inputId} className="ops-field-label">
                  {field.label}
                  {field.is_required && !isInactiveField && (
                    <span className="ops-required-mark" aria-hidden="true">
                      {' '}
                      *
                    </span>
                  )}
                  {isInactiveField && <span className="ops-badge">Inactive</span>}
                </label>

                {field.field_kind === 'select' ? (
                  <>
                    <select
                      id={inputId}
                      name={field.field_key}
                      className="ops-input"
                      value={stringValue}
                      disabled={fieldDisabled}
                      required={field.is_required && !isInactiveField}
                      onChange={(event) => onChange(field.field_key, event.target.value)}
                    >
                      <option value="">Not set</option>
                      {getDetailFieldOptions(field, stringValue ? [stringValue] : []).map(
                        (option) => (
                          <option key={option.id} value={option.option_key}>
                            {formatDetailOptionLabel(field, option.option_key, {
                              markInactive: true,
                            })}
                          </option>
                        ),
                      )}
                    </select>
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
                  <select
                    id={inputId}
                    name={field.field_key}
                    className="ops-input"
                    value={stringValue}
                    disabled={fieldDisabled}
                    required={field.is_required && !isInactiveField}
                    onChange={(event) => onChange(field.field_key, event.target.value)}
                  >
                    <option value="">Not set</option>
                    <option value="true">Yes</option>
                    <option value="false">No</option>
                  </select>
                ) : field.field_kind === 'textarea' ? (
                  <textarea
                    id={inputId}
                    name={field.field_key}
                    className="ops-textarea"
                    rows={3}
                    value={stringValue}
                    placeholder={field.placeholder ?? undefined}
                    disabled={fieldDisabled}
                    required={field.is_required && !isInactiveField}
                    onChange={(event) => onChange(field.field_key, event.target.value)}
                  />
                ) : field.field_kind === 'number' ? (
                  <input
                    id={inputId}
                    name={field.field_key}
                    type="number"
                    step="any"
                    className="ops-input"
                    value={stringValue}
                    placeholder={field.placeholder ?? undefined}
                    disabled={fieldDisabled}
                    required={field.is_required && !isInactiveField}
                    onChange={(event) => onChange(field.field_key, event.target.value)}
                  />
                ) : (
                  <input
                    id={inputId}
                    name={field.field_key}
                    type="text"
                    className={
                      field.field_kind === 'datetime' ? 'ops-input ops-input-mono' : 'ops-input'
                    }
                    value={stringValue}
                    placeholder={
                      field.placeholder ||
                      (field.field_kind === 'datetime'
                        ? 'YYYY-MM-DD or 2026-12-05T09:00:00Z'
                        : undefined)
                    }
                    disabled={fieldDisabled}
                    required={field.is_required && !isInactiveField}
                    onChange={(event) => onChange(field.field_key, event.target.value)}
                  />
                )}
              </>
            )}

            {isInactiveField && !disabled && (
              <div>
                <button
                  type="button"
                  className="btn btn-secondary ops-btn-compact"
                  onClick={() =>
                    onChange(field.field_key, field.field_kind === 'multi_select' ? [] : '')
                  }
                >
                  Clear Inactive Value
                </button>
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}
