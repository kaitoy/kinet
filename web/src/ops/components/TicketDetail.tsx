import { usePowerSyncOrNull } from '@powersync/react';
import type { CommonPowerSyncDatabase } from '@powersync/web';
import { type FormEvent, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import { apiFetch } from '../../shared/api';
import {
  COMMENT_VISIBILITIES,
  LINK_TYPES,
  PRIORITIES,
  REOPEN_TARGET_STATUS,
  TICKET_STATUSES,
  TICKET_TYPE_LABELS,
  isClosedStatus,
  type CommentVisibility,
  type LinkType,
  type Priority,
  type TicketAuditLogRecord,
  type TicketCommentRecord,
  type TicketLinkRecord,
  type TicketRecord,
  type UserRecord,
} from '../../shared/types';
import {
  addCommentOptimistic,
  addLinkOptimistic,
  deleteLinkOptimistic,
  editCommentOptimistic,
  updateTicketOptimistic,
} from '../sync/mutations';
import { querySyncedTicketCandidates } from '../sync/queries';
import {
  buildDetailsDraft,
  buildDetailsUpdatePatch,
  formatSnakeLabel,
  formatTimestamp,
} from '../ticketFieldMeta';
import { TicketDetailsFields } from './TicketDetailsFields';

export interface TicketDetailProps {
  ticket: TicketRecord | null;
  comments: TicketCommentRecord[];
  links: TicketLinkRecord[];
  currentUserId: string;
  operators: UserRecord[];
  usersById: Map<string, UserRecord>;
  activeTickets?: TicketRecord[];
  readOnly?: boolean;
  isLoading?: boolean;
  onSelectTicket?: (ticketId: string) => void;
  onReopen?: () => Promise<void> | void;
  db?: CommonPowerSyncDatabase;
}

function formatDiffValue(value: unknown): string {
  if (value === null || value === undefined) {
    return 'null';
  }
  if (typeof value === 'string') {
    return value;
  }
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}

export function TicketDetail({
  ticket,
  comments,
  links,
  currentUserId,
  operators,
  usersById,
  activeTickets = [],
  readOnly = false,
  isLoading = false,
  onSelectTicket,
  onReopen,
  db: dbProp,
}: TicketDetailProps) {
  const contextDb = usePowerSyncOrNull();
  const db = dbProp ?? contextDb;
  const idPrefix = useId();
  const overviewTabRef = useRef<HTMLButtonElement | null>(null);
  const auditTabRef = useRef<HTMLButtonElement | null>(null);

  const [activeTab, setActiveTab] = useState<'overview' | 'audit'>('overview');
  const [titleDraft, setTitleDraft] = useState('');
  const [descriptionDraft, setDescriptionDraft] = useState('');
  const [detailsDraft, setDetailsDraft] = useState<Record<string, string>>({});
  const [actionError, setActionError] = useState<string | null>(null);
  const [detailsError, setDetailsError] = useState<string | null>(null);
  const [isReopening, setIsReopening] = useState(false);

  // Links state
  const [newLinkType, setNewLinkType] = useState<LinkType>('related_to');
  const [linkSearch, setLinkSearch] = useState('');
  const [newLinkTargetId, setNewLinkTargetId] = useState('');
  const [queriedLinkTargets, setQueriedLinkTargets] = useState<TicketRecord[] | null>(null);

  // Comments state
  const [newCommentVisibility, setNewCommentVisibility] = useState<CommentVisibility>('public');
  const [newCommentBody, setNewCommentBody] = useState('');
  const [editingCommentId, setEditingCommentId] = useState<string | null>(null);
  const [editingCommentBody, setEditingCommentBody] = useState('');

  // Audit logs state (on-demand when Audit History tab is active)
  const [auditLogs, setAuditLogs] = useState<TicketAuditLogRecord[]>([]);
  const [auditLoading, setAuditLoading] = useState(false);
  const [auditError, setAuditError] = useState<string | null>(null);
  const [auditLoadedTicketId, setAuditLoadedTicketId] = useState<string | null>(null);

  const serializedTicketDetails = ticket ? JSON.stringify(ticket.details ?? {}) : '';

  useEffect(() => {
    setActionError(null);
    setDetailsError(null);
    setEditingCommentId(null);
    setEditingCommentBody('');
    setNewCommentBody('');
    setLinkSearch('');
    setNewLinkTargetId('');
    setAuditLogs([]);
    setAuditError(null);
    setAuditLoadedTicketId(null);
  }, [ticket?.id]);

  useEffect(() => {
    if (!ticket) {
      return;
    }
    setTitleDraft(ticket.title);
  }, [ticket?.id, ticket?.title]);

  useEffect(() => {
    if (!ticket) {
      return;
    }
    setDescriptionDraft(ticket.description);
  }, [ticket?.id, ticket?.description]);

  useEffect(() => {
    if (!ticket) {
      return;
    }
    setDetailsDraft(buildDetailsDraft(ticket.ticket_type, ticket.details as Record<string, unknown>));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ticket?.id, ticket?.ticket_type, serializedTicketDetails]);

  const loadAuditLogs = useCallback(async (ticketId: string, signal?: AbortSignal) => {
    setAuditLoading(true);
    setAuditError(null);
    try {
      const response = await apiFetch<{ items: TicketAuditLogRecord[] }>(
        `/api/v1/tickets/${encodeURIComponent(ticketId)}/audit-logs`,
        signal ? { signal } : undefined,
      );
      if (signal?.aborted) {
        return;
      }
      setAuditLogs(response.items);
      setAuditLoadedTicketId(ticketId);
    } catch (error) {
      if (signal?.aborted || (error instanceof Error && error.name === 'AbortError')) {
        return;
      }
      setAuditError(error instanceof Error ? error.message : 'Unable to load audit logs.');
    } finally {
      if (!signal?.aborted) {
        setAuditLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    if (!ticket || activeTab !== 'audit' || auditLoadedTicketId === ticket.id) {
      return;
    }
    const controller = new AbortController();
    void loadAuditLogs(ticket.id, controller.signal);
    return () => {
      controller.abort();
    };
  }, [ticket, activeTab, auditLoadedTicketId, loadAuditLogs]);

  useEffect(() => {
    if (!ticket || readOnly || !db || typeof db.getAll !== 'function') {
      setQueriedLinkTargets(null);
      return;
    }
    let cancelled = false;
    void querySyncedTicketCandidates(db, {
      search: linkSearch,
      excludeTicketId: ticket.id,
      limit: 50,
    })
      .then((rows) => {
        if (!cancelled) {
          setQueriedLinkTargets(rows);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setQueriedLinkTargets(null);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [db, linkSearch, readOnly, ticket?.id]);

  const linkTargetCandidates = useMemo(() => {
    if (!ticket) {
      return [];
    }
    if (queriedLinkTargets !== null) {
      return queriedLinkTargets.filter((candidate) => candidate.id !== ticket.id);
    }
    const term = linkSearch.trim().toLowerCase();
    const matches: TicketRecord[] = [];
    for (const candidate of activeTickets) {
      if (candidate.id === ticket.id) {
        continue;
      }
      if (
        !term ||
        candidate.ticket_key.toLowerCase().includes(term) ||
        candidate.title.toLowerCase().includes(term)
      ) {
        matches.push(candidate);
      }
      if (matches.length >= 50) {
        break;
      }
    }
    return matches;
  }, [activeTickets, linkSearch, queriedLinkTargets, ticket]);

  useEffect(() => {
    if (linkTargetCandidates.length === 0) {
      setNewLinkTargetId('');
      return;
    }
    if (!linkTargetCandidates.some((item) => item.id === newLinkTargetId)) {
      setNewLinkTargetId(linkTargetCandidates[0].id);
    }
  }, [linkTargetCandidates, newLinkTargetId]);

  if (isLoading && !ticket) {
    return (
      <section className="ops-detail-pane ops-empty-state" aria-label="Ticket detail">
        <progress aria-label="Loading ticket detail" />
        <p>Loading ticket...</p>
      </section>
    );
  }

  if (!ticket) {
    return (
      <section className="ops-detail-pane ops-empty-state" aria-label="Ticket detail">
        <p>Select a ticket from the list or press Ctrl+K to jump or create a ticket.</p>
      </section>
    );
  }

  const currentTicket = ticket;
  const closed = isClosedStatus(currentTicket.ticket_type, currentTicket.status);
  const titleDirty = titleDraft.trim() !== currentTicket.title;
  const descriptionDirty = descriptionDraft !== currentTicket.description;
  const requesterUser = currentTicket.requester_id
    ? usersById.get(currentTicket.requester_id)
    : undefined;
  const requesterLabel =
    currentTicket.requester_name ??
    requesterUser?.display_name ??
    currentTicket.requester_email ??
    requesterUser?.email ??
    'Unknown requester';

  async function requireDbAndRun(fn: (database: CommonPowerSyncDatabase) => Promise<void>) {
    if (!db) {
      setActionError('Local PowerSync database is unavailable.');
      return;
    }
    setActionError(null);
    try {
      await fn(db);
    } catch (error) {
      setActionError(error instanceof Error ? error.message : 'Mutation failed.');
    }
  }

  async function handleTitleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!titleDraft.trim()) {
      setActionError('Title must not be empty.');
      return;
    }
    await requireDbAndRun((database) =>
      updateTicketOptimistic(database, currentTicket.id, { title: titleDraft }),
    );
  }

  async function handleDescriptionSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    await requireDbAndRun((database) =>
      updateTicketOptimistic(database, currentTicket.id, { description: descriptionDraft }),
    );
  }

  async function handleDetailsSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const { details, error } = buildDetailsUpdatePatch(currentTicket.ticket_type, detailsDraft);
    if (error) {
      setDetailsError(error);
      return;
    }
    setDetailsError(null);
    await requireDbAndRun((database) =>
      updateTicketOptimistic(database, currentTicket.id, { details }),
    );
  }

  async function handleReopenClick() {
    if (isReopening) {
      return;
    }
    if (onReopen) {
      setIsReopening(true);
      setActionError(null);
      try {
        await onReopen();
      } catch (error) {
        setActionError(error instanceof Error ? error.message : 'Unable to reopen ticket.');
      } finally {
        setIsReopening(false);
      }
      return;
    }
    if (readOnly) {
      return;
    }
    await requireDbAndRun((database) =>
      updateTicketOptimistic(database, currentTicket.id, {
        status: REOPEN_TARGET_STATUS[currentTicket.ticket_type],
        ticket_type: currentTicket.ticket_type,
      }),
    );
  }

  async function handleAddLink(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!newLinkTargetId) {
      setActionError('Select a target ticket to link.');
      return;
    }
    await requireDbAndRun(async (database) => {
      await addLinkOptimistic(database, {
        source_ticket_id: currentTicket.id,
        target_ticket_id: newLinkTargetId,
        link_type: newLinkType,
        created_by: currentUserId,
      });
    });
  }

  async function handleAddComment(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!newCommentBody.trim()) {
      setActionError('Comment body cannot be empty.');
      return;
    }
    await requireDbAndRun(async (database) => {
      await addCommentOptimistic(database, {
        ticket_id: currentTicket.id,
        author_id: currentUserId,
        visibility: newCommentVisibility,
        body: newCommentBody,
      });
      setNewCommentBody('');
    });
  }

  async function handleSaveEditedComment(event: FormEvent<HTMLFormElement>, commentId: string) {
    event.preventDefault();
    if (!editingCommentBody.trim()) {
      setActionError('Comment body cannot be empty.');
      return;
    }
    await requireDbAndRun(async (database) => {
      await editCommentOptimistic(database, commentId, editingCommentBody);
      setEditingCommentId(null);
      setEditingCommentBody('');
    });
  }

  return (
    <section className="ops-detail-pane" aria-label={`Ticket ${currentTicket.ticket_key}`}>
      <header className="ops-detail-header">
        <div className="ops-detail-badges">
          <span className="ops-ticket-key ops-ticket-key-lg">{currentTicket.ticket_key}</span>
          <span className={`ops-badge ops-badge-type ops-type-${currentTicket.ticket_type}`}>
            {TICKET_TYPE_LABELS[currentTicket.ticket_type]}
          </span>
          {currentTicket.is_archived && (
            <span className="ops-badge ops-badge-archived">Archived (Read-Only)</span>
          )}
          <span className="ops-muted">v{currentTicket.version}</span>
          {closed && (!readOnly || Boolean(onReopen)) && (
            <button
              type="button"
              className="btn btn-secondary ops-btn-compact ops-reopen-btn"
              disabled={isReopening}
              onClick={() => void handleReopenClick()}
            >
              {isReopening ? 'Reopening...' : 'Reopen Ticket'}
            </button>
          )}
        </div>

        {readOnly ? (
          <h2 className="ops-detail-title">{currentTicket.title}</h2>
        ) : (
          <form onSubmit={handleTitleSubmit} className="ops-inline-title-form">
            <label htmlFor={`${idPrefix}-title`} className="visually-hidden">
              Ticket title
            </label>
            <input
              id={`${idPrefix}-title`}
              type="text"
              className="ops-input ops-title-input"
              value={titleDraft}
              onChange={(event) => setTitleDraft(event.target.value)}
            />
            {titleDirty && (
              <button type="submit" className="btn btn-primary ops-btn-compact">
                Save Title
              </button>
            )}
          </form>
        )}

        <div className="ops-meta-controls">
          <div className="ops-field">
            <label htmlFor={`${idPrefix}-status`} className="ops-field-label">
              Status
            </label>
            <select
              id={`${idPrefix}-status`}
              className="ops-input ops-input-compact"
              value={currentTicket.status}
              disabled={readOnly}
              onChange={(event) => {
                const nextStatus = event.target.value;
                void requireDbAndRun((database) =>
                  updateTicketOptimistic(database, currentTicket.id, {
                    status: nextStatus,
                    ticket_type: currentTicket.ticket_type,
                  }),
                );
              }}
            >
              {TICKET_STATUSES[currentTicket.ticket_type].map((item) => (
                <option key={item} value={item}>
                  {formatSnakeLabel(item)}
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
              className="ops-input ops-input-compact"
              value={currentTicket.priority}
              disabled={readOnly}
              onChange={(event) => {
                const nextPriority = event.target.value as Priority;
                void requireDbAndRun((database) =>
                  updateTicketOptimistic(database, currentTicket.id, {
                    priority: nextPriority,
                  }),
                );
              }}
            >
              {PRIORITIES.map((item) => (
                <option key={item} value={item}>
                  {formatSnakeLabel(item)}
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
              className="ops-input ops-input-compact"
              value={currentTicket.assignee_id ?? ''}
              disabled={readOnly}
              onChange={(event) => {
                const nextAssignee = event.target.value || null;
                void requireDbAndRun((database) =>
                  updateTicketOptimistic(database, currentTicket.id, {
                    assignee_id: nextAssignee,
                  }),
                );
              }}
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

        <dl className="ops-facts-row">
          <div>
            <dt>Requester</dt>
            <dd>
              {requesterLabel}
              {currentTicket.requester_email ? ` (${currentTicket.requester_email})` : ''}
              {!currentTicket.requester_id ? ' [External]' : ''}
            </dd>
          </div>
          <div>
            <dt>Created</dt>
            <dd>{formatTimestamp(currentTicket.created_at)}</dd>
          </div>
          <div>
            <dt>Updated</dt>
            <dd>{formatTimestamp(currentTicket.updated_at)}</dd>
          </div>
          {currentTicket.closed_at && (
            <div>
              <dt>Closed</dt>
              <dd>{formatTimestamp(currentTicket.closed_at)}</dd>
            </div>
          )}
        </dl>
      </header>

      {actionError && (
        <div role="alert" className="form-alert">
          {actionError}
        </div>
      )}

      <div className="ops-tabs">
        <div role="tablist" aria-label="Ticket detail sections" className="ops-tablist">
          <button
            ref={overviewTabRef}
            id={`${idPrefix}-tab-overview`}
            type="button"
            role="tab"
            aria-selected={activeTab === 'overview'}
            tabIndex={activeTab === 'overview' ? 0 : -1}
            className="ops-tab"
            onClick={() => setActiveTab('overview')}
            onKeyDown={(event) => {
              if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
                event.preventDefault();
                setActiveTab('audit');
                auditTabRef.current?.focus();
              }
            }}
          >
            Overview
          </button>
          <button
            ref={auditTabRef}
            id={`${idPrefix}-tab-audit`}
            type="button"
            role="tab"
            aria-selected={activeTab === 'audit'}
            tabIndex={activeTab === 'audit' ? 0 : -1}
            className="ops-tab"
            onClick={() => setActiveTab('audit')}
            onKeyDown={(event) => {
              if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
                event.preventDefault();
                setActiveTab('overview');
                overviewTabRef.current?.focus();
              }
            }}
          >
            Audit History
          </button>
        </div>

        <div
          role="tabpanel"
          aria-labelledby={`${idPrefix}-tab-overview`}
          hidden={activeTab !== 'overview'}
          className="ops-tabpanel"
        >
          <section className="ops-section">
            <h3 className="ops-section-title">Description</h3>
            {readOnly ? (
              <p className="ops-prose">{currentTicket.description || 'No description provided.'}</p>
            ) : (
              <form onSubmit={handleDescriptionSubmit} className="ops-stack-sm">
                <label htmlFor={`${idPrefix}-description`} className="visually-hidden">
                  Description
                </label>
                <textarea
                  id={`${idPrefix}-description`}
                  className="ops-textarea"
                  rows={4}
                  value={descriptionDraft}
                  onChange={(event) => setDescriptionDraft(event.target.value)}
                />
                {descriptionDirty && (
                  <div>
                    <button type="submit" className="btn btn-primary ops-btn-compact">
                      Save Description
                    </button>
                  </div>
                )}
              </form>
            )}
          </section>

          <section className="ops-section">
            <h3 className="ops-section-title">
              {TICKET_TYPE_LABELS[currentTicket.ticket_type]} Details
            </h3>
            {detailsError && (
              <div role="alert" className="form-alert">
                {detailsError}
              </div>
            )}
            <form onSubmit={handleDetailsSubmit} className="ops-stack-sm">
              <TicketDetailsFields
                idPrefix={`${idPrefix}-details`}
                ticketType={currentTicket.ticket_type}
                values={detailsDraft}
                disabled={readOnly}
                onChange={(key, value) =>
                  setDetailsDraft((prev) => ({ ...prev, [key]: value }))
                }
              />
              {!readOnly && (
                <div>
                  <button type="submit" className="btn btn-secondary ops-btn-compact">
                    Save Details
                  </button>
                </div>
              )}
            </form>
          </section>

          <section className="ops-section">
            <h3 className="ops-section-title">Linked Tickets ({links.length})</h3>
            {links.length === 0 ? (
              <p className="ops-muted">No linked tickets.</p>
            ) : (
              <ul className="ops-links-list">
                {links.map((link) => {
                  const direction =
                    link.direction ??
                    (link.source_ticket_id === currentTicket.id ? 'outgoing' : 'incoming');
                  const peerId =
                    link.peer_ticket_id ??
                    (direction === 'outgoing' ? link.target_ticket_id : link.source_ticket_id);
                  const peerKey = link.peer_ticket_key ?? peerId;
                  const peerTitle = link.peer_title ?? 'Linked ticket';

                  return (
                    <li key={link.id} className="ops-link-row">
                      <div className="ops-link-summary">
                        <span className="ops-badge">{direction}</span>
                        <span className="ops-badge ops-badge-link">
                          {formatSnakeLabel(link.link_type)}
                        </span>
                        {onSelectTicket && link.peer_ticket_type ? (
                          <button
                            type="button"
                            className="btn-inline-toggle"
                            onClick={() => onSelectTicket(peerId)}
                          >
                            {peerKey}
                          </button>
                        ) : (
                          <span className="ops-ticket-key">{peerKey}</span>
                        )}
                        <span>{peerTitle}</span>
                        {link.peer_status && (
                          <span className="ops-status-pill">
                            {formatSnakeLabel(link.peer_status)}
                          </span>
                        )}
                      </div>
                      {!readOnly && (
                        <button
                          type="button"
                          className="btn btn-secondary ops-btn-compact"
                          aria-label={`Remove ${link.link_type} link to ${peerKey}`}
                          onClick={() =>
                            void requireDbAndRun((database) =>
                              deleteLinkOptimistic(database, link.id),
                            )
                          }
                        >
                          Remove
                        </button>
                      )}
                    </li>
                  );
                })}
              </ul>
            )}

            {!readOnly && (
              <form onSubmit={handleAddLink} className="ops-add-link-form">
                <div className="ops-field">
                  <label htmlFor={`${idPrefix}-link-type`} className="ops-field-label">
                    Link Type
                  </label>
                  <select
                    id={`${idPrefix}-link-type`}
                    className="ops-input ops-input-compact"
                    value={newLinkType}
                    onChange={(event) => setNewLinkType(event.target.value as LinkType)}
                  >
                    {LINK_TYPES.map((lt) => (
                      <option key={lt} value={lt}>
                        {formatSnakeLabel(lt)}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="ops-field">
                  <label htmlFor={`${idPrefix}-link-filter`} className="ops-field-label">
                    Filter Target
                  </label>
                  <input
                    id={`${idPrefix}-link-filter`}
                    type="search"
                    className="ops-input ops-input-compact"
                    placeholder="Key or title..."
                    value={linkSearch}
                    onChange={(event) => setLinkSearch(event.target.value)}
                  />
                </div>

                <div className="ops-field">
                  <label htmlFor={`${idPrefix}-link-target`} className="ops-field-label">
                    Target Ticket
                  </label>
                  <select
                    id={`${idPrefix}-link-target`}
                    className="ops-input ops-input-compact"
                    value={newLinkTargetId}
                    onChange={(event) => setNewLinkTargetId(event.target.value)}
                  >
                    {linkTargetCandidates.length === 0 ? (
                      <option value="">No matching active tickets</option>
                    ) : (
                      linkTargetCandidates.map((candidate) => (
                        <option key={candidate.id} value={candidate.id}>
                          {candidate.ticket_key} — {candidate.title}
                        </option>
                      ))
                    )}
                  </select>
                </div>

                <button
                  type="submit"
                  className="btn btn-secondary ops-btn-compact"
                  disabled={!newLinkTargetId}
                >
                  Add Link
                </button>
              </form>
            )}
          </section>

          <section className="ops-section">
            <h3 className="ops-section-title">Comments ({comments.length})</h3>
            {comments.length === 0 ? (
              <p className="ops-muted">No comments yet.</p>
            ) : (
              <ul className="ops-comments-list">
                {comments.map((comment) => {
                  const authorName =
                    comment.author_display_name ??
                    usersById.get(comment.author_id)?.display_name ??
                    'Operator';
                  const isAuthor = comment.author_id === currentUserId;
                  const isEditing = editingCommentId === comment.id;

                  return (
                    <li
                      key={comment.id}
                      className={`ops-comment-card ops-comment-${comment.visibility}`}
                    >
                      <div className="ops-comment-header">
                        <div className="ops-comment-author">
                          <strong>{authorName}</strong>
                          <span className={`ops-badge ops-vis-${comment.visibility}`}>
                            {comment.visibility}
                          </span>
                          <time dateTime={comment.created_at} className="ops-muted">
                            {formatTimestamp(comment.created_at)}
                          </time>
                          {comment.updated_at !== comment.created_at && (
                            <span className="ops-muted">(edited)</span>
                          )}
                        </div>

                        {!readOnly && isAuthor && !isEditing && (
                          <button
                            type="button"
                            className="btn btn-secondary ops-btn-compact"
                            onClick={() => {
                              setEditingCommentId(comment.id);
                              setEditingCommentBody(comment.body);
                            }}
                          >
                            Edit
                          </button>
                        )}
                      </div>

                      {isEditing ? (
                        <form
                          onSubmit={(event) => void handleSaveEditedComment(event, comment.id)}
                          className="ops-stack-sm"
                        >
                          <label
                            htmlFor={`${idPrefix}-edit-comment-${comment.id}`}
                            className="visually-hidden"
                          >
                            Edit comment body
                          </label>
                          <textarea
                            id={`${idPrefix}-edit-comment-${comment.id}`}
                            className="ops-textarea"
                            rows={3}
                            value={editingCommentBody}
                            onChange={(event) => setEditingCommentBody(event.target.value)}
                          />
                          <div className="ops-inline-actions">
                            <button type="submit" className="btn btn-primary ops-btn-compact">
                              Save
                            </button>
                            <button
                              type="button"
                              className="btn btn-secondary ops-btn-compact"
                              onClick={() => {
                                setEditingCommentId(null);
                                setEditingCommentBody('');
                              }}
                            >
                              Cancel
                            </button>
                          </div>
                        </form>
                      ) : (
                        <p className="ops-prose">{comment.body}</p>
                      )}
                    </li>
                  );
                })}
              </ul>
            )}

            {!readOnly && (
              <form onSubmit={handleAddComment} className="ops-comment-composer">
                <div className="ops-composer-controls">
                  <div className="ops-field">
                    <label htmlFor={`${idPrefix}-comment-vis`} className="ops-field-label">
                      Visibility
                    </label>
                    <select
                      id={`${idPrefix}-comment-vis`}
                      className="ops-input ops-input-compact"
                      value={newCommentVisibility}
                      onChange={(event) =>
                        setNewCommentVisibility(event.target.value as CommentVisibility)
                      }
                    >
                      {COMMENT_VISIBILITIES.map((vis) => (
                        <option key={vis} value={vis}>
                          {formatSnakeLabel(vis)}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>

                <div className="ops-field">
                  <label htmlFor={`${idPrefix}-new-comment`} className="ops-field-label">
                    New Comment
                  </label>
                  <textarea
                    id={`${idPrefix}-new-comment`}
                    className="ops-textarea"
                    rows={3}
                    placeholder={
                      newCommentVisibility === 'internal'
                        ? 'Internal operator note (hidden from requesters)...'
                        : 'Public reply visible to requester...'
                    }
                    value={newCommentBody}
                    onChange={(event) => setNewCommentBody(event.target.value)}
                  />
                </div>

                <div>
                  <button type="submit" className="btn btn-primary ops-btn-compact">
                    Post Comment
                  </button>
                </div>
              </form>
            )}
          </section>
        </div>

        <div
          role="tabpanel"
          aria-labelledby={`${idPrefix}-tab-audit`}
          hidden={activeTab !== 'audit'}
          className="ops-tabpanel"
        >
          {auditLoading ? (
            <div className="ops-empty-state">
              <progress aria-label="Loading audit history" />
              <p>Loading audit history...</p>
            </div>
          ) : auditError ? (
            <div role="alert" className="form-alert">
              <p>{auditError}</p>
              <button
                type="button"
                className="btn btn-secondary ops-btn-compact"
                onClick={() => void loadAuditLogs(currentTicket.id)}
              >
                Retry
              </button>
            </div>
          ) : auditLogs.length === 0 ? (
            <p className="ops-muted">No audit entries recorded for this ticket yet.</p>
          ) : (
            <ol className="ops-audit-list">
              {auditLogs.map((entry) => {
                const diffEntries = Object.entries(entry.diffs ?? {});
                const actorName =
                  entry.actor_display_name ??
                  usersById.get(entry.actor_id)?.display_name ??
                  entry.actor_id;
                return (
                  <li key={entry.id} className="ops-audit-item">
                    <div className="ops-audit-header">
                      <span className="ops-badge">{entry.action}</span>
                      <strong>{actorName}</strong>
                      <time dateTime={entry.created_at} className="ops-muted">
                        {formatTimestamp(entry.created_at)}
                      </time>
                    </div>
                    {diffEntries.length > 0 && (
                      <ul className="ops-audit-diffs">
                        {diffEntries.map(([field, change]) => (
                          <li key={field}>
                            <code>{field}</code>: {formatDiffValue(change?.before)} →{' '}
                            <strong>{formatDiffValue(change?.after)}</strong>
                          </li>
                        ))}
                      </ul>
                    )}
                  </li>
                );
              })}
            </ol>
          )}
        </div>
      </div>
    </section>
  );
}
