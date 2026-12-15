import { usePowerSyncOrNull } from '@powersync/react';
import type { CommonPowerSyncDatabase } from '@powersync/web';
import { type FormEvent, useEffect, useId, useMemo, useRef, useState } from 'react';
import {
  DEFAULT_TICKET_SCHEMA,
  buildDynamicDetailsDraft,
  buildDynamicDetailsPayload,
  getDefaultPriority,
  getDetailFields,
  getInitialStatus,
  getPriorityOptions,
  getStatusOptions,
  type DetailDraftValue,
} from '../../shared/ticketSchema';
import {
  TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type Priority,
  type TicketStatus,
  type TicketType,
  type UserRecord,
} from '../../shared/types';
import { useOpsTicketSchema } from '../TicketSchemaContext';
import { createTicketOptimistic } from '../sync/mutations';
import { syncModalDialogOpen } from '../ticketFieldMeta';
import { TicketDetailsFields } from './TicketDetailsFields';

export interface CreateTicketModalProps {
  open: boolean;
  onClose: () => void;
  initialTicketType?: TicketType;
  users: UserRecord[];
  operators: UserRecord[];
  currentUserId: string;
  onCreated?: (ticketId: string) => void;
  db?: CommonPowerSyncDatabase;
}

export function CreateTicketModal({
  open,
  onClose,
  initialTicketType = 'incident',
  users,
  operators,
  currentUserId,
  onCreated,
  db: dbProp,
}: CreateTicketModalProps) {
  const contextDb = usePowerSyncOrNull();
  const db = dbProp ?? contextDb;
  const schema = useOpsTicketSchema();
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const titleInputRef = useRef<HTMLInputElement | null>(null);
  const headingId = useId();
  const idPrefix = useId();

  const [ticketType, setTicketType] = useState<TicketType>(initialTicketType);
  const [title, setTitle] = useState('');
  const [description, setDescription] = useState('');
  const [status, setStatus] = useState<string>(() => getInitialStatus(schema, initialTicketType));
  const [priority, setPriority] = useState<Priority>(() => getDefaultPriority(schema));
  const [assigneeId, setAssigneeId] = useState<string>('');
  const [isExternalRequester, setIsExternalRequester] = useState(false);
  const [requesterId, setRequesterId] = useState<string>(currentUserId);
  const [requesterEmail, setRequesterEmail] = useState('');
  const [requesterName, setRequesterName] = useState('');
  const [detailsDraft, setDetailsDraft] = useState<Record<string, DetailDraftValue>>(() =>
    buildDynamicDetailsDraft(getDetailFields(schema, initialTicketType), null, {
      applyDefaults: true,
    }),
  );
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  const activeStatusOptions = useMemo(
    () => getStatusOptions(schema, ticketType),
    [schema, ticketType],
  );
  const activePriorityOptions = useMemo(() => getPriorityOptions(schema), [schema]);
  const activeDetailFields = useMemo(
    () => getDetailFields(schema, ticketType),
    [schema, ticketType],
  );

  const wasOpenRef = useRef(false);

  useEffect(() => {
    syncModalDialogOpen(dialogRef.current, open);
    const justOpened = open && !wasOpenRef.current;
    wasOpenRef.current = open;
    if (justOpened) {
      setTicketType(initialTicketType);
      setTitle('');
      setDescription('');
      setStatus(getInitialStatus(schema, initialTicketType));
      setPriority(getDefaultPriority(schema));
      setAssigneeId('');
      const hasUsers = users.length > 0;
      setIsExternalRequester(!hasUsers);
      const defaultUser =
        users.find((u) => u.id === currentUserId) ?? users[0] ?? null;
      setRequesterId(defaultUser?.id ?? currentUserId);
      setRequesterEmail('');
      setRequesterName('');
      setDetailsDraft(
        buildDynamicDetailsDraft(getDetailFields(schema, initialTicketType), null, {
          applyDefaults: true,
        }),
      );
      setErrorMessage(null);
      requestAnimationFrame(() => titleInputRef.current?.focus());
    }
  }, [open, initialTicketType, users, currentUserId, schema]);

  useEffect(() => {
    if (
      !open ||
      (typeof HTMLDialogElement !== 'undefined' &&
        typeof HTMLDialogElement.prototype.showModal === 'function')
    ) {
      return;
    }
    const handleEscape = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        onClose();
      }
    };
    window.addEventListener('keydown', handleEscape);
    return () => window.removeEventListener('keydown', handleEscape);
  }, [open, onClose]);

  function handleTicketTypeChange(nextType: TicketType) {
    setTicketType(nextType);
    setStatus(getInitialStatus(schema, nextType));
    setDetailsDraft(
      buildDynamicDetailsDraft(getDetailFields(schema, nextType), null, { applyDefaults: true }),
    );
    setErrorMessage(null);
  }

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (isSubmitting) {
      return;
    }
    if (!db) {
      setErrorMessage('Local database is not ready yet.');
      return;
    }

    const trimmedTitle = title.trim();
    if (!trimmedTitle) {
      setErrorMessage('Title is required.');
      titleInputRef.current?.focus();
      return;
    }

    let resolvedRequesterId: string | null = null;
    let resolvedRequesterEmail: string | null = null;
    let resolvedRequesterName: string | null = null;

    if (isExternalRequester) {
      const normalizedEmail = requesterEmail.trim().toLowerCase();
      if (!normalizedEmail || !normalizedEmail.includes('@') || /\s/.test(normalizedEmail)) {
        setErrorMessage('Enter a valid requester email address.');
        return;
      }
      resolvedRequesterId = null;
      resolvedRequesterEmail = normalizedEmail;
      resolvedRequesterName = requesterName.trim() || null;
    } else {
      const selectedUser = users.find((u) => u.id === requesterId);
      resolvedRequesterId = requesterId || currentUserId;
      resolvedRequesterEmail = selectedUser?.email.trim().toLowerCase() ?? null;
      resolvedRequesterName = selectedUser?.display_name.trim() ?? null;
    }

    const { details, error: detailsError } = buildDynamicDetailsPayload(
      activeDetailFields,
      detailsDraft,
      { mode: 'create' },
    );
    if (detailsError) {
      setErrorMessage(detailsError);
      return;
    }

    setIsSubmitting(true);
    setErrorMessage(null);
    try {
      const payload = {
        ticket_type: ticketType,
        title: trimmedTitle,
        description: description.trim(),
        status: status as TicketStatus<typeof ticketType>,
        priority,
        requester_id: resolvedRequesterId,
        requester_email: resolvedRequesterEmail,
        requester_name: resolvedRequesterName,
        assignee_id: assigneeId || null,
        details,
      };
      const createdId =
        schema === DEFAULT_TICKET_SCHEMA
          ? await createTicketOptimistic(db, payload)
          : await createTicketOptimistic(db, payload, schema);
      onCreated?.(createdId);
      onClose();
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : 'Unable to create ticket.');
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby={headingId}
      className="ops-dialog ops-create-dialog"
      onClose={() => {
        if (open) {
          onClose();
        }
      }}
    >
      {open && (
        <form onSubmit={handleSubmit} className="ops-dialog-form" noValidate>
          <div className="ops-dialog-header">
            <h1 id={headingId} className="ops-dialog-title">
              New Ticket
            </h1>
            <button
              type="button"
              className="btn btn-secondary ops-btn-compact"
              onClick={onClose}
            >
              Cancel
            </button>
          </div>

          {errorMessage && (
            <div role="alert" className="form-alert">
              {errorMessage}
            </div>
          )}

          <div className="ops-form-grid">
            <div className="ops-field">
              <label htmlFor={`${idPrefix}-type`} className="ops-field-label">
                Ticket Type
              </label>
              <select
                id={`${idPrefix}-type`}
                className="ops-input"
                value={ticketType}
                onChange={(event) => handleTicketTypeChange(event.target.value as TicketType)}
              >
                {TICKET_TYPES.map((type) => (
                  <option key={type} value={type}>
                    {TICKET_TYPE_LABELS[type]}
                  </option>
                ))}
              </select>
            </div>

            <div className="ops-field">
              <label htmlFor={`${idPrefix}-status`} className="ops-field-label">
                Status
              </label>
              <select
                id={`${idPrefix}-status`}
                className="ops-input"
                value={status}
                onChange={(event) => setStatus(event.target.value)}
              >
                {activeStatusOptions.map((item) => (
                  <option key={item.id} value={item.option_key}>
                    {item.label}
                  </option>
                ))}
              </select>
            </div>

            <div className="ops-field">
              <label htmlFor={`${idPrefix}-priority`} className="ops-field-label">
                Priority
              </label>
              <select
                id={`${idPrefix}-priority`}
                className="ops-input"
                value={priority}
                onChange={(event) => setPriority(event.target.value as Priority)}
              >
                {activePriorityOptions.map((item) => (
                  <option key={item.id} value={item.option_key}>
                    {item.label}
                  </option>
                ))}
              </select>
            </div>

            <div className="ops-field">
              <label htmlFor={`${idPrefix}-assignee`} className="ops-field-label">
                Assignee
              </label>
              <select
                id={`${idPrefix}-assignee`}
                className="ops-input"
                value={assigneeId}
                onChange={(event) => setAssigneeId(event.target.value)}
              >
                <option value="">Unassigned</option>
                {operators.map((op) => (
                  <option key={op.id} value={op.id}>
                    {op.display_name}
                  </option>
                ))}
              </select>
            </div>
          </div>

          <div className="ops-field">
            <label htmlFor={`${idPrefix}-title`} className="ops-field-label">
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
              required
              autoFocus
              className="ops-input"
              placeholder="Concise summary of the ticket"
              value={title}
              onChange={(event) => setTitle(event.target.value)}
            />
          </div>

          <div className="ops-field">
            <label htmlFor={`${idPrefix}-description`} className="ops-field-label">
              Description
            </label>
            <textarea
              id={`${idPrefix}-description`}
              className="ops-textarea"
              rows={3}
              value={description}
              onChange={(event) => setDescription(event.target.value)}
            />
          </div>

          <fieldset className="ops-fieldset">
            <legend className="ops-fieldset-legend">Requester</legend>
            <label className="ops-checkbox-row">
              <input
                type="checkbox"
                checked={isExternalRequester}
                onChange={(event) => setIsExternalRequester(event.target.checked)}
              />
              <span>Unregistered / External Requester</span>
            </label>

            {isExternalRequester ? (
              <div className="ops-form-grid">
                <div className="ops-field">
                  <label htmlFor={`${idPrefix}-req-email`} className="ops-field-label">
                    Requester Email
                    <span className="ops-required-mark" aria-hidden="true">
                      {' '}
                      *
                    </span>
                  </label>
                  <input
                    id={`${idPrefix}-req-email`}
                    type="email"
                    required
                    className="ops-input"
                    placeholder="user@example.com"
                    value={requesterEmail}
                    onChange={(event) => setRequesterEmail(event.target.value)}
                  />
                </div>
                <div className="ops-field">
                  <label htmlFor={`${idPrefix}-req-name`} className="ops-field-label">
                    Requester Name
                  </label>
                  <input
                    id={`${idPrefix}-req-name`}
                    type="text"
                    className="ops-input"
                    placeholder="Optional display name"
                    value={requesterName}
                    onChange={(event) => setRequesterName(event.target.value)}
                  />
                </div>
              </div>
            ) : (
              <div className="ops-field">
                <label htmlFor={`${idPrefix}-req-user`} className="ops-field-label">
                  Registered User
                </label>
                <select
                  id={`${idPrefix}-req-user`}
                  className="ops-input"
                  value={requesterId}
                  onChange={(event) => setRequesterId(event.target.value)}
                >
                  {users.map((user) => (
                    <option key={user.id} value={user.id}>
                      {user.display_name} ({user.email})
                    </option>
                  ))}
                </select>
              </div>
            )}
          </fieldset>

          <fieldset className="ops-fieldset">
            <legend className="ops-fieldset-legend">
              {TICKET_TYPE_LABELS[ticketType]} Details
            </legend>
            <TicketDetailsFields
              idPrefix={`${idPrefix}-detail`}
              ticketType={ticketType}
              fields={activeDetailFields}
              values={detailsDraft}
              onChange={(key, value) =>
                setDetailsDraft((prev) => ({ ...prev, [key]: value }))
              }
            />
          </fieldset>

          <div className="ops-dialog-actions">
            <button type="button" className="btn btn-secondary" onClick={onClose}>
              Cancel
            </button>
            <button
              type="submit"
              className="btn btn-primary btn-submit-stable"
              disabled={isSubmitting}
            >
              {isSubmitting ? 'Creating...' : 'Create Ticket'}
            </button>
          </div>
        </form>
      )}
    </dialog>
  );
}
