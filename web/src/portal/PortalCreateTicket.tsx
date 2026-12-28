import { AlertCircle, ArrowLeft } from 'lucide-react';
import { type FormEvent, useEffect, useId, useMemo, useRef, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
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
import { apiFetch } from '@/shared/api';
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
} from '@/shared/ticketSchema';
import {
  TICKET_TYPE_LABELS,
  type PortalTicketRecord,
  type Priority,
  type TicketSchemaBundle,
} from '@/shared/types';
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
  onCreated: (ticket: PortalTicketRecord) => void;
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
      const created = await apiFetch<PortalTicketRecord>('/api/v1/portal/tickets', {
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
    <Card className="mx-auto w-full max-w-[44rem]" aria-labelledby={headingId}>
      <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-4 border-b border-border pb-5">
        <div className="space-y-1">
          <CardTitle>
            <h2
              id={headingId}
              className="text-xl leading-[1.3] font-bold tracking-tight text-foreground"
            >
              New Request / Inquiry
            </h2>
          </CardTitle>
          <CardDescription className="text-[0.9375rem] leading-relaxed">
            Submit an inquiry for guidance or a service request for provisioning and access.
          </CardDescription>
        </div>
        <Button type="button" variant="outline" onClick={onCancel}>
          <ArrowLeft className="size-4" aria-hidden="true" focusable="false" />
          <span>Back to My Tickets</span>
        </Button>
      </CardHeader>

      <CardContent className="space-y-5">
        {errorMessage ? (
          <Alert variant="destructive">
            <AlertCircle aria-hidden="true" focusable="false" />
            <AlertDescription>{errorMessage}</AlertDescription>
          </Alert>
        ) : null}

        <form className="space-y-5" onSubmit={(e) => void handleSubmit(e)} noValidate>
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <div className="space-y-1.5">
              <Label htmlFor={`${idPrefix}-type`}>Ticket Type</Label>
              <Select
                value={ticketType}
                onValueChange={(value) => handleTypeChange(value as PortalTicketType)}
                disabled={isSubmitting}
              >
                <SelectTrigger id={`${idPrefix}-type`} className="w-full text-base">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {PORTAL_TICKET_TYPES.map((type) => (
                    <SelectItem key={type} value={type}>
                      {TICKET_TYPE_LABELS[type]}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>

            <div className="space-y-1.5">
              <Label htmlFor={`${idPrefix}-priority`}>Priority</Label>
              <Select
                value={priority}
                onValueChange={(value) => setPriority(value as Priority)}
                disabled={isSubmitting}
              >
                <SelectTrigger id={`${idPrefix}-priority`} className="w-full text-base">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {priorityOptions.map((item) => (
                    <SelectItem key={item.id} value={item.option_key}>
                      {item.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          </div>

          <div className="space-y-1.5">
            <Label htmlFor={`${idPrefix}-title`} className="gap-1">
              Title
              <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
                *
              </span>
            </Label>
            <Input
              ref={titleInputRef}
              id={`${idPrefix}-title`}
              type="text"
              className="text-base"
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
              <p
                id={`${idPrefix}-title-error`}
                className="text-xs font-medium text-[var(--color-critical-fg)]"
              >
                {titleError}
              </p>
            ) : null}
          </div>

          <div className="space-y-1.5">
            <Label htmlFor={`${idPrefix}-description`}>Description</Label>
            <Textarea
              id={`${idPrefix}-description`}
              className="min-h-24 text-base"
              rows={4}
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              placeholder="Provide context, error messages, or business justification"
              disabled={isSubmitting}
            />
          </div>

          {visibleDetailFields.length > 0 && (
            <fieldset className="space-y-4 rounded-[var(--radius-control)] border border-border p-4">
              <legend className="px-1.5 text-[0.9375rem] font-semibold text-foreground">
                {ticketType === 'inquiry' ? 'Inquiry Details' : 'Request Details'}
              </legend>

              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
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
                      className={cn('space-y-1.5', isFullWidth && 'sm:col-span-2')}
                    >
                      {field.field_kind === 'multi_select' ? (
                        <fieldset
                          className="rounded-[var(--radius-control)] border border-border px-3 py-2.5"
                          disabled={isSubmitting}
                        >
                          <legend className="px-1 text-sm font-medium text-foreground">
                            {field.label}
                            {field.is_required ? (
                              <span
                                className="ms-1 text-[var(--color-critical-fg)]"
                                aria-hidden="true"
                              >
                                *
                              </span>
                            ) : null}
                          </legend>
                          <div className="flex flex-wrap gap-4 pt-1">
                            {getDetailFieldOptions(field, arrVal).map((opt) => {
                              const checked = arrVal.includes(opt.option_key);
                              const checkboxId = `${inputId}-${opt.option_key}`;
                              return (
                                <div key={opt.id} className="flex items-center gap-2">
                                  <Checkbox
                                    id={checkboxId}
                                    checked={checked}
                                    disabled={isSubmitting}
                                    onCheckedChange={(nextChecked) => {
                                      const isChecked = nextChecked === true;
                                      const next = isChecked
                                        ? Array.from(new Set([...arrVal, opt.option_key]))
                                        : arrVal.filter((k) => k !== opt.option_key);
                                      setDetailsDraft((prev) => ({
                                        ...prev,
                                        [field.field_key]: next,
                                      }));
                                    }}
                                  />
                                  <Label
                                    htmlFor={checkboxId}
                                    className="cursor-pointer font-normal"
                                  >
                                    {formatDetailOptionLabel(field, opt.option_key)}
                                  </Label>
                                </div>
                              );
                            })}
                          </div>
                        </fieldset>
                      ) : (
                        <>
                          <Label htmlFor={inputId} className="gap-1">
                            {field.label}
                            {field.is_required ? (
                              <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
                                *
                              </span>
                            ) : null}
                          </Label>

                          {field.field_kind === 'select' ? (
                            <Select
                              value={toSelectValue(strVal)}
                              disabled={isSubmitting}
                              required={field.is_required}
                              onValueChange={(next) =>
                                setDetailsDraft((prev) => ({
                                  ...prev,
                                  [field.field_key]: fromSelectValue(next),
                                }))
                              }
                            >
                              <SelectTrigger id={inputId} className="w-full text-base">
                                <SelectValue />
                              </SelectTrigger>
                              <SelectContent>
                                <SelectItem value={toSelectValue('')}>Not set</SelectItem>
                                {getDetailFieldOptions(field, strVal ? [strVal] : []).map((opt) => (
                                  <SelectItem key={opt.id} value={opt.option_key}>
                                    {formatDetailOptionLabel(field, opt.option_key)}
                                  </SelectItem>
                                ))}
                              </SelectContent>
                            </Select>
                          ) : field.field_kind === 'boolean' ? (
                            <Select
                              value={toSelectValue(strVal)}
                              disabled={isSubmitting}
                              required={field.is_required}
                              onValueChange={(next) =>
                                setDetailsDraft((prev) => ({
                                  ...prev,
                                  [field.field_key]: fromSelectValue(next),
                                }))
                              }
                            >
                              <SelectTrigger id={inputId} className="w-full text-base">
                                <SelectValue />
                              </SelectTrigger>
                              <SelectContent>
                                <SelectItem value={toSelectValue('')}>Not set</SelectItem>
                                <SelectItem value="true">Yes</SelectItem>
                                <SelectItem value="false">No</SelectItem>
                              </SelectContent>
                            </Select>
                          ) : field.field_kind === 'textarea' ? (
                            <Textarea
                              id={inputId}
                              className="min-h-24 text-base"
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
                            <Input
                              id={inputId}
                              type="number"
                              step="any"
                              className="text-base tabular-nums"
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
                            <Input
                              id={inputId}
                              type="text"
                              className={cn(
                                'text-base',
                                field.field_kind === 'datetime' && 'font-mono tabular-nums',
                              )}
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

          <div className="flex flex-wrap justify-end gap-3 pt-1">
            <Button
              type="button"
              variant="outline"
              onClick={onCancel}
              disabled={isSubmitting}
            >
              Cancel
            </Button>
            <Button type="submit" className="min-w-34" disabled={isSubmitting}>
              {isSubmitting ? 'Submitting...' : 'Submit Ticket'}
            </Button>
          </div>
        </form>
      </CardContent>
    </Card>
  );
}
