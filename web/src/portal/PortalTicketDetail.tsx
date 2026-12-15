import { type FormEvent, useCallback, useEffect, useId, useRef, useState } from 'react';
import {
  PriorityBadge,
  StatusPill,
  TicketTypeBadge,
  useDelayedPending,
} from '../shared/DesignPrimitives';
import { apiFetch } from '../shared/api';
import {
  DEFAULT_TICKET_SCHEMA,
  formatDetailDisplayValue,
  formatStatusLabel,
  getDetailFields,
  getStatusOptions,
  isClosedStatusFromSchema,
  isInitialStatusFromSchema,
} from '../shared/ticketSchema';
import type {
  TicketCommentRecord,
  TicketRecord,
  TicketSchemaBundle,
  TicketStatus,
} from '../shared/types';
import {
  formatPortalDate,
  getPortalErrorMessage,
  isAbortError,
} from './portalFormat';

interface PortalTicketDetailResponse {
  ticket: TicketRecord;
  comments: TicketCommentRecord[];
}

interface PortalCommentResponse {
  comment: TicketCommentRecord;
  ticket_status: string;
}

export interface PortalTicketDetailProps {
  ticketId: string;
  /** Active portal ticket schema (defaults to {@link DEFAULT_TICKET_SCHEMA}). */
  schema?: TicketSchemaBundle;
  onBack: () => void;
  onTicketUpdated?: (ticket: TicketRecord) => void;
}

export function PortalTicketDetail({
  ticketId,
  schema = DEFAULT_TICKET_SCHEMA,
  onBack,
  onTicketUpdated,
}: PortalTicketDetailProps) {
  const replyInputId = useId();
  const detailControllerRef = useRef<AbortController | null>(null);
  const mutationControllerRef = useRef<AbortController | null>(null);

  const [ticket, setTicket] = useState<TicketRecord | null>(null);
  const [comments, setComments] = useState<TicketCommentRecord[]>([]);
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

    void apiFetch<PortalTicketDetailResponse>(
      `/api/v1/portal/tickets/${encodeURIComponent(ticketId)}`,
      {
        signal: controller.signal,
      },
    )
      .then((data) => {
        if (controller.signal.aborted) {
          return;
        }
        setTicket(data.ticket);
        setComments(data.comments.filter((c) => c.visibility === 'public'));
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
  }, [ticketId]);

  useEffect(() => {
    setTicket(null);
    setComments([]);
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
      const updated = await apiFetch<TicketRecord>(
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

      setComments((prev) => [...prev, result.comment]);
      setReplyBody('');

      if (result.ticket_status !== previousStatus) {
        const nextTicket: TicketRecord = {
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
      <section className="shell-panel portal-panel">
        <div className="portal-toolbar">
          <button type="button" className="btn btn-secondary" onClick={onBack}>
            Back to My Tickets
          </button>
        </div>
        {showDetailLoading ? (
          <div className="portal-loading-state" aria-busy="true">
            <progress aria-label="Loading ticket details" />
            <p>Loading ticket details...</p>
          </div>
        ) : null}
      </section>
    );
  }

  if (loadError || !ticket) {
    return (
      <section className="shell-panel portal-panel">
        <div className="portal-toolbar">
          <button type="button" className="btn btn-secondary" onClick={onBack}>
            Back to My Tickets
          </button>
        </div>
        <div role="alert" className="form-alert portal-alert-row">
          <span>{loadError ?? 'Ticket not found.'}</span>
          <button
            type="button"
            className="btn btn-secondary"
            onClick={loadTicketDetail}
          >
            Retry
          </button>
        </div>
      </section>
    );
  }

  const closed = isClosedStatusFromSchema(schema, ticket.ticket_type, ticket.status);
  const canCancel = isInitialStatusFromSchema(schema, ticket.ticket_type, ticket.status);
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
    <section className="shell-panel portal-panel" aria-labelledby="portal-detail-title">
      <div className="portal-toolbar">
        <button type="button" className="btn btn-secondary" onClick={onBack}>
          Back to My Tickets
        </button>
        {canCancel ? (
          <button
            type="button"
            className="btn portal-btn-danger"
            onClick={() => void handleCancelTicket()}
            disabled={isCancelling || isSendingReply}
          >
            {isCancelling ? 'Cancelling...' : 'Cancel Ticket'}
          </button>
        ) : null}
      </div>

      {statusNotice ? (
        <div role="status" className="portal-status-notice">
          <span className="status-banner-message">
            <span className="badge-glyph" aria-hidden="true">
              ✓
            </span>
            <span>{statusNotice}</span>
          </span>
        </div>
      ) : null}

      {actionError ? (
        <div role="alert" className="form-alert">
          {actionError}
        </div>
      ) : null}

      <div className="portal-detail-header">
        <div className="ops-detail-badges">
          <span className="ops-ticket-key ops-ticket-key-lg">{ticket.ticket_key}</span>
          <TicketTypeBadge ticketType={ticket.ticket_type} />
          <StatusPill schema={schema} ticketType={ticket.ticket_type} status={ticket.status} />
          <PriorityBadge schema={schema} priority={ticket.priority} />
        </div>

        <h2 id="portal-detail-title" className="portal-detail-title">
          {ticket.title}
        </h2>

        <p className="ops-prose portal-detail-description">
          {ticket.description || 'No description provided.'}
        </p>

        <dl className="portal-facts-grid">
          <div>
            <dt>Created</dt>
            <dd>
              <time dateTime={ticket.created_at}>{formatPortalDate(ticket.created_at)}</time>
            </dd>
          </div>
          <div>
            <dt>Updated</dt>
            <dd>
              <time dateTime={ticket.updated_at}>{formatPortalDate(ticket.updated_at)}</time>
            </dd>
          </div>
          {ticket.closed_at ? (
            <div>
              <dt>Closed</dt>
              <dd>
                <time dateTime={ticket.closed_at}>{formatPortalDate(ticket.closed_at)}</time>
              </dd>
            </div>
          ) : null}
          {visibleDetailRows.map((row) => (
            <div key={row.id}>
              <dt>{row.label}</dt>
              <dd>{row.displayValue}</dd>
            </div>
          ))}
        </dl>
      </div>

      <section className="ops-section" aria-labelledby="portal-comments-heading">
        <div>
          <h3 id="portal-comments-heading" className="ops-section-title">
            Public Comments ({comments.length})
          </h3>
          <p className="ops-muted">
            Replies here are shared with the support team handling your ticket.
          </p>
        </div>

        {comments.length === 0 ? (
          <p className="ops-empty-inline">No public comments yet.</p>
        ) : (
          <ul className="ops-comments-list">
            {comments.map((comment) => (
              <li key={comment.id} className="ops-comment-card">
                <div className="ops-comment-header">
                  <div className="ops-comment-author">
                    <strong>{comment.author_display_name || 'Support'}</strong>
                    <span className="ops-badge ops-vis-public">
                      <span className="badge-label">Public</span>
                    </span>
                  </div>
                  <time dateTime={comment.created_at} className="ops-mono-meta">
                    {formatPortalDate(comment.created_at)}
                  </time>
                </div>
                <p className="ops-prose">{comment.body}</p>
              </li>
            ))}
          </ul>
        )}

        {closed ? (
          <p className="ops-muted portal-closed-note">
            This ticket is{' '}
            {formatStatusLabel(schema, ticket.ticket_type, ticket.status).toLowerCase()} and no
            longer accepts new replies.
          </p>
        ) : (
          <form className="ops-comment-composer" onSubmit={(e) => void handleReplySubmit(e)} noValidate>
            <label htmlFor={replyInputId} className="field-label">
              Reply
            </label>
            {canAutoResume ? (
              <p className="ops-muted">
                Sending a reply will automatically resume this ticket to{' '}
                {formatStatusLabel(schema, ticket.ticket_type, 'in_progress')}.
              </p>
            ) : null}
            <textarea
              id={replyInputId}
              className="field-input portal-textarea"
              rows={3}
              value={replyBody}
              onChange={(e) => setReplyBody(e.target.value)}
              placeholder="Write a public reply..."
              disabled={isSendingReply || isCancelling}
            />
            <div className="portal-form-actions">
              <button
                type="submit"
                className="btn btn-primary portal-action-btn btn-submit-stable"
                disabled={isSendingReply || isCancelling}
              >
                {isSendingReply ? 'Sending...' : 'Send Reply'}
              </button>
            </div>
          </form>
        )}
      </section>
    </section>
  );
}
