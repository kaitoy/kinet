import { usePowerSyncOrNull } from '@powersync/react';
import type { CommonPowerSyncDatabase } from '@powersync/web';
import {
  AlertTriangle,
  Archive,
  Eye,
  EyeOff,
  Link2,
  Lock,
  Pencil,
  RotateCcw,
  Sparkles,
  Trash2,
  X,
} from 'lucide-react';
import {
  type FormEvent,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { ListMore } from '@/components/ui/list-more';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Skeleton } from '@/components/ui/skeleton';
import { Textarea } from '@/components/ui/textarea';
import { TONE_CLASSES } from '@/lib/tones';
import { cn, fromSelectValue, toSelectValue } from '@/lib/utils';
import {
  AttachmentDropzone,
  AttachmentList,
  AttachmentUploadList,
  pasteFilesHandler,
  useAttachmentSettings,
  useAttachmentUploadQueue,
} from '@/shared/Attachments';
import { apiFetch } from '@/shared/api';
import type { GrowingListStatus } from '@/shared/useGrowingList';
import {
  AutomationBadge,
  PriorityBadge,
  StatusPill,
  TicketTypeBadge,
  VisibilityBadge,
  VisibilityLabel,
} from '@/shared/DesignPrimitives';
import { UserAvatar } from '@/shared/UserAvatar';
import type { TicketExternalRef } from '@/generated/api/types.gen';
import { resolveExternalRequesterSeed } from '@/shared/avatarGenerator';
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
} from '@/shared/ticketSchema';
import {
  validateCommentBodyLength,
  validateTicketDescriptionLength,
  validateTicketTitleLength,
} from '@/shared/ticketTextLimits';
import {
  APPROVAL_TICKET_TYPES,
  COMMENT_VISIBILITIES,
  LINK_TYPES,
  TICKET_TYPE_LABELS,
  type CommentVisibility,
  type LinkType,
  type LinkedTicketSuggestion,
  type Priority,
  type TicketApprovalRecord,
  type TicketAttachmentRecord,
  type TicketCommentRecord,
  type TicketLinkRecord,
  type TicketRecord,
  type TicketType,
  type TicketWatcherRecord,
  type UserGroupRecord,
  type UserRecord,
} from '@/shared/types';
import { formatTimestamp } from '@/shared/formatTimestamp';
import { useOpsTicketSchema } from '../TicketSchemaContext';
import { editVoidsApproval, findBlockingStep, isEmergencyChange } from '../approvals';
import { useResolvedUsers } from '../hooks/useResolvedNames';
import { useTicketSuggestions } from '../hooks/useTicketSuggestions';
import {
  addCommentOptimistic,
  addLinkOptimistic,
  deleteLinkOptimistic,
  deleteWatcherOptimistic,
  editCommentOptimistic,
  updateTicketOptimistic,
  type UpdateTicketPatch,
  watchTicketOptimistic,
} from '../sync/mutations';
import { querySyncedTicketCandidates } from '../sync/queries';
import {
  buildAssigneeOptions,
  buildGroupOptions,
  formatSnakeLabel,
} from '../ticketFieldMeta';
import { ApprovalsPanel } from './ApprovalsPanel';
import { SuggestionChip, formatConfidencePercent } from './SuggestionChip';
import { TicketAlert } from './TicketAlert';
import { TicketAuditHistory } from './TicketAuditHistory';
import { TicketDetailsFields } from './TicketDetailsFields';
import { useReadOnly } from '../readOnly';

/** Load states of the lists of a ticket that are read page by page from the API. */
export interface TicketDetailPaging {
  comments: GrowingListStatus;
  /** Attachments of the ticket itself; those on comments come with their comment. */
  attachments: GrowingListStatus;
  links: GrowingListStatus;
  watchers: GrowingListStatus;
  approvals: GrowingListStatus;
}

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
  /** Attachment metadata for the ticket and its comments (defaults to none). */
  attachments?: TicketAttachmentRecord[];
  /** Watchers and request participants of the ticket (defaults to none). */
  watchers?: readonly TicketWatcherRecord[];
  /** Approval steps of the ticket, cancelled ones included (defaults to none). */
  approvals?: readonly TicketApprovalRecord[];
  /** Monitoring alert that opened the ticket, if one did. */
  alert?: TicketExternalRef | null;
  /** Set when the lists above hold only the pages loaded so far; omit it for complete lists. */
  paging?: TicketDetailPaging;
  /** Authenticated operator user ID used for new comments and links. */
  currentUserId: string;
  /** Assignable operator directory records. */
  operators: UserRecord[];
  /** Lookup map from user ID to user record. */
  usersById: Map<string, UserRecord>;
  /** Known user groups; shows the Group selector when non-empty. */
  groups?: readonly UserGroupRecord[];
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

function isSameDraftValue(a: DetailDraftValue | undefined, b: DetailDraftValue | undefined): boolean {
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((item, idx) => item === b[idx]);
  }
  return (a ?? '') === (b ?? '');
}

/** Stable default so memoized consumers do not recompute on every render. */
const NO_GROUPS: readonly UserGroupRecord[] = [];
const NO_WATCHERS: readonly TicketWatcherRecord[] = [];
const NO_APPROVALS: readonly TicketApprovalRecord[] = [];

/** Text in place of a list without rows: `none` only once it is known to be empty. */
function emptyListText(list: GrowingListStatus | undefined, none: string): string {
  if (list?.loading) {
    return 'Loading...';
  }
  return list?.error || list?.hasMore ? 'Not loaded yet.' : none;
}

const SUB_TAB_CLASS =
  "relative flex-none cursor-pointer border-0 bg-transparent px-3.5 py-2 text-sm font-semibold text-muted-foreground hover:text-foreground aria-selected:text-primary aria-selected:after:content-[''] aria-selected:after:absolute aria-selected:after:inset-x-0 aria-selected:after:bottom-0 aria-selected:after:border-b-[3px] aria-selected:after:border-b-primary focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-inset focus-visible:ring-ring";

const PANE_SHELL_CLASS =
  'flex min-h-0 min-w-0 flex-1 flex-col gap-5 overflow-y-auto rounded-[var(--radius-panel)] border border-border bg-card p-5 [[role=tabpanel]>&]:rounded-none [[role=tabpanel]>&]:border-0';

/**
 * Operator Workbench ticket detail view supporting local-first editing, inline Decision API
 * suggestions, approvals, watchers, linked tickets, comments, and on-demand audit history.
 */
export function TicketDetail({
  ticket,
  comments,
  links,
  attachments = [],
  watchers = NO_WATCHERS,
  approvals = NO_APPROVALS,
  alert = null,
  paging,
  currentUserId,
  operators,
  usersById,
  groups = NO_GROUPS,
  activeTickets = [],
  readOnly: readOnlyProp = false,
  isLoading = false,
  onSelectTicket,
  onReopen,
  db: dbProp,
}: TicketDetailProps) {
  const workspaceReadOnly = useReadOnly();
  const readOnly = readOnlyProp || workspaceReadOnly;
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

  // Attachments state: REST uploads not yet synced back, removed IDs, and staged comment files.
  const attachmentSettings = useAttachmentSettings();
  const [uploadedAttachments, setUploadedAttachments] = useState<TicketAttachmentRecord[]>([]);
  const [removedAttachmentIds, setRemovedAttachmentIds] = useState<ReadonlySet<string>>(
    () => new Set(),
  );
  const [ticketUploadVisibility, setTicketUploadVisibility] =
    useState<CommentVisibility>('internal');
  const [stagedCommentFiles, setStagedCommentFiles] = useState<File[]>([]);
  const uploadQueue = useAttachmentUploadQueue({
    workspace: 'ops',
    ticketId: ticket?.id ?? null,
    settings: attachmentSettings,
    onUploaded: (record) => setUploadedAttachments((prev) => [...prev, record]),
  });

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
    setUploadedAttachments([]);
    setRemovedAttachmentIds(new Set());
    setStagedCommentFiles([]);
    // Never carry a `public` upload choice over to another ticket's requester.
    setTicketUploadVisibility('internal');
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

  // Service accounts of API keys write comments too but are not synced, so their names are fetched.
  const authorIds = useMemo(
    () => comments.filter((c) => !c.author_display_name).map((c) => c.author_id),
    [comments],
  );
  const commentAuthors = useResolvedUsers(authorIds, usersById);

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
      <section className={cn(PANE_SHELL_CLASS, 'justify-center')} aria-label="Ticket detail">
        <div
          role="status"
          aria-busy="true"
          aria-label="Loading ticket detail"
          className="space-y-4"
        >
          <span className="sr-only">Loading ticket...</span>
          <div aria-hidden="true" className="space-y-3">
            <div className="flex flex-wrap items-center gap-2">
              <Skeleton className="h-5 w-20" />
              <Skeleton className="h-5 w-24 rounded-full" />
              <Skeleton className="h-5 w-24 rounded-full" />
            </div>
            <Skeleton className="h-7 w-2/3" />
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
              <Skeleton className="h-9 w-full" />
              <Skeleton className="h-9 w-full" />
              <Skeleton className="h-9 w-full" />
            </div>
            <Skeleton className="h-24 w-full" />
          </div>
        </div>
      </section>
    );
  }

  if (!ticket) {
    return (
      <section
        className={cn(PANE_SHELL_CLASS, 'grid place-content-center justify-items-center p-8 text-center')}
        aria-label="Ticket detail"
      >
        <p className="text-sm text-muted-foreground">
          Select a ticket from the list or press Ctrl+K to jump or create a ticket.
        </p>
      </section>
    );
  }

  const currentTicket = ticket;
  const closed = isClosedStatusFromSchema(schema, currentTicket.ticket_type, currentTicket.status);
  const approvalVoidable = editVoidsApproval(approvals, isEmergencyChange(currentTicket));
  const overrideVoidable = editVoidsApproval(approvals, false);
  const myWatch = watchers.find((w) => w.role === 'watcher' && w.user_id === currentUserId);
  const statusOptions = getStatusOptions(schema, currentTicket.ticket_type, {
    includeCurrentKey: currentTicket.status,
  });
  const hasApprovals = (APPROVAL_TICKET_TYPES as readonly string[]).includes(
    currentTicket.ticket_type,
  );
  const priorityOptions = getPriorityOptions(schema, {
    includeCurrentKey: currentTicket.priority,
  });
  const titleDirty = effectiveTitleDraft.trim() !== currentTicket.title;
  const descriptionDirty = effectiveDescriptionDraft !== currentTicket.description;
  const titleLengthError = !readOnly ? validateTicketTitleLength(effectiveTitleDraft) : null;
  const descriptionLengthError = !readOnly
    ? validateTicketDescriptionLength(effectiveDescriptionDraft)
    : null;
  const newCommentLengthError = !readOnly ? validateCommentBodyLength(newCommentBody) : null;
  const editCommentLengthError =
    !readOnly && editingCommentId !== null ? validateCommentBodyLength(editingCommentBody) : null;
  const requesterUser = currentTicket.requester_id
    ? usersById.get(currentTicket.requester_id)
    : undefined;
  const requesterLabel =
    currentTicket.requester_name ??
    requesterUser?.display_name ??
    currentTicket.requester_email ??
    requesterUser?.email ??
    'Unknown requester';

  const canAttach = !readOnly && attachmentSettings?.enabled === true;
  const syncedAttachmentIds = new Set(attachments.map((item) => item.id));
  const commentIds = new Set(comments.map((comment) => comment.id));
  // Unsynced REST uploads show immediately; attachments of unknown comments fall back to ticket level.
  const ticketAttachments: TicketAttachmentRecord[] = [];
  const attachmentsByComment = new Map<string, TicketAttachmentRecord[]>();
  for (const item of [
    ...attachments,
    ...uploadedAttachments.filter(
      (upload) => upload.ticket_id === currentTicket.id && !syncedAttachmentIds.has(upload.id),
    ),
  ]) {
    if (removedAttachmentIds.has(item.id)) {
      continue;
    }
    if (item.comment_id && commentIds.has(item.comment_id)) {
      const list = attachmentsByComment.get(item.comment_id);
      if (list) {
        list.push(item);
      } else {
        attachmentsByComment.set(item.comment_id, [item]);
      }
    } else {
      ticketAttachments.push(item);
    }
  }
  const attachmentDownloadUrl = (item: TicketAttachmentRecord) =>
    `/api/v1/attachments/${encodeURIComponent(item.id)}/download`;

  function enqueueUploads(files: File[], fields: Record<string, string>) {
    const error = uploadQueue.enqueue(files, fields);
    if (error) {
      setActionError(error);
    }
  }

  async function handleRemoveAttachment(item: TicketAttachmentRecord) {
    await apiFetch<void>(`/api/v1/attachments/${encodeURIComponent(item.id)}`, {
      method: 'DELETE',
    });
    setRemovedAttachmentIds((prev) => new Set(prev).add(item.id));
  }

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

  /** Saves a title, description, or details edit, which the note about approvals warns about. */
  function saveContent(patch: Pick<UpdateTicketPatch, 'title' | 'description' | 'details'>) {
    return requireDbAndRun((database) =>
      updateTicketOptimistic(database, currentTicket.id, patch, schema, {
        allowVoidingApproval: true,
      }),
    );
  }

  async function handleTitleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!effectiveTitleDraft.trim()) {
      setActionError('Title must not be empty.');
      return;
    }
    const titleError = validateTicketTitleLength(effectiveTitleDraft);
    if (titleError) {
      setActionError(titleError);
      return;
    }
    await saveContent({ title: effectiveTitleDraft });
  }

  async function handleDescriptionSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const descriptionError = validateTicketDescriptionLength(effectiveDescriptionDraft);
    if (descriptionError) {
      setActionError(descriptionError);
      return;
    }
    await saveContent({ description: effectiveDescriptionDraft });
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
    const succeeded = await saveContent({ details });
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

    const succeeded = await saveContent({ details: mergedDetails });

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
    const commentError = validateCommentBodyLength(newCommentBody);
    if (commentError) {
      setActionError(commentError);
      return;
    }
    const targetTicketId = currentTicket.id;
    const visibility = newCommentVisibility;
    const files = stagedCommentFiles;
    await requireDbAndRun(async (database) => {
      const commentId = await addCommentOptimistic(database, {
        ticket_id: targetTicketId,
        author_id: currentUserId,
        visibility,
        body: newCommentBody,
      });
      if (!isMountedRef.current || activeTicketContextRef.current?.ticketId !== targetTicketId) {
        return;
      }
      setNewCommentBody('');
      setStagedCommentFiles([]);
      if (files.length > 0) {
        // The comment may still be queued for PowerSync upload; the API accepts the soft reference.
        enqueueUploads(files, { visibility, comment_id: commentId });
      }
    });
  }

  async function handleSaveEditedComment(event: FormEvent<HTMLFormElement>, commentId: string) {
    event.preventDefault();
    if (!editingCommentBody.trim()) {
      setActionError('Comment body cannot be empty.');
      return;
    }
    const commentError = validateCommentBodyLength(editingCommentBody);
    if (commentError) {
      setActionError(commentError);
      return;
    }
    await requireDbAndRun(async (database) => {
      await editCommentOptimistic(database, commentId, editingCommentBody);
      setEditingCommentId(null);
      setEditingCommentBody('');
    });
  }

  const overviewTabId = `${idPrefix}-tab-overview`;
  const auditTabId = `${idPrefix}-tab-audit`;
  const overviewPanelId = `${idPrefix}-panel-overview`;
  const auditPanelId = `${idPrefix}-panel-audit`;

  return (
    <section className={PANE_SHELL_CLASS} aria-label={`Ticket ${currentTicket.ticket_key}`}>
      <header className="flex flex-col gap-3.5 border-b border-border pb-4">
        <div className="flex flex-wrap items-center gap-2">
          <span className="font-mono text-base leading-tight font-bold tracking-tight text-primary tabular-nums">
            {currentTicket.ticket_key}
          </span>
          <TicketTypeBadge ticketType={currentTicket.ticket_type} />
          <StatusPill
            schema={schema}
            ticketType={currentTicket.ticket_type}
            status={currentTicket.status}
          />
          <PriorityBadge schema={schema} priority={currentTicket.priority} />
          {currentTicket.is_archived && (
            <Badge
              variant="outline"
              className={cn(TONE_CLASSES.waiting, 'font-mono text-[0.71875rem]')}
            >
              <Archive className="size-3 shrink-0" aria-hidden="true" focusable="false" />
              <span>Archived</span>
            </Badge>
          )}
          {closed && (!readOnly || Boolean(onReopen)) && (
            <Button
              type="button"
              variant="default"
              size="compact"
              className="ms-auto min-w-28"
              disabled={isReopening}
              onClick={() => void handleReopenClick()}
            >
              <RotateCcw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>{isReopening ? 'Reopening...' : 'Reopen Ticket'}</span>
            </Button>
          )}
        </div>

        {readOnlyProp && !workspaceReadOnly && (
          <div
            role="status"
            className={cn(
              TONE_CLASSES.info,
              'flex items-center gap-2 rounded-[var(--radius-control)] border px-3 py-2 text-xs font-medium',
            )}
          >
            <Lock className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
            <span>
              Read-only archive snapshot. Reopen this ticket to resume local-first editing.
            </span>
          </div>
        )}

        {!readOnly && !closed && (approvalVoidable || overrideVoidable) && (
          <div
            role="note"
            className={cn(
              TONE_CLASSES.waiting,
              'flex items-center gap-2 rounded-[var(--radius-control)] border px-3 py-2 text-xs font-medium',
            )}
          >
            <AlertTriangle className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
            <span>
              {approvalVoidable
                ? 'This ticket has been approved. Changing its title, description or details voids the approval and sends the ticket back to be approved again. Use comments for progress notes.'
                : 'The approval of this emergency change was overridden. Changing its Change Type voids the override and sends the ticket back to be approved.'}
            </span>
          </div>
        )}

        {readOnly ? (
          <h2 className="text-xl leading-[1.3] font-bold tracking-[-0.01em] text-foreground">
            {currentTicket.title}
          </h2>
        ) : (
          <form onSubmit={handleTitleSubmit} className="flex flex-wrap items-center gap-2">
            <Label htmlFor={`${idPrefix}-title`} className="sr-only">
              Ticket title
            </Label>
            <Input
              id={`${idPrefix}-title`}
              type="text"
              className="min-w-72 flex-1 text-lg font-bold tracking-[-0.01em]"
              value={effectiveTitleDraft}
              aria-invalid={titleLengthError ? true : undefined}
              aria-describedby={titleLengthError ? `${idPrefix}-title-error` : undefined}
              onChange={(event) => setTitleDraft(event.target.value)}
            />
            {titleDirty && (
              <div className="inline-flex items-center gap-1.5">
                <Button type="submit" size="compact">
                  Save Title
                </Button>
                <Button
                  type="button"
                  variant="outline"
                  size="compact"
                  onClick={() => setTitleDraft(currentTicket.title)}
                >
                  Reset
                </Button>
              </div>
            )}
            {titleLengthError && (
              <p
                id={`${idPrefix}-title-error`}
                className="w-full text-xs font-medium text-[var(--color-critical-fg)] tabular-nums"
              >
                {titleLengthError}
              </p>
            )}
          </form>
        )}

        <div
          className={`grid grid-cols-1 gap-3 ${groups.length > 0 ? 'sm:grid-cols-2 xl:grid-cols-4' : 'sm:grid-cols-3'}`}
        >
          <div className="flex min-w-0 flex-col gap-1">
            <Label
              htmlFor={`${idPrefix}-status`}
              className="text-[0.78125rem] font-semibold text-muted-foreground"
            >
              Status
            </Label>
            <Select
              value={toSelectValue(currentTicket.status)}
              disabled={readOnly}
              onValueChange={(nextValue) => {
                const nextStatus = fromSelectValue(nextValue);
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
              <SelectTrigger id={`${idPrefix}-status`} className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {statusOptions.map((item) => (
                  <SelectItem
                    key={item.id}
                    value={toSelectValue(item.option_key)}
                    disabled={
                      !closed &&
                      Boolean(findBlockingStep(approvals, currentTicket.status, item.option_key))
                    }
                  >
                    {formatStatusLabel(schema, currentTicket.ticket_type, item.option_key, {
                      markInactive: true,
                    })}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>

          <div className="flex min-w-0 flex-col gap-1">
            <Label
              htmlFor={`${idPrefix}-priority`}
              className="text-[0.78125rem] font-semibold text-muted-foreground"
            >
              Priority
            </Label>
            <Select
              value={toSelectValue(currentTicket.priority)}
              disabled={readOnly}
              onValueChange={(nextValue) => {
                const nextPriority = fromSelectValue(nextValue) as Priority;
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
              <SelectTrigger id={`${idPrefix}-priority`} className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {priorityOptions.map((item) => (
                  <SelectItem key={item.id} value={toSelectValue(item.option_key)}>
                    {formatPriorityLabel(schema, item.option_key, { markInactive: true })}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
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

          <div className="flex min-w-0 flex-col gap-1">
            <Label
              htmlFor={`${idPrefix}-assignee`}
              className="text-[0.78125rem] font-semibold text-muted-foreground"
            >
              Assignee
            </Label>
            <Select
              value={toSelectValue(currentTicket.assignee_id ?? '')}
              disabled={readOnly}
              onValueChange={(nextValue) => {
                const nextAssignee = fromSelectValue(nextValue) || null;
                void requireDbAndRun((database) =>
                  updateTicketOptimistic(database, currentTicket.id, {
                    assignee_id: nextAssignee,
                  }),
                );
              }}
            >
              <SelectTrigger id={`${idPrefix}-assignee`} className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {buildAssigneeOptions(operators, usersById, currentTicket.assignee_id).map(
                  (opt) => (
                    <SelectItem key={opt.value} value={toSelectValue(opt.value)}>
                      {opt.value ? (
                        <span className="inline-flex items-center gap-2">
                          <UserAvatar
                            seed={opt.value}
                            userId={opt.value}
                            variant={usersById.get(opt.value)?.avatar_style}
                            avatarUpdatedAt={usersById.get(opt.value)?.avatar_updated_at}
                            size={18}
                            className="size-[18px]"
                          />
                          <span>{opt.label}</span>
                        </span>
                      ) : (
                        opt.label
                      )}
                    </SelectItem>
                  ),
                )}
              </SelectContent>
            </Select>
          </div>

          {groups.length > 0 && (
            <div className="flex min-w-0 flex-col gap-1">
              <Label
                htmlFor={`${idPrefix}-assignee-group`}
                className="text-[0.78125rem] font-semibold text-muted-foreground"
              >
                Group
              </Label>
              <Select
                value={toSelectValue(currentTicket.assignee_group_id ?? '')}
                disabled={readOnly}
                onValueChange={(nextValue) => {
                  const nextGroup = fromSelectValue(nextValue) || null;
                  void requireDbAndRun((database) =>
                    updateTicketOptimistic(database, currentTicket.id, {
                      assignee_group_id: nextGroup,
                    }),
                  );
                }}
              >
                <SelectTrigger id={`${idPrefix}-assignee-group`} className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {buildGroupOptions(groups, currentTicket.assignee_group_id).map((opt) => (
                    <SelectItem key={opt.value} value={toSelectValue(opt.value)}>
                      {opt.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          )}
        </div>

        <dl className="m-0 flex flex-wrap gap-x-5 gap-y-2 text-[0.8125rem]">
          <div>
            <dt className="text-[0.78125rem] font-semibold text-muted-foreground">Requester</dt>
            <dd className="m-0 inline-flex items-center gap-1.5 text-[var(--color-ink-secondary)] tabular-nums">
              {(() => {
                const reqSeed =
                  currentTicket.requester_id ??
                  resolveExternalRequesterSeed(
                    currentTicket.requester_email,
                    currentTicket.requester_name,
                  );
                return reqSeed ? (
                  <UserAvatar
                    seed={reqSeed}
                    userId={currentTicket.requester_id}
                    variant={
                      currentTicket.requester_id
                        ? usersById.get(currentTicket.requester_id)?.avatar_style
                        : 'emblem'
                    }
                    avatarUpdatedAt={
                      currentTicket.requester_id
                        ? usersById.get(currentTicket.requester_id)?.avatar_updated_at
                        : null
                    }
                    size={18}
                  />
                ) : null;
              })()}
              <span>
                {requesterLabel}
                {currentTicket.requester_email ? ` (${currentTicket.requester_email})` : ''}
                {!currentTicket.requester_id ? ' [External]' : ''}
              </span>
            </dd>
          </div>
          <div>
            <dt className="text-[0.78125rem] font-semibold text-muted-foreground">Created</dt>
            <dd className="m-0 font-mono text-xs font-medium text-[var(--color-ink-secondary)] tabular-nums">
              <time dateTime={currentTicket.created_at}>
                {formatTimestamp(currentTicket.created_at)}
              </time>
            </dd>
          </div>
          <div>
            <dt className="text-[0.78125rem] font-semibold text-muted-foreground">Updated</dt>
            <dd className="m-0 font-mono text-xs font-medium text-[var(--color-ink-secondary)] tabular-nums">
              <time dateTime={currentTicket.updated_at}>
                {formatTimestamp(currentTicket.updated_at)}
              </time>
            </dd>
          </div>
          {currentTicket.closed_at && (
            <div>
              <dt className="text-[0.78125rem] font-semibold text-muted-foreground">Closed</dt>
              <dd className="m-0 font-mono text-xs font-medium text-[var(--color-ink-secondary)] tabular-nums">
                <time dateTime={currentTicket.closed_at}>
                  {formatTimestamp(currentTicket.closed_at)}
                </time>
              </dd>
            </div>
          )}
          <div>
            <dt className="text-[0.78125rem] font-semibold text-muted-foreground">Version</dt>
            <dd className="m-0 font-mono text-xs font-medium text-[var(--color-ink-secondary)] tabular-nums">
              v{currentTicket.version}
            </dd>
          </div>
        </dl>
        {alert && <TicketAlert alert={alert} />}
      </header>

      {actionError && (
        <Alert variant="destructive">
          <AlertTriangle aria-hidden="true" focusable="false" />
          <AlertDescription>{actionError}</AlertDescription>
        </Alert>
      )}

      <div>
        <div
          role="tablist"
          aria-label="Ticket detail sections"
          className="flex gap-1 overflow-x-auto border-b border-border"
        >
          <button
            ref={overviewTabRef}
            id={overviewTabId}
            type="button"
            role="tab"
            aria-selected={activeTab === 'overview'}
            aria-controls={overviewPanelId}
            tabIndex={activeTab === 'overview' ? 0 : -1}
            className={SUB_TAB_CLASS}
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
            id={auditTabId}
            type="button"
            role="tab"
            aria-selected={activeTab === 'audit'}
            aria-controls={auditPanelId}
            tabIndex={activeTab === 'audit' ? 0 : -1}
            className={SUB_TAB_CLASS}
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
          id={overviewPanelId}
          role="tabpanel"
          aria-labelledby={overviewTabId}
          hidden={activeTab !== 'overview'}
          className={cn('flex-col gap-5 pt-4', activeTab === 'overview' ? 'flex' : 'hidden')}
        >
          {hasApprovals && (
            <ApprovalsPanel
              key={currentTicket.id}
              ticket={currentTicket}
              approvals={approvals}
              paging={paging?.approvals}
              currentUserId={currentUserId}
              usersById={usersById}
              groups={groups}
              schema={schema}
              readOnly={readOnly}
            />
          )}

          <Card className="gap-3 py-4">
            <CardHeader className="px-4 py-0">
              <CardTitle>
                <h3 className="text-[0.9375rem] font-semibold text-foreground">Description</h3>
              </CardTitle>
            </CardHeader>
            <CardContent className="px-4">
              {readOnly ? (
                <p className="m-0 break-words whitespace-pre-wrap text-sm text-foreground">
                  {currentTicket.description || 'No description provided.'}
                </p>
              ) : (
                <form onSubmit={handleDescriptionSubmit} className="flex flex-col gap-2">
                  <Label htmlFor={`${idPrefix}-description`} className="sr-only">
                    Description
                  </Label>
                  <Textarea
                    id={`${idPrefix}-description`}
                    rows={4}
                    value={effectiveDescriptionDraft}
                    aria-invalid={descriptionLengthError ? true : undefined}
                    aria-describedby={
                      descriptionLengthError ? `${idPrefix}-description-error` : undefined
                    }
                    onChange={(event) => setDescriptionDraft(event.target.value)}
                    onPaste={pasteFilesHandler(canAttach, (files) =>
                      enqueueUploads(files, { visibility: ticketUploadVisibility }),
                    )}
                  />
                  {descriptionLengthError && (
                    <p
                      id={`${idPrefix}-description-error`}
                      className="text-xs font-medium text-[var(--color-critical-fg)] tabular-nums"
                    >
                      {descriptionLengthError}
                    </p>
                  )}
                  {descriptionDirty && (
                    <div>
                      <Button type="submit" size="compact">
                        Save Description
                      </Button>
                    </div>
                  )}
                </form>
              )}
              {(canAttach ||
                ticketAttachments.length > 0 ||
                uploadQueue.tasks.length > 0 ||
                paging?.attachments.error) && (
                <div className="mt-3 flex flex-col gap-2">
                  <AttachmentList
                    attachments={ticketAttachments}
                    downloadUrl={attachmentDownloadUrl}
                    showVisibility={true}
                    onRemove={readOnly ? undefined : handleRemoveAttachment}
                    onError={setActionError}
                  />
                  {paging && <ListMore list={paging.attachments} label="Show more attachments" />}
                  {canAttach && (
                    <div className="flex flex-wrap items-center gap-2">
                      <Select
                        value={ticketUploadVisibility}
                        onValueChange={(nextValue) =>
                          setTicketUploadVisibility(nextValue as CommentVisibility)
                        }
                      >
                        <SelectTrigger
                          aria-label="Attachment visibility"
                          size="sm"
                          className="w-32"
                        >
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                          {COMMENT_VISIBILITIES.map((vis) => (
                            <SelectItem key={vis} value={vis}>
                              <VisibilityLabel visibility={vis} />
                            </SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                      <AttachmentDropzone
                        busy={uploadQueue.isUploading}
                        onFiles={(files) =>
                          enqueueUploads(files, { visibility: ticketUploadVisibility })
                        }
                      />
                    </div>
                  )}
                  <AttachmentUploadList
                    tasks={uploadQueue.tasks}
                    onResume={uploadQueue.resume}
                    onCancel={uploadQueue.cancel}
                  />
                </div>
              )}
            </CardContent>
          </Card>

          <Card className="gap-3 py-4">
            <CardHeader className="px-4 py-0">
              <CardTitle>
                <h3 className="text-[0.9375rem] font-semibold text-foreground">
                  {TICKET_TYPE_LABELS[currentTicket.ticket_type]} Details
                </h3>
              </CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col gap-3 px-4">
              {detailsError && (
                <Alert variant="destructive">
                  <AlertTriangle aria-hidden="true" focusable="false" />
                  <AlertDescription>{detailsError}</AlertDescription>
                </Alert>
              )}
              <form onSubmit={handleDetailsSubmit} className="flex flex-col gap-3" noValidate>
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
                    <Button type="submit" variant="secondary" size="compact">
                      Save Details
                    </Button>
                  </div>
                )}
              </form>
            </CardContent>
          </Card>

          <Card className="gap-3 py-4">
            <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2 px-4 py-0">
              <CardTitle>
                <h3 className="text-[0.9375rem] font-semibold text-foreground">
                  Watchers &amp; Participants
                </h3>
              </CardTitle>
              {!readOnly && (
                <Button
                  type="button"
                  variant="outline"
                  size="compact"
                  onClick={() =>
                    void requireDbAndRun((database) =>
                      myWatch
                        ? deleteWatcherOptimistic(database, myWatch.id)
                        : watchTicketOptimistic(database, currentTicket.id, currentUserId),
                    )
                  }
                >
                  {myWatch ? (
                    <EyeOff className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                  ) : (
                    <Eye className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                  )}
                  <span>{myWatch ? 'Unwatch' : 'Watch'}</span>
                </Button>
              )}
            </CardHeader>
            <CardContent className="flex flex-col gap-1 px-4 text-sm text-foreground">
              {(['watcher', 'participant'] as const).map((role) => {
                const names = watchers
                  .filter((w) => w.role === role)
                  .map((w) =>
                    w.user_id ? (usersById.get(w.user_id)?.display_name ?? w.user_id) : (w.email ?? w.id),
                  );
                return (
                  <p key={role}>
                    <span className="font-semibold text-muted-foreground">
                      {role === 'watcher' ? 'Watchers' : 'Participants'}:
                    </span>{' '}
                    {names.length > 0 ? names.join(', ') : emptyListText(paging?.watchers, 'None')}
                  </p>
                );
              })}
              {paging && <ListMore list={paging.watchers} label="Show more watchers" />}
            </CardContent>
          </Card>

          <Card className="gap-3 py-4">
            <CardHeader className="px-4 py-0">
              <CardTitle>
                <h3 className="text-[0.9375rem] font-semibold text-foreground">
                  Linked Tickets ({paging?.links.total ?? links.length})
                </h3>
              </CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col gap-3 px-4">
              {!readOnly && linkedTicketSuggestions.length > 0 && (
                <div className="flex flex-col gap-2 rounded-[var(--radius-control)] border border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] p-3">
                  <h4
                    id={`${idPrefix}-suggested-links-heading`}
                    className="m-0 flex items-center gap-1.5 text-[0.8125rem] font-bold text-[var(--color-on-accent-soft)]"
                  >
                    <Sparkles className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                    <span>Suggested Links</span>
                  </h4>
                  <ul
                    className="flex flex-col gap-2"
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
                          className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-control)] border border-border bg-card px-2.5 py-2"
                        >
                          <div className="flex min-w-0 flex-wrap items-center gap-2">
                            <Badge variant="secondary" className="font-mono text-[0.71875rem]">
                              {formattedLinkType}
                            </Badge>
                            <span className="font-mono text-[0.8125rem] font-semibold text-primary tabular-nums">
                              {item.ticket_key}
                            </span>
                            <span className="text-sm text-foreground">{item.title}</span>
                            <StatusPill
                              schema={schema}
                              ticketType={item.ticket_type}
                              status={item.status}
                            />
                            <span className="rounded-full border border-[var(--color-accent-border)] bg-card px-1.5 py-0.5 font-mono text-[0.71875rem] leading-tight font-semibold text-[var(--color-on-accent-soft)] tabular-nums">
                              {confidencePercentLabel}
                            </span>
                          </div>
                          <div className="inline-flex flex-wrap items-center gap-1.5">
                            <Button
                              type="button"
                              variant="secondary"
                              size="compact"
                              disabled={isAcceptPending}
                              aria-label={`Accept suggested ${formattedLinkType} link to ${item.ticket_key}`}
                              onClick={() => void handleAcceptLinkedTicketSuggestion(item)}
                            >
                              Accept
                            </Button>
                            <Button
                              type="button"
                              variant="ghost"
                              size="compact"
                              aria-label={`Dismiss suggested ${formattedLinkType} link to ${item.ticket_key}`}
                              onClick={() => dismissLinkedTicket(item.ticket_id, item.link_type)}
                            >
                              Dismiss
                            </Button>
                          </div>
                        </li>
                      );
                    })}
                  </ul>
                </div>
              )}

              {links.length === 0 ? (
                <p className="text-[0.8125rem] text-muted-foreground">
                  {emptyListText(paging?.links, 'No linked tickets.')}
                </p>
              ) : (
                <ul className="flex flex-col gap-2">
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
                      <li
                        key={link.id}
                        className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-control)] border border-border bg-card p-2.5"
                      >
                        <div className="flex min-w-0 flex-wrap items-center gap-2">
                          <Badge variant="outline" className="font-mono text-[0.71875rem]">
                            {direction}
                          </Badge>
                          <Badge variant="secondary" className="font-mono text-[0.71875rem]">
                            <Link2 className="size-3 shrink-0" aria-hidden="true" focusable="false" />
                            <span>{formatSnakeLabel(link.link_type)}</span>
                          </Badge>
                          {onSelectTicket && link.peer_ticket_type ? (
                            <Button
                              type="button"
                              variant="link"
                              size="compact"
                              className="h-auto px-1 py-0 font-mono text-[0.8125rem] font-semibold tabular-nums"
                              onClick={() => onSelectTicket(peerId)}
                            >
                              {peerKey}
                            </Button>
                          ) : (
                            <span className="font-mono text-[0.8125rem] font-semibold text-primary tabular-nums">
                              {peerKey}
                            </span>
                          )}
                          <span className="max-w-96 truncate text-sm text-foreground" title={peerTitle}>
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
                              <Badge variant="outline" className="font-mono text-[0.71875rem]">
                                {formatSnakeLabel(link.peer_status)}
                              </Badge>
                            ))}
                        </div>
                        {!readOnly && (
                          <Button
                            type="button"
                            variant="outline"
                            size="compact"
                            className="border-[var(--color-critical-border)] text-[var(--color-critical-fg)] hover:border-destructive hover:bg-[var(--color-critical-bg)]"
                            aria-label={`Remove ${link.link_type} link to ${peerKey}`}
                            onClick={() =>
                              void requireDbAndRun((database) =>
                                deleteLinkOptimistic(database, link.id),
                              )
                            }
                          >
                            <Trash2 className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                            <span>Remove</span>
                          </Button>
                        )}
                      </li>
                    );
                  })}
                </ul>
              )}

              {paging && <ListMore list={paging.links} label="Show more links" />}

              {!readOnly && (
                <form
                  onSubmit={handleAddLink}
                  className="grid grid-cols-1 items-end gap-2 border-t border-border pt-3 sm:grid-cols-[minmax(9rem,12rem)_minmax(9rem,1fr)_minmax(12rem,1.5fr)_auto]"
                >
                  <div className="flex min-w-0 flex-col gap-1">
                    <Label
                      htmlFor={`${idPrefix}-link-type`}
                      className="text-[0.78125rem] font-semibold text-muted-foreground"
                    >
                      Link Type
                    </Label>
                    <Select
                      value={newLinkType}
                      onValueChange={(nextValue) => setNewLinkType(nextValue as LinkType)}
                    >
                      <SelectTrigger id={`${idPrefix}-link-type`} className="w-full">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {LINK_TYPES.map((lt) => (
                          <SelectItem key={lt} value={lt}>
                            {formatSnakeLabel(lt)}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </div>

                  <div className="flex min-w-0 flex-col gap-1">
                    <Label
                      htmlFor={`${idPrefix}-link-filter`}
                      className="text-[0.78125rem] font-semibold text-muted-foreground"
                    >
                      Filter Target
                    </Label>
                    <Input
                      id={`${idPrefix}-link-filter`}
                      type="search"
                      placeholder="Key or title..."
                      value={linkSearch}
                      onChange={(event) => setLinkSearch(event.target.value)}
                    />
                  </div>

                  <div className="flex min-w-0 flex-col gap-1">
                    <Label
                      htmlFor={`${idPrefix}-link-target`}
                      className="text-[0.78125rem] font-semibold text-muted-foreground"
                    >
                      Target Ticket
                    </Label>
                    <Select
                      value={toSelectValue(newLinkTargetId)}
                      disabled={linkTargetCandidates.length === 0}
                      onValueChange={(nextValue) => setNewLinkTargetId(fromSelectValue(nextValue))}
                    >
                      <SelectTrigger id={`${idPrefix}-link-target`} className="w-full">
                        <SelectValue placeholder="No matching active tickets" />
                      </SelectTrigger>
                      <SelectContent>
                        {linkTargetCandidates.length === 0 ? (
                          <SelectItem value={toSelectValue('')}>
                            No matching active tickets
                          </SelectItem>
                        ) : (
                          linkTargetCandidates.map((candidate) => (
                            <SelectItem key={candidate.id} value={toSelectValue(candidate.id)}>
                              {candidate.ticket_key} — {candidate.title}
                            </SelectItem>
                          ))
                        )}
                      </SelectContent>
                    </Select>
                  </div>

                  <Button type="submit" variant="secondary" size="compact" disabled={!newLinkTargetId}>
                    Add Link
                  </Button>
                </form>
              )}
            </CardContent>
          </Card>

          <Card className="gap-3 py-4">
            <CardHeader className="px-4 py-0">
              <CardTitle>
                <h3 className="text-[0.9375rem] font-semibold text-foreground">
                  Comments ({paging?.comments.total ?? comments.length})
                </h3>
              </CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col gap-3 px-4">
              {paging && <ListMore list={paging.comments} label="Show older comments" />}
              {comments.length === 0 ? (
                <p className="text-[0.8125rem] text-muted-foreground">
                  {emptyListText(paging?.comments, 'No comments yet.')}
                </p>
              ) : (
                <ul className="flex flex-col gap-2.5">
                  {comments.map((comment) => {
                    const authorName =
                      comment.author_display_name ??
                      commentAuthors.get(comment.author_id)?.display_name ??
                      'Operator';
                    const isAutomation =
                      comment.author_is_automation ??
                      commentAuthors.get(comment.author_id)?.is_automation;
                    const isAuthor = comment.author_id === currentUserId;
                    const isEditing = editingCommentId === comment.id;
                    const isInternal = comment.visibility === 'internal';

                    return (
                      <li
                        key={comment.id}
                        data-visibility={comment.visibility}
                        className={cn(
                          'flex flex-col gap-2 rounded-[var(--radius-control)] border p-3',
                          isInternal
                            ? 'border-[var(--color-internal-border)] border-s-[3px] border-s-[var(--color-internal-border)] bg-[var(--color-internal-surface)]'
                            : 'border-border bg-card',
                        )}
                      >
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <div className="flex flex-wrap items-center gap-2">
                            <UserAvatar
                              seed={comment.author_id}
                              userId={comment.author_id}
                              variant={
                                usersById.get(comment.author_id)?.avatar_style ??
                                comment.author_avatar_style
                              }
                              avatarUpdatedAt={
                                usersById.get(comment.author_id)?.avatar_updated_at ??
                                comment.author_avatar_updated_at
                              }
                              size={24}
                            />
                            <strong className="text-sm font-semibold text-foreground">
                              {authorName}
                            </strong>
                            {isAutomation && <AutomationBadge />}
                            <VisibilityBadge
                              visibility={comment.visibility}
                              data-comment-visibility={comment.visibility}
                            />
                            <time
                              dateTime={comment.created_at}
                              className="font-mono text-xs font-medium text-muted-foreground tabular-nums"
                            >
                              {formatTimestamp(comment.created_at)}
                            </time>
                            {comment.updated_at !== comment.created_at && (
                              <span className="text-xs text-muted-foreground">(edited)</span>
                            )}
                          </div>

                          {!readOnly && isAuthor && !isEditing && (
                            <Button
                              type="button"
                              variant="ghost"
                              size="compact"
                              onClick={() => {
                                setEditingCommentId(comment.id);
                                setEditingCommentBody(comment.body);
                              }}
                            >
                              <Pencil className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                              <span>Edit</span>
                            </Button>
                          )}
                        </div>

                        {isEditing ? (
                          <form
                            onSubmit={(event) => void handleSaveEditedComment(event, comment.id)}
                            className="flex flex-col gap-2"
                          >
                            <Label
                              htmlFor={`${idPrefix}-edit-comment-${comment.id}`}
                              className="sr-only"
                            >
                              Edit comment body
                            </Label>
                            <Textarea
                              id={`${idPrefix}-edit-comment-${comment.id}`}
                              rows={3}
                              value={editingCommentBody}
                              aria-invalid={editCommentLengthError ? true : undefined}
                              aria-describedby={
                                editCommentLengthError
                                  ? `${idPrefix}-edit-comment-${comment.id}-error`
                                  : undefined
                              }
                              onChange={(event) => setEditingCommentBody(event.target.value)}
                            />
                            {editCommentLengthError && (
                              <p
                                id={`${idPrefix}-edit-comment-${comment.id}-error`}
                                className="text-xs font-medium text-[var(--color-critical-fg)] tabular-nums"
                              >
                                {editCommentLengthError}
                              </p>
                            )}
                            <div className="inline-flex items-center gap-1.5">
                              <Button type="submit" size="compact">
                                Save
                              </Button>
                              <Button
                                type="button"
                                variant="outline"
                                size="compact"
                                onClick={() => {
                                  setEditingCommentId(null);
                                  setEditingCommentBody('');
                                }}
                              >
                                Cancel
                              </Button>
                            </div>
                          </form>
                        ) : (
                          <p className="m-0 break-words whitespace-pre-wrap text-sm text-foreground">
                            {comment.body}
                          </p>
                        )}
                        <AttachmentList
                          attachments={attachmentsByComment.get(comment.id) ?? []}
                          downloadUrl={attachmentDownloadUrl}
                          showVisibility={true}
                          onRemove={readOnly ? undefined : handleRemoveAttachment}
                          onError={setActionError}
                        />
                      </li>
                    );
                  })}
                </ul>
              )}

              {!readOnly && (
                <form
                  onSubmit={handleAddComment}
                  data-visibility={newCommentVisibility}
                  className={cn(
                    'flex flex-col gap-2.5 border-t border-border pt-3 transition-colors duration-[var(--motion-duration-fast)]',
                    newCommentVisibility === 'internal' &&
                      'rounded-[var(--radius-control)] border border-[var(--color-internal-border)] border-s-[3px] border-s-[var(--color-internal-border)] bg-[var(--color-internal-surface)] p-3',
                  )}
                >
                  <div className="max-w-48 space-y-1">
                    <Label
                      htmlFor={`${idPrefix}-comment-vis`}
                      className="text-[0.78125rem] font-semibold text-muted-foreground"
                    >
                      Visibility
                    </Label>
                    <Select
                      value={newCommentVisibility}
                      onValueChange={(nextValue) =>
                        setNewCommentVisibility(nextValue as CommentVisibility)
                      }
                    >
                      <SelectTrigger id={`${idPrefix}-comment-vis`} className="w-full">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {COMMENT_VISIBILITIES.map((vis) => (
                          <SelectItem key={vis} value={vis}>
                            <VisibilityLabel visibility={vis} />
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </div>

                  <div className="flex flex-col gap-1">
                    <Label
                      htmlFor={`${idPrefix}-new-comment`}
                      className="text-[0.78125rem] font-semibold text-muted-foreground"
                    >
                      New Comment
                    </Label>
                    <Textarea
                      id={`${idPrefix}-new-comment`}
                      rows={3}
                      className={cn(
                        'transition-colors duration-[var(--motion-duration-fast)]',
                        newCommentVisibility === 'internal' &&
                          'border-[var(--color-internal-border)] bg-[var(--color-internal-surface)]',
                      )}
                      placeholder={
                        newCommentVisibility === 'internal'
                          ? 'Internal operator note (hidden from requesters)...'
                          : 'Public reply visible to requester...'
                      }
                      value={newCommentBody}
                      aria-invalid={newCommentLengthError ? true : undefined}
                      aria-describedby={
                        newCommentLengthError ? `${idPrefix}-new-comment-error` : undefined
                      }
                      onChange={(event) => setNewCommentBody(event.target.value)}
                      onPaste={pasteFilesHandler(canAttach, (files) =>
                        setStagedCommentFiles((prev) => [...prev, ...files]),
                      )}
                    />
                    {newCommentLengthError && (
                      <p
                        id={`${idPrefix}-new-comment-error`}
                        className="text-xs font-medium text-[var(--color-critical-fg)] tabular-nums"
                      >
                        {newCommentLengthError}
                      </p>
                    )}
                  </div>

                  {canAttach && (
                    <div className="flex flex-col gap-2">
                      {stagedCommentFiles.length > 0 && (
                        <ul aria-label="Files to attach" className="flex flex-wrap gap-1.5">
                          {stagedCommentFiles.map((file, index) => (
                            <li key={`${file.name}-${index}`}>
                              <Badge variant="outline" className="gap-1 font-normal">
                                <span className="max-w-48 truncate">{file.name}</span>
                                <button
                                  type="button"
                                  aria-label={`Remove ${file.name}`}
                                  className="cursor-pointer text-muted-foreground hover:text-foreground"
                                  onClick={() =>
                                    setStagedCommentFiles((prev) =>
                                      prev.filter((_, i) => i !== index),
                                    )
                                  }
                                >
                                  <X className="size-3" aria-hidden="true" focusable="false" />
                                </button>
                              </Badge>
                            </li>
                          ))}
                        </ul>
                      )}
                      <AttachmentDropzone
                        busy={uploadQueue.isUploading}
                        hint="Files upload with the comment's visibility when you post it."
                        onFiles={(files) => setStagedCommentFiles((prev) => [...prev, ...files])}
                      />
                    </div>
                  )}

                  <div>
                    <Button type="submit" size="compact">
                      Post Comment
                    </Button>
                  </div>
                </form>
              )}
            </CardContent>
          </Card>
        </div>

        <div
          id={auditPanelId}
          role="tabpanel"
          aria-labelledby={auditTabId}
          hidden={activeTab !== 'audit'}
          className={cn('flex-col gap-3 pt-4', activeTab === 'audit' ? 'flex' : 'hidden')}
        >
          {activeTab === 'audit' && (
            <TicketAuditHistory
              key={currentTicket.id}
              ticket={currentTicket}
              active={true}
              usersById={usersById}
              groups={groups}
              activeTickets={activeTickets}
              onSelectTicket={onSelectTicket}
            />
          )}
        </div>
      </div>
    </section>
  );
}
