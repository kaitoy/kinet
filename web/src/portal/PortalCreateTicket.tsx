import { type FormEvent, useEffect, useId, useMemo, useRef, useState } from 'react';
import { apiFetch } from '../shared/api';
import {
  DEFAULT_TICKET_SCHEMA,
  buildDynamicDetailsDraft,
  buildDynamicDetailsPayload,
  formatDetailOptionLabel,
  getDefaultPriority,
  getDetailFieldOptions,
  getDetailFields,
  getPriorityOptions,
  type DetailDraftValue,
} from '../shared/ticketSchema';
import {
  TICKET_TYPE_LABELS,
  type Priority,
  type TicketRecord,
  type TicketSchemaBundle,
} from '../shared/types';
import {
  PORTAL_TICKET_TYPES,
  type PortalTicketType,
  getPortalErrorMessage,
  isAbortError,
} from './portalFormat';

/** Props for {@link PortalCreateTicket}. */
export interface PortalCreateTicketProps {
  /** Active portal ticket schema (defaults to {@link DEFAULT_TICKET_SCHEMA}). */
  schema?: TicketSchemaBundle;
  /** Callback invoked after the server creates the new ticket. */
  onCreated: (ticket: TicketRecord) => void;
  /** Callback invoked when the requester cancels ticket creation. */
  onCancel: () => void;
}

/**
 * Requester Portal ticket creation form dynamically driven by `GET /api/v1/portal/schema`.
 */
export function PortalCreateTicket({
  schema = DEFAULT_TICKET_SCHEMA,
  onCreated,
  onCancel,
}: PortalCreateTicketProps) {
  const headingId = useId();
  const idPrefix = useId();
  const submitControllerRef = useRef<AbortController | null>(null);
  const titleInputRef = useRef<HTMLInputElement | null>(null);

  const [ticketType, setTicketType] = useState<PortalTicketType>('inquiry');
  const [title, setTitle] = useState('');
  const [description, setDescription] = useState('');
  const [priority, setPriority] = useState<Priority>(() => getDefaultPriority(schema));

  const priorityOptions = useMemo(() => getPriorityOptions(schema), [schema]);
  const visibleDetailFields = useMemo(
    () => getDetailFields(schema, ticketType, { requesterOnly: true }),
    [schema, ticketType],
  );

  const [detailsDraft, setDetailsDraft] = useState<Record<string, DetailDraftValue>>(() =>
    buildDynamicDetailsDraft(getDetailFields(schema, 'inquiry', { requesterOnly: true }), null, {
      applyDefaults: true,
    }),
  );

  const [titleError, setTitleError] = useState<string | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  useEffect(() => {
    if (!priorityOptions.some((o) => o.option_key === priority)) {
      setPriority(getDefaultPriority(schema));
    }
  }, [priority, priorityOptions, schema]);

  useEffect(() => {
    setDetailsDraft((prev) => {
      const defaults = buildDynamicDetailsDraft(visibleDetailFields, null, { applyDefaults: true });
      const next: Record<string, DetailDraftValue> = {};
      for (const field of visibleDetailFields) {
        next[field.field_key] =
          prev[field.field_key] !== undefined ? prev[field.field_key] : defaults[field.field_key];
      }
      return next;
    });
  }, [visibleDetailFields]);

  useEffect(() => {
    return () => {
      submitControllerRef.current?.abort();
    };
  }, []);

  const handleTypeChange = (nextType: PortalTicketType) => {
    setTicketType(nextType);
    setDetailsDraft(
      buildDynamicDetailsDraft(getDetailFields(schema, nextType, { requesterOnly: true }), null, {
        applyDefaults: true,
      }),
    );
    setErrorMessage(null);
  };

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setErrorMessage(null);
    setTitleError(null);

    const trimmedTitle = title.trim();
    if (!trimmedTitle) {
      setTitleError('Title is required.');
      setErrorMessage('Title is required.');
      titleInputRef.current?.focus();
      return;
    }

    const { details, error: detailsError } = buildDynamicDetailsPayload(
      visibleDetailFields,
      detailsDraft,
      { mode: 'create' },
    );
    if (detailsError) {
      setErrorMessage(detailsError);
      return;
    }

    submitControllerRef.current?.abort();
    const controller = new AbortController();
    submitControllerRef.current = controller;

    setIsSubmitting(true);
    try {
      const created = await apiFetch<TicketRecord>('/api/v1/portal/tickets', {
        method: 'POST',
        body: JSON.stringify({
          ticket_type: ticketType,
          title: trimmedTitle,
          description: description.trim(),
          priority,
          details,
        }),
        signal: controller.signal,
      });
      if (!controller.signal.aborted) {
        onCreated(created);
      }
    } catch (err) {
      if (isAbortError(err) || controller.signal.aborted) {
        return;
      }
      setErrorMessage(getPortalErrorMessage(err, 'Unable to submit ticket. Please try again.'));
    } finally {
      if (!controller.signal.aborted) {
        setIsSubmitting(false);
      }
    }
  };

  return (
    <section
      className="shell-panel portal-panel portal-create-panel"
      aria-labelledby={headingId}
    >
      <div className="portal-toolbar">
        <div>
          <h2 id={headingId}>New Request / Inquiry</h2>
          <p className="portal-subtitle">
            Submit an inquiry for guidance or a service request for provisioning and access.
          </p>
        </div>
        <button type="button" className="btn btn-secondary" onClick={onCancel}>
          Back to My Tickets
        </button>
      </div>

      {errorMessage ? (
        <div role="alert" className="form-alert">
          {errorMessage}
        </div>
      ) : null}

      <form className="portal-form" onSubmit={(e) => void handleSubmit(e)} noValidate>
        <div className="portal-form-grid">
          <div className="field-group">
            <label htmlFor={`${idPrefix}-type`} className="field-label">
              Ticket Type
            </label>
            <select
              id={`${idPrefix}-type`}
              className="field-input"
              value={ticketType}
              onChange={(e) => handleTypeChange(e.target.value as PortalTicketType)}
              disabled={isSubmitting}
            >
              {PORTAL_TICKET_TYPES.map((type) => (
                <option key={type} value={type}>
                  {TICKET_TYPE_LABELS[type]}
                </option>
              ))}
            </select>
          </div>

          <div className="field-group">
            <label htmlFor={`${idPrefix}-priority`} className="field-label">
              Priority
            </label>
            <select
              id={`${idPrefix}-priority`}
              className="field-input"
              value={priority}
              onChange={(e) => setPriority(e.target.value as Priority)}
              disabled={isSubmitting}
            >
              {priorityOptions.map((item) => (
                <option key={item.id} value={item.option_key}>
                  {item.label}
                </option>
              ))}
            </select>
          </div>
        </div>

        <div className="field-group">
          <label htmlFor={`${idPrefix}-title`} className="field-label">
            Title
            <span className="ops-required-mark" aria-hidden="true">
              {' '}
              *
            </span>
          </label>
          <input
            ref={titleInputRef}
            id={`${idPrefix}-title`}
            type="text"
            className="field-input"
            value={title}
            onChange={(e) => {
              const nextValue = e.target.value;
              setTitle(nextValue);
              if (titleError && nextValue.trim()) {
                setTitleError(null);
              }
            }}
            placeholder="Brief summary of your question or request"
            disabled={isSubmitting}
            required
            aria-invalid={titleError ? 'true' : 'false'}
            aria-describedby={titleError ? `${idPrefix}-title-error` : undefined}
          />
          {titleError ? (
            <span id={`${idPrefix}-title-error`} className="field-error">
              {titleError}
            </span>
          ) : null}
        </div>

        <div className="field-group">
          <label htmlFor={`${idPrefix}-description`} className="field-label">
            Description
          </label>
          <textarea
            id={`${idPrefix}-description`}
            className="field-input portal-textarea"
            rows={4}
            value={description}
            onChange={(e) => setDescription(e.target.value)}
            placeholder="Provide context, error messages, or business justification"
            disabled={isSubmitting}
          />
        </div>

        {visibleDetailFields.length > 0 && (
          <fieldset className="ops-fieldset">
            <legend className="ops-fieldset-legend">
              {ticketType === 'inquiry' ? 'Inquiry Details' : 'Request Details'}
            </legend>

            <div className="portal-form-grid">
              {visibleDetailFields.map((field) => {
                const inputId = `${idPrefix}-detail-${field.field_key}`;
                const rawVal = detailsDraft[field.field_key];
                const strVal = typeof rawVal === 'string' ? rawVal : '';
                const arrVal = Array.isArray(rawVal) ? rawVal : [];
                const isFullWidth =
                  field.field_kind === 'textarea' ||
                  field.field_kind === 'multi_select' ||
                  field.field_kind === 'datetime';

                return (
                  <div
                    key={field.id}
                    className={`field-group portal-fieldset-field${isFullWidth ? ' portal-field-full' : ''}`}
                  >
                    {field.field_kind === 'multi_select' ? (
                      <fieldset className="ops-multiselect-fieldset" disabled={isSubmitting}>
                        <legend className="field-label">
                          {field.label}
                          {field.is_required ? (
                            <span className="ops-required-mark" aria-hidden="true">
                              {' '}
                              *
                            </span>
                          ) : null}
                        </legend>
                        <div className="ops-multiselect-options">
                          {getDetailFieldOptions(field, arrVal).map((opt) => {
                            const checked = arrVal.includes(opt.option_key);
                            return (
                              <label key={opt.id} className="ops-checkbox-row">
                                <input
                                  type="checkbox"
                                  checked={checked}
                                  disabled={isSubmitting}
                                  onChange={(e) => {
                                    const next = e.target.checked
                                      ? Array.from(new Set([...arrVal, opt.option_key]))
                                      : arrVal.filter((k) => k !== opt.option_key);
                                    setDetailsDraft((prev) => ({
                                      ...prev,
                                      [field.field_key]: next,
                                    }));
                                  }}
                                />
                                <span>{formatDetailOptionLabel(field, opt.option_key)}</span>
                              </label>
                            );
                          })}
                        </div>
                      </fieldset>
                    ) : (
                      <>
                        <label htmlFor={inputId} className="field-label">
                          {field.label}
                          {field.is_required ? (
                            <span className="ops-required-mark" aria-hidden="true">
                              {' '}
                              *
                            </span>
                          ) : null}
                        </label>

                        {field.field_kind === 'select' ? (
                          <select
                            id={inputId}
                            className="field-input"
                            value={strVal}
                            disabled={isSubmitting}
                            required={field.is_required}
                            onChange={(e) =>
                              setDetailsDraft((prev) => ({
                                ...prev,
                                [field.field_key]: e.target.value,
                              }))
                            }
                          >
                            <option value="">Not set</option>
                            {getDetailFieldOptions(field, strVal ? [strVal] : []).map((opt) => (
                              <option key={opt.id} value={opt.option_key}>
                                {formatDetailOptionLabel(field, opt.option_key)}
                              </option>
                            ))}
                          </select>
                        ) : field.field_kind === 'boolean' ? (
                          <select
                            id={inputId}
                            className="field-input"
                            value={strVal}
                            disabled={isSubmitting}
                            required={field.is_required}
                            onChange={(e) =>
                              setDetailsDraft((prev) => ({
                                ...prev,
                                [field.field_key]: e.target.value,
                              }))
                            }
                          >
                            <option value="">Not set</option>
                            <option value="true">Yes</option>
                            <option value="false">No</option>
                          </select>
                        ) : field.field_kind === 'textarea' ? (
                          <textarea
                            id={inputId}
                            className="field-input portal-textarea"
                            rows={3}
                            value={strVal}
                            placeholder={field.placeholder ?? undefined}
                            disabled={isSubmitting}
                            required={field.is_required}
                            onChange={(e) =>
                              setDetailsDraft((prev) => ({
                                ...prev,
                                [field.field_key]: e.target.value,
                              }))
                            }
                          />
                        ) : field.field_kind === 'number' ? (
                          <input
                            id={inputId}
                            type="number"
                            step="any"
                            className="field-input"
                            value={strVal}
                            placeholder={field.placeholder ?? undefined}
                            disabled={isSubmitting}
                            required={field.is_required}
                            onChange={(e) =>
                              setDetailsDraft((prev) => ({
                                ...prev,
                                [field.field_key]: e.target.value,
                              }))
                            }
                          />
                        ) : (
                          <input
                            id={inputId}
                            type="text"
                            className={
                              field.field_kind === 'datetime'
                                ? 'field-input field-input-mono'
                                : 'field-input'
                            }
                            value={strVal}
                            placeholder={
                              field.placeholder ||
                              (field.field_kind === 'datetime'
                                ? 'YYYY-MM-DD or 2026-12-05T09:00:00Z'
                                : undefined)
                            }
                            disabled={isSubmitting}
                            required={field.is_required}
                            onChange={(e) =>
                              setDetailsDraft((prev) => ({
                                ...prev,
                                [field.field_key]: e.target.value,
                              }))
                            }
                          />
                        )}
                      </>
                    )}
                  </div>
                );
              })}
            </div>
          </fieldset>
        )}

        <div className="portal-form-actions">
          <button
            type="button"
            className="btn btn-secondary"
            onClick={onCancel}
            disabled={isSubmitting}
          >
            Cancel
          </button>
          <button
            type="submit"
            className="btn btn-primary portal-action-btn btn-submit-stable"
            disabled={isSubmitting}
          >
            {isSubmitting ? 'Submitting...' : 'Submit Ticket'}
          </button>
        </div>
      </form>
    </section>
  );
}
