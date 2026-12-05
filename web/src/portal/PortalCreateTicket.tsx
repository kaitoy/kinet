import { type FormEvent, useEffect, useId, useRef, useState } from 'react';
import { apiFetch } from '../shared/api';
import {
  PRIORITIES,
  TICKET_TYPE_LABELS,
  type Priority,
  type TicketRecord,
} from '../shared/types';
import {
  PORTAL_TICKET_TYPES,
  type PortalTicketType,
  formatPortalLabel,
  getPortalErrorMessage,
  isAbortError,
  isValidIso8601Input,
} from './portalFormat';

export interface PortalCreateTicketProps {
  onCreated: (ticket: TicketRecord) => void;
  onCancel: () => void;
}

export function PortalCreateTicket({ onCreated, onCancel }: PortalCreateTicketProps) {
  const headingId = useId();
  const idPrefix = useId();
  const submitControllerRef = useRef<AbortController | null>(null);

  const [ticketType, setTicketType] = useState<PortalTicketType>('inquiry');
  const [title, setTitle] = useState('');
  const [description, setDescription] = useState('');
  const [priority, setPriority] = useState<Priority>('medium');

  // Inquiry-specific field
  const [inquiryCategory, setInquiryCategory] = useState('');

  // Request-specific fields
  const [requestCategory, setRequestCategory] = useState('');
  const [targetSystem, setTargetSystem] = useState('');
  const [requestedDueAt, setRequestedDueAt] = useState('');

  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [dueDateError, setDueDateError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  useEffect(() => {
    return () => {
      submitControllerRef.current?.abort();
    };
  }, []);

  const handleTypeChange = (nextType: PortalTicketType) => {
    setTicketType(nextType);
    setErrorMessage(null);
    setDueDateError(null);
  };

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setErrorMessage(null);
    setDueDateError(null);

    const trimmedTitle = title.trim();
    if (!trimmedTitle) {
      setErrorMessage('Title is required.');
      return;
    }

    const details: Record<string, string> = {};
    if (ticketType === 'inquiry') {
      const trimmedCategory = inquiryCategory.trim();
      if (trimmedCategory) {
        details.category = trimmedCategory;
      }
    } else {
      const trimmedRequestCategory = requestCategory.trim();
      if (trimmedRequestCategory) {
        details.request_category = trimmedRequestCategory;
      }
      const trimmedTargetSystem = targetSystem.trim();
      if (trimmedTargetSystem) {
        details.target_system = trimmedTargetSystem;
      }
      const trimmedDueAt = requestedDueAt.trim();
      if (trimmedDueAt) {
        if (!isValidIso8601Input(trimmedDueAt)) {
          const message =
            'Requested Due At must be a valid ISO-8601 date or timestamp (e.g. 2026-12-10 or 2026-12-10T17:00:00Z).';
          setDueDateError(message);
          setErrorMessage(message);
          return;
        }
        details.requested_due_at = trimmedDueAt;
      }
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
    <section className="shell-panel portal-panel" aria-labelledby={headingId}>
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
              {PRIORITIES.map((item) => (
                <option key={item} value={item}>
                  {formatPortalLabel(item)}
                </option>
              ))}
            </select>
          </div>
        </div>

        <div className="field-group">
          <label htmlFor={`${idPrefix}-title`} className="field-label">
            Title
          </label>
          <input
            id={`${idPrefix}-title`}
            type="text"
            className="field-input"
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            placeholder="Brief summary of your question or request"
            disabled={isSubmitting}
            required
          />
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

        <fieldset className="ops-fieldset">
          <legend className="ops-fieldset-legend">
            {ticketType === 'inquiry' ? 'Inquiry Details' : 'Request Details'}
          </legend>

          {ticketType === 'inquiry' ? (
            <div className="field-group portal-fieldset-field">
              <label htmlFor={`${idPrefix}-category`} className="field-label">
                Category
              </label>
              <input
                id={`${idPrefix}-category`}
                type="text"
                className="field-input"
                value={inquiryCategory}
                onChange={(e) => setInquiryCategory(e.target.value)}
                placeholder="e.g. billing, access, vpn"
                disabled={isSubmitting}
              />
            </div>
          ) : (
            <div className="portal-form-grid">
              <div className="field-group portal-fieldset-field">
                <label htmlFor={`${idPrefix}-request-category`} className="field-label">
                  Request Category
                </label>
                <input
                  id={`${idPrefix}-request-category`}
                  type="text"
                  className="field-input"
                  value={requestCategory}
                  onChange={(e) => setRequestCategory(e.target.value)}
                  placeholder="e.g. access, hardware, account"
                  disabled={isSubmitting}
                />
              </div>

              <div className="field-group portal-fieldset-field">
                <label htmlFor={`${idPrefix}-target-system`} className="field-label">
                  Target System
                </label>
                <input
                  id={`${idPrefix}-target-system`}
                  type="text"
                  className="field-input"
                  value={targetSystem}
                  onChange={(e) => setTargetSystem(e.target.value)}
                  placeholder="e.g. github, okta, aws"
                  disabled={isSubmitting}
                />
              </div>

              <div className="field-group portal-fieldset-field portal-field-full">
                <label htmlFor={`${idPrefix}-requested-due-at`} className="field-label">
                  Requested Due At
                </label>
                <input
                  id={`${idPrefix}-requested-due-at`}
                  type="text"
                  className="field-input"
                  value={requestedDueAt}
                  onChange={(e) => {
                    setRequestedDueAt(e.target.value);
                    if (dueDateError) {
                      setDueDateError(null);
                    }
                  }}
                  placeholder="e.g. 2026-12-10 or 2026-12-10T17:00:00Z"
                  aria-invalid={dueDateError ? 'true' : undefined}
                  aria-describedby={dueDateError ? `${idPrefix}-due-error` : undefined}
                  disabled={isSubmitting}
                />
                {dueDateError ? (
                  <span id={`${idPrefix}-due-error`} className="field-error">
                    {dueDateError}
                  </span>
                ) : null}
              </div>
            </div>
          )}
        </fieldset>

        <div className="portal-form-actions">
          <button type="button" className="btn btn-secondary" onClick={onCancel} disabled={isSubmitting}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary portal-action-btn" disabled={isSubmitting}>
            {isSubmitting ? 'Submitting...' : 'Submit Ticket'}
          </button>
        </div>
      </form>
    </section>
  );
}
