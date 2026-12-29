import { usePowerSyncOrNull } from '@powersync/react';
import type { CommonPowerSyncDatabase } from '@powersync/web';
import { AlertTriangle } from 'lucide-react';
import { type FormEvent, useEffect, useId, useMemo, useRef, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Switch } from '@/components/ui/switch';
import { Textarea } from '@/components/ui/textarea';
import { fromSelectValue, toSelectValue } from '@/lib/utils';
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
} from '@/shared/ticketSchema';
import {
  validateTicketDescriptionLength,
  validateTicketTitleLength,
} from '@/shared/ticketTextLimits';
import {
  TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type Priority,
  type TicketStatus,
  type TicketType,
  type UserRecord,
} from '@/shared/types';
import { useOpsTicketSchema } from '../TicketSchemaContext';
import { createTicketOptimistic } from '../sync/mutations';
import { TicketDetailsFields } from './TicketDetailsFields';

/** Props for {@link CreateTicketModal}. */
export interface CreateTicketModalProps {
  /** Whether the Create Ticket dialog is currently open. */
  open: boolean;
  /** Callback invoked when the dialog should close (Cancel, Escape, or outside click). */
  onClose: () => void;
  /** Default ITSM ticket type seeded when opening from a filtered queue. */
  initialTicketType?: TicketType;
  /** Directory of registered users available for requester selection. */
  users: UserRecord[];
  /** Directory of active operators and admins available for assignment. */
  operators: UserRecord[];
  /** Currently signed-in operator user ID used as the default registered requester. */
  currentUserId: string;
  /** Optional callback invoked with the newly created ticket ID after optimistic insertion. */
  onCreated?: (ticketId: string) => void;
  /** Optional PowerSync database override (primarily for tests). */
  db?: CommonPowerSyncDatabase;
}

/**
 * Operator Workbench modal dialog built on shadcn `Dialog` for creating new local-first
 * tickets with dynamic `tickets.details` fields and registered/external requester support.
 */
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
  const titleInputRef = useRef<HTMLInputElement | null>(null);
  const descriptionInputRef = useRef<HTMLTextAreaElement | null>(null);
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
  const titleLengthError = validateTicketTitleLength(title);
  const descriptionLengthError = validateTicketDescriptionLength(description.trim());

  const wasOpenRef = useRef(false);

  useEffect(() => {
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
      const defaultUser = users.find((u) => u.id === currentUserId) ?? users[0] ?? null;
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
    const titleError = validateTicketTitleLength(trimmedTitle);
    if (titleError) {
      setErrorMessage(titleError);
      titleInputRef.current?.focus();
      return;
    }

    const trimmedDescription = description.trim();
    const descriptionError = validateTicketDescriptionLength(trimmedDescription);
    if (descriptionError) {
      setErrorMessage(descriptionError);
      descriptionInputRef.current?.focus();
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
        description: trimmedDescription,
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
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) {
          onClose();
        }
      }}
    >
      <DialogContent
        className="max-h-[90dvh] overflow-y-auto sm:max-w-[44rem]"
        onOpenAutoFocus={(event) => {
          event.preventDefault();
          titleInputRef.current?.focus();
        }}
      >
        <DialogHeader>
          <DialogTitle>New Ticket</DialogTitle>
          <DialogDescription>
            Create an active ticket in the local workbench queue.
          </DialogDescription>
        </DialogHeader>

        <form onSubmit={handleSubmit} className="flex flex-col gap-4" noValidate>
          {errorMessage && (
            <Alert variant="destructive">
              <AlertTriangle aria-hidden="true" focusable="false" />
              <AlertDescription>{errorMessage}</AlertDescription>
            </Alert>
          )}

          <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2">
            <div className="flex min-w-0 flex-col gap-1.5">
              <Label
                htmlFor={`${idPrefix}-type`}
                className="text-[0.78125rem] font-semibold text-muted-foreground"
              >
                Ticket Type
              </Label>
              <Select
                value={ticketType}
                onValueChange={(next) => handleTicketTypeChange(next as TicketType)}
              >
                <SelectTrigger id={`${idPrefix}-type`} className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {TICKET_TYPES.map((type) => (
                    <SelectItem key={type} value={type}>
                      {TICKET_TYPE_LABELS[type]}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>

            <div className="flex min-w-0 flex-col gap-1.5">
              <Label
                htmlFor={`${idPrefix}-status`}
                className="text-[0.78125rem] font-semibold text-muted-foreground"
              >
                Status
              </Label>
              <Select
                value={toSelectValue(status)}
                onValueChange={(next) => setStatus(fromSelectValue(next))}
              >
                <SelectTrigger id={`${idPrefix}-status`} className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {activeStatusOptions.map((item) => (
                    <SelectItem key={item.id} value={toSelectValue(item.option_key)}>
                      {item.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>

            <div className="flex min-w-0 flex-col gap-1.5">
              <Label
                htmlFor={`${idPrefix}-priority`}
                className="text-[0.78125rem] font-semibold text-muted-foreground"
              >
                Priority
              </Label>
              <Select
                value={toSelectValue(priority)}
                onValueChange={(next) => setPriority(fromSelectValue(next) as Priority)}
              >
                <SelectTrigger id={`${idPrefix}-priority`} className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {activePriorityOptions.map((item) => (
                    <SelectItem key={item.id} value={toSelectValue(item.option_key)}>
                      {item.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>

            <div className="flex min-w-0 flex-col gap-1.5">
              <Label
                htmlFor={`${idPrefix}-assignee`}
                className="text-[0.78125rem] font-semibold text-muted-foreground"
              >
                Assignee
              </Label>
              <Select
                value={toSelectValue(assigneeId)}
                onValueChange={(next) => setAssigneeId(fromSelectValue(next))}
              >
                <SelectTrigger id={`${idPrefix}-assignee`} className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value={toSelectValue('')}>Unassigned</SelectItem>
                  {operators.map((op) => (
                    <SelectItem key={op.id} value={toSelectValue(op.id)}>
                      {op.display_name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          </div>

          <div className="flex flex-col gap-1.5">
            <Label
              htmlFor={`${idPrefix}-title`}
              className="gap-1 text-[0.78125rem] font-semibold text-muted-foreground"
            >
              <span>Title</span>
              <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
                *
              </span>
            </Label>
            <Input
              ref={titleInputRef}
              id={`${idPrefix}-title`}
              type="text"
              required
              autoFocus
              placeholder="Concise summary of the ticket"
              value={title}
              aria-invalid={titleLengthError ? true : undefined}
              aria-describedby={titleLengthError ? `${idPrefix}-title-error` : undefined}
              onChange={(event) => setTitle(event.target.value)}
            />
            {titleLengthError && (
              <p
                id={`${idPrefix}-title-error`}
                className="text-xs font-medium text-[var(--color-critical-fg)] tabular-nums"
              >
                {titleLengthError}
              </p>
            )}
          </div>

          <div className="flex flex-col gap-1.5">
            <Label
              htmlFor={`${idPrefix}-description`}
              className="text-[0.78125rem] font-semibold text-muted-foreground"
            >
              Description
            </Label>
            <Textarea
              ref={descriptionInputRef}
              id={`${idPrefix}-description`}
              rows={3}
              className="min-h-[4.5rem]"
              value={description}
              aria-invalid={descriptionLengthError ? true : undefined}
              aria-describedby={
                descriptionLengthError ? `${idPrefix}-description-error` : undefined
              }
              onChange={(event) => setDescription(event.target.value)}
            />
            {descriptionLengthError && (
              <p
                id={`${idPrefix}-description-error`}
                className="text-xs font-medium text-[var(--color-critical-fg)] tabular-nums"
              >
                {descriptionLengthError}
              </p>
            )}
          </div>

          <fieldset className="flex flex-col gap-3 rounded-[var(--radius-control)] border border-border p-3.5">
            <legend className="px-1.5 text-sm font-semibold text-foreground">Requester</legend>
            <div className="flex items-center gap-2.5">
              <Switch
                id={`${idPrefix}-external-requester`}
                checked={isExternalRequester}
                onCheckedChange={setIsExternalRequester}
              />
              <Label
                htmlFor={`${idPrefix}-external-requester`}
                className="cursor-pointer text-sm font-semibold text-foreground"
              >
                Unregistered / External Requester
              </Label>
            </div>

            {isExternalRequester ? (
              <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2">
                <div className="flex min-w-0 flex-col gap-1.5">
                  <Label
                    htmlFor={`${idPrefix}-req-email`}
                    className="gap-1 text-[0.78125rem] font-semibold text-muted-foreground"
                  >
                    <span>Requester Email</span>
                    <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
                      *
                    </span>
                  </Label>
                  <Input
                    id={`${idPrefix}-req-email`}
                    type="email"
                    required
                    placeholder="user@example.com"
                    value={requesterEmail}
                    onChange={(event) => setRequesterEmail(event.target.value)}
                  />
                </div>
                <div className="flex min-w-0 flex-col gap-1.5">
                  <Label
                    htmlFor={`${idPrefix}-req-name`}
                    className="text-[0.78125rem] font-semibold text-muted-foreground"
                  >
                    Requester Name
                  </Label>
                  <Input
                    id={`${idPrefix}-req-name`}
                    type="text"
                    placeholder="Optional display name"
                    value={requesterName}
                    onChange={(event) => setRequesterName(event.target.value)}
                  />
                </div>
              </div>
            ) : (
              <div className="flex min-w-0 flex-col gap-1.5">
                <Label
                  htmlFor={`${idPrefix}-req-user`}
                  className="text-[0.78125rem] font-semibold text-muted-foreground"
                >
                  Registered User
                </Label>
                <Select
                  value={toSelectValue(requesterId)}
                  disabled={users.length === 0}
                  onValueChange={(next) => setRequesterId(fromSelectValue(next))}
                >
                  <SelectTrigger id={`${idPrefix}-req-user`} className="w-full">
                    <SelectValue placeholder="No registered users" />
                  </SelectTrigger>
                  <SelectContent>
                    {users.length === 0 ? (
                      <SelectItem value={toSelectValue('')}>No registered users</SelectItem>
                    ) : (
                      users.map((user) => (
                        <SelectItem key={user.id} value={toSelectValue(user.id)}>
                          {user.display_name} ({user.email})
                        </SelectItem>
                      ))
                    )}
                  </SelectContent>
                </Select>
              </div>
            )}
          </fieldset>

          <fieldset className="flex flex-col gap-3 rounded-[var(--radius-control)] border border-border p-3.5">
            <legend className="px-1.5 text-sm font-semibold text-foreground">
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

          <DialogFooter className="pt-1">
            <Button type="button" variant="outline" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" className="min-w-28" disabled={isSubmitting}>
              {isSubmitting ? 'Creating...' : 'Create Ticket'}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
