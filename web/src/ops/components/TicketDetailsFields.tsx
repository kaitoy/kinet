import type { TicketType } from '../../shared/types';
import { TICKET_DETAIL_FIELDS, formatSnakeLabel } from '../ticketFieldMeta';

export interface TicketDetailsFieldsProps {
  idPrefix: string;
  ticketType: TicketType;
  values: Record<string, string>;
  onChange: (key: string, value: string) => void;
  disabled?: boolean;
}

export function TicketDetailsFields({
  idPrefix,
  ticketType,
  values,
  onChange,
  disabled = false,
}: TicketDetailsFieldsProps) {
  const fields = TICKET_DETAIL_FIELDS[ticketType];

  return (
    <div className="ops-details-grid">
      {fields.map((field) => {
        const inputId = `${idPrefix}-${field.key}`;
        const value = values[field.key] ?? '';

        return (
          <div
            key={field.key}
            className={field.kind === 'textarea' ? 'ops-field ops-field-full' : 'ops-field'}
          >
            <label htmlFor={inputId} className="ops-field-label">
              {field.label}
            </label>

            {field.kind === 'enum' ? (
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
