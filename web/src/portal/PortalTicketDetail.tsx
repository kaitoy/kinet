import { AlertCircle, ArrowLeft, CheckCircle2, Info, Send } from 'lucide-react';
import {
  type FormEvent,
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
} from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { Label } from '@/components/ui/label';
import { ListMore } from '@/components/ui/list-more';
import { RetryAlert } from '@/components/ui/retry-alert';
import { Separator } from '@/components/ui/separator';
import { Skeleton } from '@/components/ui/skeleton';
import { Textarea } from '@/components/ui/textarea';
import {
  PriorityBadge,
  StatusPill,
  TicketTypeBadge,
  useDelayedPending,
} from '@/shared/DesignPrimitives';
import { UserAvatar } from '@/shared/UserAvatar';
import {
  AttachmentDropzone,
  AttachmentList,
  AttachmentUploadList,
  pasteFilesHandler,
  useAttachmentSettings,
  useAttachmentUploadQueue,
} from '@/shared/Attachments';
import { apiFetch } from '@/shared/api';
import {
  DEFAULT_TICKET_SCHEMA,
  formatDetailDisplayValue,
  formatStatusLabel,
  getDetailFields,
  getStatusOptions,
  isClosedStatusFromSchema,
  isInitialStatusFromSchema,
} from '@/shared/ticketSchema';
import type {
  PortalTicketRecord,
  TicketAttachmentRecord,
  TicketCommentRecord,
  TicketSchemaBundle,
  TicketStatus,
} from '@/shared/types';
import { formatTimestamp } from '@/shared/formatTimestamp';
import { useGrowingList } from '@/shared/useGrowingList';
import {
  getPortalErrorMessage,
  isAbortError,
} from './portalFormat';
import { PortalParticipants } from './PortalParticipants';

interface PortalTicketDetailResponse {
  ticket: PortalTicketRecord;
}

interface PortalCommentResponse {
  comment: TicketCommentRecord;
  ticket_status: string;
}

/** Props for {@link PortalTicketDetail}. */
export interface PortalTicketDetailProps {
  /** Identifier of the ticket being viewed. */
  ticketId: string;
  /** Active portal ticket schema (defaults to {@link DEFAULT_TICKET_SCHEMA}). */
  schema?: TicketSchemaBundle;
  /** Callback invoked when returning to the ticket list. */
  onBack: () => void;
  /** Optional callback notified whenever the ticket changes via reply or cancellation. */
  onTicketUpdated?: (ticket: PortalTicketRecord) => void;
  /**
   * Signed-in requester ID. Participants (non-owners) lose the cancel action; owners get the
   * participant management card.
   */
  currentUserId: string;
}

/**
 * Requester Portal ticket detail view showing metadata, requester-visible fields,
 * public-only comments, auto-resuming replies, conditional initial-status cancellation, and
 * (for the owner) participant management.
 */
export function PortalTicketDetail({
  ticketId,
  schema = DEFAULT_TICKET_SCHEMA,
  onBack,
  onTicketUpdated,
  currentUserId,
}: PortalTicketDetailProps) {
  const replyInputId = useId();
  const detailControllerRef = useRef<AbortController | null>(null);
  const mutationControllerRef = useRef<AbortController | null>(null);

  const [ticket, setTicket] = useState<PortalTicketRecord | null>(null);
  const base = `/api/v1/portal/tickets/${encodeURIComponent(ticketId)}`;
  const [reloadKey, setReloadKey] = useState(0);
  const comments = useGrowingList<TicketCommentRecord>(`${base}/comments`, {
    newestFirst: true,
    reloadKey,
  });
  const publicComments = comments.items.filter((c) => c.visibility === 'public');
  const attachments = useGrowingList<TicketAttachmentRecord>(`${base}/attachments`, { reloadKey });
  const attachmentSettings = useAttachmentSettings();
  const uploadQueue = useAttachmentUploadQueue({
    workspace: 'portal',
    ticketId: ticket?.id ?? null,
    settings: attachmentSettings,
    onUploaded: attachments.append,
  });
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);

  const [replyBody, setReplyBody] = useState('');
  const [actionError, setActionError] = useState<string | null>(null);
  const [statusNotice, setStatusNotice] = useState<string | null>(null);
  const [isSendingReply, setIsSendingReply] = useState(false);
  const [isCancelling, setIsCancelling] = useState(false);
  const showDetailLoading = useDelayedPending(loading && !ticket);

  const loadTicketDetail = useCallback(() => {
    detailControllerRef.current?.abort();
    const controller = new AbortController();
    detailControllerRef.current = controller;

    setLoading(true);
    setLoadError(null);

    void apiFetch<PortalTicketDetailResponse>(base, { signal: controller.signal })
      .then((data) => {
        if (controller.signal.aborted) {
          return;
        }
        setTicket(data.ticket);
      })
      .catch((err) => {
        if (isAbortError(err) || controller.signal.aborted) {
          return;
        }
        setLoadError(getPortalErrorMessage(err, 'Unable to load ticket details.'));
      })
      .finally(() => {
        if (!controller.signal.aborted) {
          setLoading(false);
        }
      });
  }, [base]);

  useEffect(() => {
    setTicket(null);
    setReplyBody('');
    setActionError(null);
    setStatusNotice(null);
    setIsSendingReply(false);
    setIsCancelling(false);
    loadTicketDetail();

    return () => {
      detailControllerRef.current?.abort();
      mutationControllerRef.current?.abort();
    };
  }, [loadTicketDetail]);

  const handleRetry = () => {
    loadTicketDetail();
    setReloadKey((key) => key + 1);
  };

  const handleCancelTicket = async () => {
    if (!ticket || !isInitialStatusFromSchema(schema, ticket.ticket_type, ticket.status)) {
      return;
    }

    mutationControllerRef.current?.abort();
    const controller = new AbortController();
    mutationControllerRef.current = controller;

    setIsCancelling(true);
    setActionError(null);
    setStatusNotice(null);

    try {
      const updated = await apiFetch<PortalTicketRecord>(
        `/api/v1/portal/tickets/${encodeURIComponent(ticket.id)}/cancel`,
        {
          method: 'POST',
          signal: controller.signal,
        },
      );
      if (controller.signal.aborted) {
        return;
      }
      setTicket(updated);
      setStatusNotice('Ticket has been cancelled.');
      onTicketUpdated?.(updated);
    } catch (err) {
      if (isAbortError(err) || controller.signal.aborted) {
        return;
      }
      setActionError(getPortalErrorMessage(err, 'Unable to cancel ticket.'));
    } finally {
      if (!controller.signal.aborted) {
        setIsCancelling(false);
      }
    }
  };

  const handleUploadFiles = (files: File[]) => {
    if (!ticket || !attachmentSettings?.enabled) {
      return;
    }
    setStatusNotice(null);
    setActionError(uploadQueue.enqueue(files));
  };

  const handleReplySubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!ticket) {
      return;
    }

    const trimmed = replyBody.trim();
    if (!trimmed) {
      setActionError('Please enter a reply before sending.');
      return;
    }

    mutationControllerRef.current?.abort();
    const controller = new AbortController();
    mutationControllerRef.current = controller;

    setIsSendingReply(true);
    setActionError(null);
    setStatusNotice(null);

    const previousStatus = ticket.status;

    try {
      const result = await apiFetch<PortalCommentResponse>(
        `/api/v1/portal/tickets/${encodeURIComponent(ticket.id)}/comments`,
        {
          method: 'POST',
          body: JSON.stringify({ body: trimmed }),
          signal: controller.signal,
        },
      );
      if (controller.signal.aborted) {
        return;
      }

      comments.append(result.comment);
      setReplyBody('');

      if (result.ticket_status !== previousStatus) {
        const nextTicket: PortalTicketRecord = {
          ...ticket,
          status: result.ticket_status as TicketStatus,
          updated_at: result.comment.created_at,
        };
        setTicket(nextTicket);
        onTicketUpdated?.(nextTicket);

        if (previousStatus === 'waiting_on_requester' && result.ticket_status === 'in_progress') {
          const fromLabel = formatStatusLabel(schema, ticket.ticket_type, previousStatus);
          const toLabel = formatStatusLabel(schema, ticket.ticket_type, result.ticket_status);
          setStatusNotice(
            `Reply posted. Status automatically resumed from ${fromLabel} to ${toLabel}.`,
          );
        } else {
          setStatusNotice(
            `Reply posted. Status updated to ${formatStatusLabel(schema, ticket.ticket_type, result.ticket_status)}.`,
          );
        }
      }
    } catch (err) {
      if (isAbortError(err) || controller.signal.aborted) {
        return;
      }
      setActionError(getPortalErrorMessage(err, 'Unable to send reply.'));
    } finally {
      if (!controller.signal.aborted) {
        setIsSendingReply(false);
      }
    }
  };

  if (loading && !ticket) {
    return (
      <Card>
        <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-3">
          <Button type="button" variant="outline" onClick={onBack}>
            <ArrowLeft className="size-4" aria-hidden="true" focusable="false" />
            <span>Back to My Tickets</span>
          </Button>
        </CardHeader>
        {showDetailLoading ? (
          <CardContent>
            <div
              role="status"
              aria-busy="true"
              aria-label="Loading ticket details"
              className="space-y-4 py-2"
            >
              <span className="sr-only">Loading ticket details...</span>
              <div aria-hidden="true" className="space-y-3">
                <div className="flex flex-wrap items-center gap-2">
                  <Skeleton className="h-5 w-20" />
                  <Skeleton className="h-5 w-20 rounded-full" />
                  <Skeleton className="h-5 w-24 rounded-full" />
                </div>
                <Skeleton className="h-7 w-2/3" />
                <Skeleton className="h-16 w-full" />
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                  <Skeleton className="h-14 w-full" />
                  <Skeleton className="h-14 w-full" />
                  <Skeleton className="h-14 w-full" />
                </div>
              </div>
            </div>
          </CardContent>
        ) : null}
      </Card>
    );
  }

  if (loadError || !ticket) {
    return (
      <Card>
        <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-3">
          <Button type="button" variant="outline" onClick={onBack}>
            <ArrowLeft className="size-4" aria-hidden="true" focusable="false" />
            <span>Back to My Tickets</span>
          </Button>
        </CardHeader>
        <CardContent>
          <RetryAlert message={loadError ?? 'Ticket not found.'} onRetry={handleRetry} />
        </CardContent>
      </Card>
    );
  }

  const closed = isClosedStatusFromSchema(schema, ticket.ticket_type, ticket.status);
  const isShared = ticket.requester_id !== currentUserId;
  const canCancel =
    !isShared && isInitialStatusFromSchema(schema, ticket.ticket_type, ticket.status);
  const canAutoResume =
    ticket.status === 'waiting_on_requester' &&
    getStatusOptions(schema, ticket.ticket_type).some(
      (opt) => opt.option_key === 'in_progress' && !opt.is_closed,
    );
  const ticketDetails = (ticket.details as Record<string, unknown> | undefined) ?? {};
  const visibleDetailRows = getDetailFields(schema, ticket.ticket_type, {
    requesterOnly: true,
    existingDetails: ticketDetails,
  })
    .map((field) => ({
      id: field.id,
      label: field.label,
      displayValue: formatDetailDisplayValue(field, ticketDetails[field.field_key]),
    }))
    .filter((row): row is { id: string; label: string; displayValue: string } =>
      row.displayValue !== null,
    );

  return (
    <section aria-labelledby="portal-detail-title" className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <Button type="button" variant="outline" onClick={onBack}>
          <ArrowLeft className="size-4" aria-hidden="true" focusable="false" />
          <span>Back to My Tickets</span>
        </Button>
        {canCancel ? (
          <Button
            type="button"
            variant="destructive"
            onClick={() => void handleCancelTicket()}
            disabled={isCancelling || isSendingReply}
          >
            {isCancelling ? 'Cancelling...' : 'Cancel Ticket'}
          </Button>
        ) : null}
      </div>

      {statusNotice ? (
        <Alert
          role="status"
          className="border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)] [&>svg]:text-[var(--color-resolved-fg)] *:data-[slot=alert-description]:text-[var(--color-resolved-fg)]"
        >
          <CheckCircle2 aria-hidden="true" focusable="false" />
          <AlertDescription>{statusNotice}</AlertDescription>
        </Alert>
      ) : null}

      {actionError ? (
        <Alert variant="destructive">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{actionError}</AlertDescription>
        </Alert>
      ) : null}

      <Card>
        <CardHeader className="space-y-3">
          <div className="flex flex-wrap items-center gap-2">
            <span className="font-mono text-base font-bold tracking-tight text-foreground tabular-nums">
              {ticket.ticket_key}
            </span>
            <TicketTypeBadge ticketType={ticket.ticket_type} />
            <StatusPill schema={schema} ticketType={ticket.ticket_type} status={ticket.status} />
            <PriorityBadge schema={schema} priority={ticket.priority} />
          </div>
          {isShared ? (
            <p className="text-sm text-muted-foreground">
              Shared with you by {ticket.requester_name || ticket.requester_email || 'the requester'}
            </p>
          ) : null}
          <CardTitle>
            <h2
              id="portal-detail-title"
              className="text-[1.375rem] leading-[1.3] font-bold tracking-tight text-foreground"
            >
              {ticket.title}
            </h2>
          </CardTitle>
        </CardHeader>

        <CardContent className="space-y-5">
          <p className="whitespace-pre-wrap text-[0.9375rem] leading-relaxed text-foreground">
            {ticket.description || 'No description provided.'}
          </p>

          <Separator />

          <dl className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
            <div className="rounded-[var(--radius-control)] bg-muted px-3 py-2.5">
              <dt className="mb-0.5 text-[0.8125rem] font-semibold text-muted-foreground">
                Created
              </dt>
              <dd className="text-sm text-foreground tabular-nums">
                <time
                  dateTime={ticket.created_at}
                  className="font-mono text-[0.8125rem] font-medium tabular-nums"
                >
                  {formatTimestamp(ticket.created_at)}
                </time>
              </dd>
            </div>
            <div className="rounded-[var(--radius-control)] bg-muted px-3 py-2.5">
              <dt className="mb-0.5 text-[0.8125rem] font-semibold text-muted-foreground">
                Updated
              </dt>
              <dd className="text-sm text-foreground tabular-nums">
                <time
                  dateTime={ticket.updated_at}
                  className="font-mono text-[0.8125rem] font-medium tabular-nums"
                >
                  {formatTimestamp(ticket.updated_at)}
                </time>
              </dd>
            </div>
            {ticket.closed_at ? (
              <div className="rounded-[var(--radius-control)] bg-muted px-3 py-2.5">
                <dt className="mb-0.5 text-[0.8125rem] font-semibold text-muted-foreground">
                  Closed
                </dt>
                <dd className="text-sm text-foreground tabular-nums">
                  <time
                    dateTime={ticket.closed_at}
                    className="font-mono text-[0.8125rem] font-medium tabular-nums"
                  >
                    {formatTimestamp(ticket.closed_at)}
                  </time>
                </dd>
              </div>
            ) : null}
            {visibleDetailRows.map((row) => (
              <div key={row.id} className="rounded-[var(--radius-control)] bg-muted px-3 py-2.5">
                <dt className="mb-0.5 text-[0.8125rem] font-semibold text-muted-foreground">
                  {row.label}
                </dt>
                <dd className="text-sm text-foreground tabular-nums">{row.displayValue}</dd>
              </div>
            ))}
          </dl>

          {attachments.total > 0 ||
          attachments.error ||
          uploadQueue.tasks.length > 0 ||
          (attachmentSettings?.enabled && !closed) ? (
            <section aria-labelledby="portal-attachments-heading" className="space-y-2">
              <h3
                id="portal-attachments-heading"
                className="text-sm font-semibold text-foreground"
              >
                Attachments ({attachments.total})
              </h3>
              <AttachmentList
                attachments={attachments.items}
                downloadUrl={(item) =>
                  `/api/v1/portal/tickets/${encodeURIComponent(ticket.id)}/attachments/${encodeURIComponent(item.id)}/download`
                }
                onError={setActionError}
              />
              <ListMore list={attachments} label="Show more attachments" size="default" />
              {attachmentSettings?.enabled && !closed ? (
                <AttachmentDropzone
                  busy={uploadQueue.isUploading}
                  disabled={isCancelling}
                  hint="Drop files here, or paste a screenshot into the reply box. Files are shared with the support team."
                  onFiles={handleUploadFiles}
                />
              ) : null}
              <AttachmentUploadList
                tasks={uploadQueue.tasks}
                onResume={uploadQueue.resume}
                onCancel={uploadQueue.cancel}
              />
            </section>
          ) : null}
        </CardContent>
      </Card>

      {isShared ? null : <PortalParticipants ticketId={ticket.id} />}

      <Card aria-labelledby="portal-comments-heading">
        <CardHeader>
          <CardTitle>
            <h3 id="portal-comments-heading" className="text-base font-semibold text-foreground">
              Public Comments ({comments.total})
            </h3>
          </CardTitle>
          <CardDescription>
            Replies here are shared with the support team handling your ticket.
          </CardDescription>
        </CardHeader>

        <CardContent className="space-y-5">
          <ListMore list={comments} label="Show older comments" size="default" />
          {publicComments.length === 0 ? (
            comments.error ? null : (
              <p className="text-sm text-muted-foreground">
                {comments.loading ? 'Loading comments...' : 'No public comments yet.'}
              </p>
            )
          ) : (
            <ul className="space-y-3">
              {publicComments.map((comment) => (
                <li key={comment.id}>
                  <Card className="gap-2.5 py-4 shadow-none">
                    <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2 px-4 py-0">
                      <div className="flex flex-wrap items-center gap-2">
                        <UserAvatar
                          seed={comment.author_id}
                          userId={comment.author_id}
                          variant={comment.author_avatar_style}
                          avatarUpdatedAt={comment.author_avatar_updated_at}
                          size={28}
                        />
                        <strong className="text-sm font-semibold text-foreground">
                          {comment.author_display_name || 'Support'}
                        </strong>
                        <Badge
                          variant="outline"
                          className="border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] font-mono text-[0.71875rem] text-[var(--color-resolved-fg)]"
                        >
                          Public
                        </Badge>
                      </div>
                      <time
                        dateTime={comment.created_at}
                        className="font-mono text-xs font-medium text-muted-foreground tabular-nums"
                      >
                        {formatTimestamp(comment.created_at)}
                      </time>
                    </CardHeader>
                    <CardContent className="px-4 py-0">
                      <p className="whitespace-pre-wrap text-[0.9375rem] leading-relaxed text-foreground">
                        {comment.body}
                      </p>
                    </CardContent>
                  </Card>
                </li>
              ))}
            </ul>
          )}

          <Separator />

          {closed ? (
            <Alert role={undefined} className="bg-muted text-muted-foreground">
              <Info aria-hidden="true" focusable="false" />
              <AlertDescription className="text-muted-foreground">
                This ticket is{' '}
                {formatStatusLabel(schema, ticket.ticket_type, ticket.status).toLowerCase()} and no
                longer accepts new replies.
              </AlertDescription>
            </Alert>
          ) : (
            <form className="space-y-3" onSubmit={(e) => void handleReplySubmit(e)} noValidate>
              <Label htmlFor={replyInputId}>Reply</Label>
              {canAutoResume ? (
                <Alert
                  role={undefined}
                  className="border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)] [&>svg]:text-[var(--color-waiting-fg)] *:data-[slot=alert-description]:text-[var(--color-waiting-fg)]"
                >
                  <Info aria-hidden="true" focusable="false" />
                  <AlertDescription>
                    Sending a reply will automatically resume this ticket to{' '}
                    {formatStatusLabel(schema, ticket.ticket_type, 'in_progress')}.
                  </AlertDescription>
                </Alert>
              ) : null}
              <Textarea
                id={replyInputId}
                className="min-h-24 text-base"
                rows={3}
                value={replyBody}
                onChange={(e) => setReplyBody(e.target.value)}
                onPaste={pasteFilesHandler(Boolean(attachmentSettings?.enabled), handleUploadFiles)}
                placeholder="Write a public reply..."
                disabled={isSendingReply || isCancelling}
              />
              <div className="flex flex-wrap justify-end gap-3">
                <Button
                  type="submit"
                  className="min-w-32"
                  disabled={isSendingReply || isCancelling}
                >
                  <Send className="size-4" aria-hidden="true" focusable="false" />
                  <span>{isSendingReply ? 'Sending...' : 'Send Reply'}</span>
                </Button>
              </div>
            </form>
          )}
        </CardContent>
      </Card>
    </section>
  );
}
