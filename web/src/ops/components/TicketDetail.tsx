import { usePowerSyncOrNull } from '@powersync/react';
import type { CommonPowerSyncDatabase } from '@powersync/web';
import { type FormEvent, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import {
  InternalLockIcon,
  PriorityBadge,
  StatusPill,
  TicketTypeBadge,
  useDelayedPending,
} from '../../shared/DesignPrimitives';
import { apiFetch } from '../../shared/api';
import {
  DEFAULT_TICKET_SCHEMA,
  buildDynamicDetailsDraft,
  buildDynamicDetailsPayload,
  formatPriorityLabel,
  formatStatusLabel,
  getDetailFields,
  getPriorityOptions,
  getReopenTargetStatus,
  getStatusOptions,
  isClosedStatusFromSchema,
  type DetailDraftValue,
} from '../../shared/ticketSchema';
import {
  COMMENT_VISIBILITIES,
  LINK_TYPES,
  TICKET_TYPE_LABELS,
  type CommentVisibility,
  type LinkType,
  type LinkedTicketSuggestion,
  type Priority,
  type TicketAuditLogRecord,
  type TicketCommentRecord,
  type TicketLinkRecord,
  type TicketRecord,
  type TicketType,
  type UserRecord,
} from '../../shared/types';
import { useOpsTicketSchema } from '../TicketSchemaContext';
import { useTicketSuggestions } from '../hooks/useTicketSuggestions';
import {
  addCommentOptimistic,
  addLinkOptimistic,
  deleteLinkOptimistic,
  editCommentOptimistic,
  updateTicketOptimistic,
} from '../sync/mutations';
import { querySyncedTicketCandidates } from '../sync/queries';
import { formatSnakeLabel, formatTimestamp } from '../ticketFieldMeta';
import { SuggestionChip, formatConfidencePercent } from './SuggestionChip';
import { TicketDetailsFields } from './TicketDetailsFields';

/**
 * Props for {@link TicketDetail}.
 */
export interface TicketDetailProps {
  /** Active ticket record to inspect or edit, or `null` when none is selected. */
  ticket: TicketRecord | null;
  /** Comments associated with the active ticket. */
  comments: TicketCommentRecord[];
  /** Existing ticket links associated with the active ticket. */
  links: TicketLinkRecord[];
  /** Authenticated operator user ID used for new comments and links. */
  currentUserId: string;
  /** Assignable operator directory records. */
  operators: UserRecord[];
  /** Lookup map from user ID to user record. */
  usersById: Map<string, UserRecord>;
  /** Optional fallback candidate tickets used when local SQLite search is unavailable. */
  activeTickets?: TicketRecord[];
  /** Renders the detail pane in read-only mode and suppresses suggestion fetching/UI when `true`. */
  readOnly?: boolean;
  /** Shows a loading indicator while the ticket record is being fetched. */
  isLoading?: boolean;
  /** Callback invoked when the operator clicks a linked ticket key. */
  onSelectTicket?: (ticketId: string) => void;
  /** Callback invoked when reopening an archived ticket from Archive Search. */
  onReopen?: () => Promise<void> | void;
  /** Optional PowerSync database override (defaults to `usePowerSyncOrNull()`). */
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

function isSameDraftValue(a: DetailDraftValue | undefined, b: DetailDraftValue | undefined): boolean {
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((item, idx) => item === b[idx]);
  }
  return (a ?? '') === (b ?? '');
}

/**
 * Operator Workbench ticket detail view supporting local-first editing, inline Decision API
 * suggestions, linked tickets, comments, and on-demand audit history.
 */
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
  const schema = useOpsTicketSchema();
  const idPrefix = useId();
  const overviewTabRef = useRef<HTMLButtonElement | null>(null);
  const auditTabRef = useRef<HTMLButtonElement | null>(null);

  const isMountedRef = useRef(true);
  const pendingLinkAcceptsRef = useRef<
    Map<
      string,
      | { status: 'in_flight'; token: number }
      | { status: 'succeeded'; token: number; completedLinksVersion: number }
    >
  >(new Map());
  const pendingLinkAcceptSeqRef = useRef(0);
  const linksVersionRef = useRef(0);

  useEffect(() => {
    isMountedRef.current = true;
    const pendingLinkAccepts = pendingLinkAcceptsRef.current;
    return () => {
      isMountedRef.current = false;
      pendingLinkAccepts.clear();
    };
  }, []);

  const [activeTab, setActiveTab] = useState<'overview' | 'audit'>('overview');
  const [draftTicketId, setDraftTicketId] = useState<string | null>(null);
  const [titleDraft, setTitleDraft] = useState('');
  const [descriptionDraft, setDescriptionDraft] = useState('');
  const [detailsDraft, setDetailsDraft] = useState<Record<string, DetailDraftValue>>({});
  const prevPersistedDetailsRef = useRef<{
    ticketId: string;
    ticketType: TicketType;
    snapshot: Record<string, DetailDraftValue>;
  } | null>(null);
  const pendingAcceptedDetailsRef = useRef<{
    ticketId: string;
    ticketType: TicketType;
    overrides: Record<string, string>;
    tokens: Record<string, number>;
  } | null>(null);
  const pendingAcceptSeqRef = useRef(0);
  const activeTicketContextRef = useRef<{
    ticketId: string;
    ticketType: TicketType;
  } | null>(null);
  activeTicketContextRef.current = ticket
    ? { ticketId: ticket.id, ticketType: ticket.ticket_type }
    : null;
  const [actionError, setActionError] = useState<string | null>(null);
  const [detailsError, setDetailsError] = useState<string | null>(null);
  const [isReopening, setIsReopening] = useState(false);

  // Links state
  const [newLinkType, setNewLinkType] = useState<LinkType>('related_to');
  const [linkSearch, setLinkSearch] = useState('');
  const [newLinkTargetId, setNewLinkTargetId] = useState('');
  const [queriedLinkTargets, setQueriedLinkTargets] = useState<TicketRecord[] | null>(null);
  const [pendingLinkAcceptKeys, setPendingLinkAcceptKeys] = useState<Record<string, true>>({});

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
  const showAuditLoading = useDelayedPending(auditLoading);

  const serializedTicketDetails = ticket ? JSON.stringify(ticket.details ?? {}) : '';
  const detailFieldsForTicket = useMemo(
    () =>
      ticket
        ? getDetailFields(schema, ticket.ticket_type, {
            existingDetails: (ticket.details as Record<string, unknown> | null) ?? null,
          })
        : [],
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [schema, ticket?.ticket_type, serializedTicketDetails],
  );
  const isDraftSynced = ticket !== null && draftTicketId === ticket.id;
  const effectiveTitleDraft = isDraftSynced ? titleDraft : (ticket?.title ?? '');
  const effectiveDescriptionDraft = isDraftSynced
    ? descriptionDraft
    : (ticket?.description ?? '');
  const effectiveDetailsDraft = useMemo(() => {
    if (isDraftSynced) {
      return detailsDraft;
    }
    if (!ticket) {
      return {};
    }
    return buildDynamicDetailsDraft(
      detailFieldsForTicket,
      ticket.details as Record<string, unknown>,
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    isDraftSynced,
    detailsDraft,
    detailFieldsForTicket,
    ticket?.id,
    ticket?.ticket_type,
    serializedTicketDetails,
  ]);
  const isDraftSyncedRef = useRef(isDraftSynced);
  isDraftSyncedRef.current = isDraftSynced;
  const effectiveDetailsDraftRef = useRef(effectiveDetailsDraft);
  effectiveDetailsDraftRef.current = effectiveDetailsDraft;

  const {
    prioritySuggestion,
    detailSuggestions,
    linkedTicketSuggestions,
    dismissPriority,
    dismissDetailField,
    dismissLinkedTicket,
  } = useTicketSuggestions({
    ticket,
    titleDraft: effectiveTitleDraft,
    descriptionDraft: effectiveDescriptionDraft,
    detailsDraft: effectiveDetailsDraft,
    links,
    readOnly,
  });

  useEffect(() => {
    pendingLinkAcceptsRef.current.clear();
    setPendingLinkAcceptKeys({});
    setDraftTicketId(ticket?.id ?? null);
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
    linksVersionRef.current += 1;
    const currentLinksVersion = linksVersionRef.current;
    const keysToClear: string[] = [];
    for (const [key, entry] of pendingLinkAcceptsRef.current.entries()) {
      if (
        entry.status === 'succeeded' &&
        entry.completedLinksVersion !== currentLinksVersion
      ) {
        keysToClear.push(key);
      }
    }
    if (keysToClear.length === 0) {
      return;
    }
    for (const key of keysToClear) {
      pendingLinkAcceptsRef.current.delete(key);
    }
    setPendingLinkAcceptKeys((prev) => {
      let changed = false;
      const next = { ...prev };
      for (const key of keysToClear) {
        if (next[key]) {
          delete next[key];
          changed = true;
        }
      }
      return changed ? next : prev;
    });
  }, [links]);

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
      prevPersistedDetailsRef.current = null;
      pendingAcceptedDetailsRef.current = null;
      return;
    }
    const nextPersisted = buildDynamicDetailsDraft(
      detailFieldsForTicket,
      ticket.details as Record<string, unknown>,
    );
    const prevPersisted = prevPersistedDetailsRef.current;
    prevPersistedDetailsRef.current = {
      ticketId: ticket.id,
      ticketType: ticket.ticket_type,
      snapshot: nextPersisted,
    };

    if (
      !prevPersisted ||
      prevPersisted.ticketId !== ticket.id ||
      prevPersisted.ticketType !== ticket.ticket_type
    ) {
      pendingAcceptedDetailsRef.current = null;
      setDetailsDraft(nextPersisted);
      return;
    }

    const pending = pendingAcceptedDetailsRef.current;
    if (
      pending &&
      pending.ticketId === ticket.id &&
      pending.ticketType === ticket.ticket_type
    ) {
      for (const [key, acceptedVal] of Object.entries(pending.overrides)) {
        if (nextPersisted[key] === acceptedVal) {
          delete pending.overrides[key];
          delete pending.tokens[key];
        }
      }
      if (Object.keys(pending.overrides).length === 0) {
        pendingAcceptedDetailsRef.current = null;
      }
    } else {
      pendingAcceptedDetailsRef.current = null;
    }

    // Preserve any locally edited detail fields when PowerSync emits updated ticket.details
    // for the same ticket (e.g. after accepting a single field suggestion).
    setDetailsDraft((prevDraft) => {
      const merged: Record<string, DetailDraftValue> = {};
      for (const key of Object.keys(nextPersisted)) {
        const currentDraftVal = prevDraft[key];
        const prevPersistedVal = prevPersisted.snapshot[key];
        merged[key] =
          currentDraftVal !== undefined && !isSameDraftValue(currentDraftVal, prevPersistedVal)
            ? currentDraftVal
            : nextPersisted[key];
      }
      return merged;
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ticket?.id, ticket?.ticket_type, serializedTicketDetails, detailFieldsForTicket]);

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
  const closed = isClosedStatusFromSchema(schema, currentTicket.ticket_type, currentTicket.status);
  const statusOptions = getStatusOptions(schema, currentTicket.ticket_type, {
    includeCurrentKey: currentTicket.status,
  });
  const priorityOptions = getPriorityOptions(schema, {
    includeCurrentKey: currentTicket.priority,
  });
  const titleDirty = effectiveTitleDraft.trim() !== currentTicket.title;
  const descriptionDirty = effectiveDescriptionDraft !== currentTicket.description;
  const requesterUser = currentTicket.requester_id
    ? usersById.get(currentTicket.requester_id)
    : undefined;
  const requesterLabel =
    currentTicket.requester_name ??
    requesterUser?.display_name ??
    currentTicket.requester_email ??
    requesterUser?.email ??
    'Unknown requester';

  async function requireDbAndRun(
    fn: (database: CommonPowerSyncDatabase) => Promise<void>,
  ): Promise<boolean> {
    if (!db) {
      setActionError('Local PowerSync database is unavailable.');
      return false;
    }
    setActionError(null);
    try {
      await fn(db);
      return true;
    } catch (error) {
      if (isMountedRef.current) {
        setActionError(error instanceof Error ? error.message : 'Mutation failed.');
      }
      return false;
    }
  }

  async function handleTitleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!effectiveTitleDraft.trim()) {
      setActionError('Title must not be empty.');
      return;
    }
    await requireDbAndRun((database) =>
      updateTicketOptimistic(database, currentTicket.id, { title: effectiveTitleDraft }),
    );
  }

  async function handleDescriptionSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    await requireDbAndRun((database) =>
      updateTicketOptimistic(database, currentTicket.id, {
        description: effectiveDescriptionDraft,
      }),
    );
  }

  async function handleDetailsSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const { details, error } = buildDynamicDetailsPayload(
      detailFieldsForTicket,
      effectiveDetailsDraft,
      {
        mode: 'update',
        existingDetails: (currentTicket.details as Record<string, unknown> | null) ?? null,
      },
    );
    if (error) {
      setDetailsError(error);
      return;
    }
    setDetailsError(null);
    const targetTicketId = currentTicket.id;
    const succeeded = await requireDbAndRun((database) =>
      schema === DEFAULT_TICKET_SCHEMA
        ? updateTicketOptimistic(database, targetTicketId, { details })
        : updateTicketOptimistic(database, targetTicketId, { details }, schema),
    );
    if (
      succeeded &&
      pendingAcceptedDetailsRef.current?.ticketId === targetTicketId
    ) {
      pendingAcceptedDetailsRef.current = null;
    }
  }

  async function handleAcceptDetailSuggestion(field: string, value: string) {
    if (readOnly) {
      return;
    }
    if (!db) {
      setActionError('Local PowerSync database is unavailable.');
      return;
    }

    const targetTicketId = currentTicket.id;
    const targetTicketType = currentTicket.ticket_type;
    const baseDetails =
      currentTicket.details &&
      typeof currentTicket.details === 'object' &&
      !Array.isArray(currentTicket.details)
        ? (currentTicket.details as Record<string, unknown>)
        : {};

    if (
      !pendingAcceptedDetailsRef.current ||
      pendingAcceptedDetailsRef.current.ticketId !== targetTicketId ||
      pendingAcceptedDetailsRef.current.ticketType !== targetTicketType
    ) {
      pendingAcceptedDetailsRef.current = {
        ticketId: targetTicketId,
        ticketType: targetTicketType,
        overrides: {},
        tokens: {},
      };
    }

    const pendingState = pendingAcceptedDetailsRef.current;
    const writeToken = ++pendingAcceptSeqRef.current;
    pendingState.overrides[field] = value;
    pendingState.tokens[field] = writeToken;

    const mergedDetails: Record<string, unknown> = {
      ...baseDetails,
      ...pendingState.overrides,
    };

    const succeeded = await requireDbAndRun((database) =>
      updateTicketOptimistic(database, targetTicketId, {
        details: mergedDetails,
      }),
    );

    if (!isMountedRef.current) {
      return;
    }

    if (!succeeded) {
      if (
        pendingAcceptedDetailsRef.current === pendingState &&
        pendingState.tokens[field] === writeToken
      ) {
        delete pendingState.overrides[field];
        delete pendingState.tokens[field];
        if (Object.keys(pendingState.overrides).length === 0) {
          pendingAcceptedDetailsRef.current = null;
        }
      }
      return;
    }

    if (
      activeTicketContextRef.current?.ticketId === targetTicketId &&
      activeTicketContextRef.current?.ticketType === targetTicketType &&
      pendingAcceptedDetailsRef.current?.tokens[field] === writeToken
    ) {
      setDetailsDraft((prev) => ({
        ...(isDraftSyncedRef.current ? prev : effectiveDetailsDraftRef.current),
        [field]: value,
      }));
    }
  }

  async function handleAcceptLinkedTicketSuggestion(item: LinkedTicketSuggestion) {
    if (readOnly) {
      return;
    }
    const targetTicketId = currentTicket.id;
    const linkKey = `${targetTicketId}:${item.ticket_id}:${item.link_type}`;
    if (pendingLinkAcceptsRef.current.has(linkKey)) {
      return;
    }
    if (!db) {
      setActionError('Local PowerSync database is unavailable.');
      return;
    }

    const token = ++pendingLinkAcceptSeqRef.current;
    pendingLinkAcceptsRef.current.set(linkKey, {
      status: 'in_flight',
      token,
    });
    setPendingLinkAcceptKeys((prev) => (prev[linkKey] ? prev : { ...prev, [linkKey]: true }));

    const succeeded = await requireDbAndRun(async (database) => {
      await addLinkOptimistic(database, {
        source_ticket_id: targetTicketId,
        target_ticket_id: item.ticket_id,
        link_type: item.link_type,
        created_by: currentUserId,
      });
    });

    if (!isMountedRef.current || activeTicketContextRef.current?.ticketId !== targetTicketId) {
      return;
    }

    const entry = pendingLinkAcceptsRef.current.get(linkKey);
    if (!entry || entry.token !== token) {
      return;
    }

    if (!succeeded) {
      pendingLinkAcceptsRef.current.delete(linkKey);
      setPendingLinkAcceptKeys((prev) => {
        if (!prev[linkKey]) {
          return prev;
        }
        const next = { ...prev };
        delete next[linkKey];
        return next;
      });
      return;
    }

    pendingLinkAcceptsRef.current.set(linkKey, {
      status: 'succeeded',
      token,
      completedLinksVersion: linksVersionRef.current,
    });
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
    await requireDbAndRun((database) => {
      const patch = {
        status: getReopenTargetStatus(schema, currentTicket.ticket_type),
        ticket_type: currentTicket.ticket_type,
      };
      return schema === DEFAULT_TICKET_SCHEMA
        ? updateTicketOptimistic(database, currentTicket.id, patch)
        : updateTicketOptimistic(database, currentTicket.id, patch, schema);
    });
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
          <TicketTypeBadge ticketType={currentTicket.ticket_type} />
          <StatusPill
            schema={schema}
            ticketType={currentTicket.ticket_type}
            status={currentTicket.status}
          />
          <PriorityBadge schema={schema} priority={currentTicket.priority} />
          {currentTicket.is_archived && (
            <span className="ops-badge ops-badge-archived">Archived</span>
          )}
          {closed && (!readOnly || Boolean(onReopen)) && (
            <button
              type="button"
              className="btn btn-secondary ops-btn-compact ops-reopen-btn btn-submit-stable"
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
              value={effectiveTitleDraft}
              onChange={(event) => setTitleDraft(event.target.value)}
            />
            {titleDirty && (
              <div className="ops-inline-actions">
                <button type="submit" className="btn btn-primary ops-btn-compact">
                  Save Title
                </button>
                <button
                  type="button"
                  className="btn btn-secondary ops-btn-compact"
                  onClick={() => setTitleDraft(currentTicket.title)}
                >
                  Reset
                </button>
              </div>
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
                void requireDbAndRun((database) => {
                  const patch = {
                    status: nextStatus,
                    ticket_type: currentTicket.ticket_type,
                  };
                  return schema === DEFAULT_TICKET_SCHEMA
                    ? updateTicketOptimistic(database, currentTicket.id, patch)
                    : updateTicketOptimistic(database, currentTicket.id, patch, schema);
                });
              }}
            >
              {statusOptions.map((item) => (
                <option key={item.id} value={item.option_key}>
                  {formatStatusLabel(schema, currentTicket.ticket_type, item.option_key, {
                    markInactive: true,
                  })}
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
                  schema === DEFAULT_TICKET_SCHEMA
                    ? updateTicketOptimistic(database, currentTicket.id, { priority: nextPriority })
                    : updateTicketOptimistic(
                        database,
                        currentTicket.id,
                        { priority: nextPriority },
                        schema,
                      ),
                );
              }}
            >
              {priorityOptions.map((item) => (
                <option key={item.id} value={item.option_key}>
                  {formatPriorityLabel(schema, item.option_key, { markInactive: true })}
                </option>
              ))}
            </select>
            {!readOnly && prioritySuggestion && (
              <SuggestionChip
                fieldLabel="Priority"
                valueLabel={formatPriorityLabel(schema, prioritySuggestion.value)}
                confidence={prioritySuggestion.confidence}
                onAccept={() => {
                  const nextPriority = prioritySuggestion.value as Priority;
                  void requireDbAndRun((database) =>
                    schema === DEFAULT_TICKET_SCHEMA
                      ? updateTicketOptimistic(database, currentTicket.id, {
                          priority: nextPriority,
                        })
                      : updateTicketOptimistic(
                          database,
                          currentTicket.id,
                          { priority: nextPriority },
                          schema,
                        ),
                  );
                }}
                onDismiss={() => dismissPriority(prioritySuggestion.value)}
              />
            )}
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
            <dd className="ops-facts-mono">
              <time dateTime={currentTicket.created_at}>
                {formatTimestamp(currentTicket.created_at)}
              </time>
            </dd>
          </div>
          <div>
            <dt>Updated</dt>
            <dd className="ops-facts-mono">
              <time dateTime={currentTicket.updated_at}>
                {formatTimestamp(currentTicket.updated_at)}
              </time>
            </dd>
          </div>
          {currentTicket.closed_at && (
            <div>
              <dt>Closed</dt>
              <dd className="ops-facts-mono">
                <time dateTime={currentTicket.closed_at}>
                  {formatTimestamp(currentTicket.closed_at)}
                </time>
              </dd>
            </div>
          )}
          <div>
            <dt>Version</dt>
            <dd className="ops-facts-mono">v{currentTicket.version}</dd>
          </div>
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
                  value={effectiveDescriptionDraft}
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
            <form onSubmit={handleDetailsSubmit} className="ops-stack-sm" noValidate>
              <TicketDetailsFields
                idPrefix={`${idPrefix}-details`}
                ticketType={currentTicket.ticket_type}
                fields={detailFieldsForTicket}
                existingDetails={(currentTicket.details as Record<string, unknown> | null) ?? null}
                values={effectiveDetailsDraft}
                disabled={readOnly}
                suggestions={readOnly ? undefined : detailSuggestions}
                onAcceptSuggestion={(field, value) => void handleAcceptDetailSuggestion(field, value)}
                onDismissSuggestion={dismissDetailField}
                onChange={(key, value) => {
                  const pending = pendingAcceptedDetailsRef.current;
                  if (
                    pending &&
                    pending.ticketId === currentTicket.id &&
                    pending.ticketType === currentTicket.ticket_type
                  ) {
                    delete pending.overrides[key];
                    delete pending.tokens[key];
                    if (Object.keys(pending.overrides).length === 0) {
                      pendingAcceptedDetailsRef.current = null;
                    }
                  }
                  setDetailsDraft((prev) => ({
                    ...(isDraftSynced ? prev : effectiveDetailsDraft),
                    [key]: value,
                  }));
                }}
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
            {!readOnly && linkedTicketSuggestions.length > 0 && (
              <div className="ops-suggested-links">
                <h4
                  id={`${idPrefix}-suggested-links-heading`}
                  className="ops-suggested-links-heading"
                >
                  Suggested Links
                </h4>
                <ul
                  className="ops-links-list"
                  aria-labelledby={`${idPrefix}-suggested-links-heading`}
                >
                  {linkedTicketSuggestions.map((item) => {
                    const formattedLinkType = formatSnakeLabel(item.link_type);
                    const confidencePercentLabel = formatConfidencePercent(item.confidence);
                    const linkAcceptKey = `${currentTicket.id}:${item.ticket_id}:${item.link_type}`;
                    const isAcceptPending = Boolean(pendingLinkAcceptKeys[linkAcceptKey]);

                    return (
                      <li
                        key={`${item.ticket_id}:${item.link_type}`}
                        className="ops-suggested-link-row"
                      >
                        <div className="ops-link-summary">
                          <span className="ops-badge ops-badge-link">{formattedLinkType}</span>
                          <span className="ops-ticket-key">{item.ticket_key}</span>
                          <span>{item.title}</span>
                          <StatusPill
                            schema={schema}
                            ticketType={item.ticket_type}
                            status={item.status}
                          />
                          <span className="ops-suggestion-confidence">{confidencePercentLabel}</span>
                        </div>
                        <div className="ops-suggestion-actions">
                          <button
                            type="button"
                            className="btn btn-secondary ops-btn-compact"
                            disabled={isAcceptPending}
                            aria-label={`Accept suggested ${formattedLinkType} link to ${item.ticket_key}`}
                            onClick={() => void handleAcceptLinkedTicketSuggestion(item)}
                          >
                            Accept
                          </button>
                          <button
                            type="button"
                            className="btn-inline-toggle"
                            aria-label={`Dismiss suggested ${formattedLinkType} link to ${item.ticket_key}`}
                            onClick={() => dismissLinkedTicket(item.ticket_id, item.link_type)}
                          >
                            Dismiss
                          </button>
                        </div>
                      </li>
                    );
                  })}
                </ul>
              </div>
            )}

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
                            className="btn-inline-toggle ops-ticket-key"
                            onClick={() => onSelectTicket(peerId)}
                          >
                            {peerKey}
                          </button>
                        ) : (
                          <span className="ops-ticket-key">{peerKey}</span>
                        )}
                        <span className="ops-link-title" title={peerTitle}>
                          {peerTitle}
                        </span>
                        {link.peer_status &&
                          (link.peer_ticket_type ? (
                            <StatusPill
                              schema={schema}
                              ticketType={link.peer_ticket_type}
                              status={link.peer_status}
                            />
                          ) : (
                            <span className="ops-status-pill">
                              {formatSnakeLabel(link.peer_status)}
                            </span>
                          ))}
                      </div>
                      {!readOnly && (
                        <button
                          type="button"
                          className="btn btn-secondary ops-btn-compact ops-btn-danger-outline"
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
                            {comment.visibility === 'internal' && <InternalLockIcon />}
                            <span className="badge-label">
                              {comment.visibility === 'internal' ? 'Internal' : 'Public'}
                            </span>
                          </span>
                          <time dateTime={comment.created_at} className="ops-mono-meta">
                            {formatTimestamp(comment.created_at)}
                          </time>
                          {comment.updated_at !== comment.created_at && (
                            <span className="ops-muted">(edited)</span>
                          )}
                        </div>

                        {!readOnly && isAuthor && !isEditing && (
                          <button
                            type="button"
                            className="btn-inline-toggle"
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
              <form
                onSubmit={handleAddComment}
                className={`ops-comment-composer${
                  newCommentVisibility === 'internal' ? ' is-internal' : ''
                }`}
              >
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
          {showAuditLoading ? (
            <div className="ops-empty-state">
              <progress aria-label="Loading audit history" />
              <p>Loading audit history...</p>
            </div>
          ) : auditError ? (
            <div role="alert" className="form-alert ops-users-alert">
              <span>{auditError}</span>
              <button
                type="button"
                className="btn btn-secondary ops-btn-compact"
                onClick={() => void loadAuditLogs(currentTicket.id)}
              >
                Retry
              </button>
            </div>
          ) : !auditLoading && auditLogs.length === 0 ? (
            <p className="ops-muted">No audit entries recorded for this ticket yet.</p>
          ) : auditLogs.length > 0 ? (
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
                      <time dateTime={entry.created_at} className="ops-mono-meta">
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
          ) : null}
        </div>
      </div>
    </section>
  );
}
