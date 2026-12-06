import { type FormEvent, useCallback, useEffect, useId, useRef, useState } from 'react';
import { apiFetch } from '../shared/api';
import {
  isClosedStatus,
  TICKET_TYPE_LABELS,
  type InquiryDetails,
  type RequestDetails,
  type TicketCommentRecord,
  type TicketRecord,
  type TicketStatus,
} from '../shared/types';
import {
  formatPortalDate,
  formatPortalLabel,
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
  onBack: () => void;
  onTicketUpdated?: (ticket: TicketRecord) => void;
}

export function PortalTicketDetail({
  ticketId,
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
    if (!ticket || ticket.status !== 'new') {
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
          setStatusNotice(
            'Reply posted. Status automatically resumed from Waiting On Requester to In Progress.',
          );
        } else {
          setStatusNotice(
            `Reply posted. Status updated to ${formatPortalLabel(result.ticket_status)}.`,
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
        <div className="portal-loading-state" aria-busy="true">
          <progress aria-label="Loading ticket details" />
          <p>Loading ticket details...</p>
        </div>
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
            className="btn btn-secondary ops-btn-compact"
            onClick={loadTicketDetail}
          >
            Retry
          </button>
        </div>
      </section>
    );
  }

  const closed = isClosedStatus(ticket.ticket_type, ticket.status);
  const inquiryDetails =
    ticket.ticket_type === 'inquiry' ? (ticket.details as InquiryDetails | undefined) : undefined;
  const requestDetails =
    ticket.ticket_type === 'request' ? (ticket.details as RequestDetails | undefined) : undefined;

  return (
    <section className="shell-panel portal-panel" aria-labelledby="portal-detail-title">
      <div className="portal-toolbar">
        <button type="button" className="btn btn-secondary" onClick={onBack}>
          Back to My Tickets
        </button>
        {ticket.status === 'new' ? (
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
          {statusNotice}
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
          <span className="ops-badge">{TICKET_TYPE_LABELS[ticket.ticket_type]}</span>
          <span className={`ops-status-pill portal-status-${ticket.status}`}>
            {formatPortalLabel(ticket.status)}
          </span>
          <span className={`ops-badge ops-prio-${ticket.priority}`}>
            {formatPortalLabel(ticket.priority)}
          </span>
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
            <dd>{formatPortalDate(ticket.created_at)}</dd>
          </div>
          <div>
            <dt>Updated</dt>
            <dd>{formatPortalDate(ticket.updated_at)}</dd>
          </div>
          {ticket.closed_at ? (
            <div>
              <dt>Closed</dt>
              <dd>{formatPortalDate(ticket.closed_at)}</dd>
            </div>
          ) : null}
          {inquiryDetails?.category ? (
            <div>
              <dt>Category</dt>
              <dd>{inquiryDetails.category}</dd>
            </div>
          ) : null}
          {inquiryDetails?.channel ? (
            <div>
              <dt>Channel</dt>
              <dd>{formatPortalLabel(inquiryDetails.channel)}</dd>
            </div>
          ) : null}
          {requestDetails?.request_category ? (
            <div>
              <dt>Request Category</dt>
              <dd>{requestDetails.request_category}</dd>
            </div>
          ) : null}
          {requestDetails?.target_system ? (
            <div>
              <dt>Target System</dt>
              <dd>{requestDetails.target_system}</dd>
            </div>
          ) : null}
          {requestDetails?.requested_due_at ? (
            <div>
              <dt>Requested Due At</dt>
              <dd>{requestDetails.requested_due_at}</dd>
            </div>
          ) : null}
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
                    <span className="ops-badge ops-vis-public">Public</span>
                  </div>
                  <span className="ops-muted">{formatPortalDate(comment.created_at)}</span>
                </div>
                <p className="ops-prose">{comment.body}</p>
              </li>
            ))}
          </ul>
        )}

        {closed ? (
          <p className="ops-muted portal-closed-note">
            This ticket is {formatPortalLabel(ticket.status).toLowerCase()} and no longer accepts
            new replies.
          </p>
        ) : (
          <form className="ops-comment-composer" onSubmit={(e) => void handleReplySubmit(e)} noValidate>
            <label htmlFor={replyInputId} className="field-label">
              Reply
            </label>
            {ticket.status === 'waiting_on_requester' ? (
              <p className="ops-muted">
                Sending a reply will automatically resume this ticket to In Progress.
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
                className="btn btn-primary portal-action-btn"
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
