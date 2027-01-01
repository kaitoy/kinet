import {
  AlertCircle,
  ArrowLeft,
  ChevronLeft,
  ChevronRight,
  RotateCcw,
  Search,
} from 'lucide-react';
import {
  type FormEvent,
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
import { ColumnPicker } from '@/components/ui/column-picker';
import {
  DataTable,
  type DataTableFilterValues,
  type DataTableSort,
} from '@/components/ui/data-table';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import type { TicketExternalRef } from '@/generated/api/types.gen';
import { useColumnVisibility } from '@/lib/useColumnVisibility';
import { useDelayedPending } from '@/shared/DesignPrimitives';
import { apiFetch } from '@/shared/api';
import { buildListQuery, type ListFilter } from '@/shared/listQuery';
import { getDetailFields, getStatusOptions } from '@/shared/ticketSchema';
import { type GrowingListStatus, useGrowingList } from '@/shared/useGrowingList';
import {
  APPROVAL_TICKET_TYPES,
  type Page,
  type Priority,
  type TicketAttachmentRecord,
  type TicketCommentRecord,
  type TicketLinkRecord,
  type TicketRecord,
  type TicketSchemaBundle,
  type TicketType,
  type TicketApprovalRecord,
  type TicketWatcherRecord,
  type UserRecord,
} from '@/shared/types';
import { useOpsTicketSchema } from '../TicketSchemaContext';
import { TicketDetail } from './TicketDetail';
import { buildTicketColumns } from './ticketColumns';
import { useReadOnly } from '../readOnly';

/** Comment with the attachments that belong to it. */
interface CommentWithAttachments extends TicketCommentRecord {
  attachments: TicketAttachmentRecord[];
}

/** A list as far as it has been loaded. */
type LoadedList<T> = GrowingListStatus & { items: T[] };

/** Lists of the ticket on screen. */
interface ArchiveLists {
  comments: LoadedList<CommentWithAttachments>;
  attachments: LoadedList<TicketAttachmentRecord>;
  links: LoadedList<TicketLinkRecord>;
  watchers: LoadedList<TicketWatcherRecord>;
  approvals: LoadedList<TicketApprovalRecord>;
}

const PENDING_LIST: LoadedList<never> = {
  items: [],
  total: 0,
  hasMore: false,
  loading: true,
  error: null,
  loadMore: () => undefined,
};
const PENDING_LISTS: ArchiveLists = {
  comments: PENDING_LIST,
  attachments: PENDING_LIST,
  links: PENDING_LIST,
  watchers: PENDING_LIST,
  approvals: PENDING_LIST,
};

const TICKET_LEVEL_FILES: ListFilter[] = [['on_comment', 'eq', 'false']];

/** Attaches the files of one page of comments of the ticket at `base`, all pages of them. */
async function withAttachments(
  base: string,
  comments: CommentWithAttachments[],
  signal: AbortSignal,
): Promise<CommentWithAttachments[]> {
  if (comments.length === 0) {
    return comments;
  }
  const files: TicketAttachmentRecord[] = [];
  let page: Page<TicketAttachmentRecord>;
  do {
    const query = buildListQuery({
      filters: [['comment_id', 'in', comments.map((comment) => comment.id).join(',')]],
      limit: 1000,
      offset: files.length,
    });
    page = await apiFetch<Page<TicketAttachmentRecord>>(`${base}/attachments?${query}`, { signal });
    files.push(...page.items);
  } while (page.items.length > 0 && files.length < page.total);
  return comments.map((comment) => ({
    ...comment,
    attachments: files.filter((file) => file.comment_id === comment.id),
  }));
}

/** Props for {@link ArchiveSearchView}. */
export interface ArchiveSearchViewProps {
  /** Assignable operator directory used in the Assignee filter and detail preview. */
  operators: UserRecord[];
  /** Lookup map of all known users keyed by user ID. */
  usersById: Map<string, UserRecord>;
  /** Currently signed-in operator user ID. */
  currentUserId?: string;
  /** Optional ticket ID to auto-load into the read-only detail preview pane. */
  initialTicketId?: string | null;
  /** Optional monotonic sequence number paired with {@link initialTicketId} so re-selecting the same ticket reloads its detail. */
  initialTicketSeq?: number;
  /** Callback invoked when an archived or closed ticket is reopened into the active queue. */
  onTicketReopened: (ticket: TicketRecord) => void;
  /** Optional callback to return to the active ticket queue. */
  onBackToActive?: () => void;
}

interface ArchiveSearchFilters {
  q: string;
  ticketKey: string;
  title: string;
  requester: string;
  ticketType: TicketType | '';
  status: string;
  priority: Priority | '';
  assigneeId: string;
  customFilters: Record<string, string | string[]>;
  includeArchived: boolean;
  sort: DataTableSort | null;
}

const INITIAL_FILTERS: ArchiveSearchFilters = {
  q: '',
  ticketKey: '',
  title: '',
  requester: '',
  ticketType: '',
  status: '',
  priority: '',
  assigneeId: '',
  customFilters: {},
  includeArchived: true,
  sort: null,
};

const PAGE_SIZE = 25;

function isAbortError(error: unknown): boolean {
  return error instanceof Error && error.name === 'AbortError';
}

const TEXT_FILTER_KINDS = new Set(['text', 'textarea', 'number', 'datetime']);

/** Filters on custom fields, by the kind the API resolves for the wanted ticket type. */
function detailFilters(filters: ArchiveSearchFilters, schema: TicketSchemaBundle): ListFilter[] {
  return Object.entries(filters.customFilters).flatMap(([key, value]) => {
    const definitions = schema.fields.filter(
      (field) => field.storage_kind === 'detail' && field.field_key === key,
    );
    const definition =
      definitions.find((field) => field.scope === filters.ticketType) ??
      definitions.find((field) => field.scope === 'global') ??
      definitions[0];
    const op = definition && TEXT_FILTER_KINDS.has(definition.field_kind) ? 'like' : 'eq';
    const values = Array.isArray(value) ? value : [value];
    return values.map((entry): ListFilter => [`details.${key}`, op, entry]);
  });
}

function hasCustomFilters(filters: ArchiveSearchFilters): boolean {
  const hasDetailFilters = Object.values(filters.customFilters).some((v) =>
    Array.isArray(v) ? v.length > 0 : Boolean(v.trim()),
  );
  return Boolean(
    filters.q.trim() ||
      filters.ticketKey.trim() ||
      filters.title.trim() ||
      filters.requester.trim() ||
      filters.ticketType ||
      filters.status ||
      filters.priority ||
      filters.assigneeId ||
      hasDetailFilters ||
      !filters.includeArchived ||
      filters.sort,
  );
}

/**
 * Server-backed archive and full history search workspace featuring a full-width
 * sortable, filterable, resizable {@link DataTable} with dynamic custom-field
 * columns above a read-only {@link TicketDetail} preview pane.
 */
export function ArchiveSearchView({
  operators,
  usersById,
  currentUserId = '',
  initialTicketId = null,
  initialTicketSeq,
  onTicketReopened,
  onBackToActive,
}: ArchiveSearchViewProps) {
  const workspaceReadOnly = useReadOnly();
  const idPrefix = useId();
  const schema = useOpsTicketSchema();
  // Read by `runSearch`, which must not change (and search again) when the schema does.
  const schemaRef = useRef(schema);
  schemaRef.current = schema;
  const [draftQ, setDraftQ] = useState('');
  const [draftIncludeArchived, setDraftIncludeArchived] = useState(true);
  const [submittedFilters, setSubmittedFilters] =
    useState<ArchiveSearchFilters>(INITIAL_FILTERS);
  const [offset, setOffset] = useState(0);

  const [results, setResults] = useState<TicketRecord[]>([]);
  const [total, setTotal] = useState(0);
  const [searchLoading, setSearchLoading] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);

  const [selectedTicket, setSelectedTicket] = useState<TicketRecord | null>(null);
  const [selectedAlert, setSelectedAlert] = useState<TicketExternalRef | null>(null);
  // Set on click, before the ticket itself arrives, so that everything loads at once.
  const [listTicketId, setListTicketId] = useState<string | null>(null);
  // Changes on every click, so that clicking the ticket on screen reloads its lists too.
  const [reloadKey, setReloadKey] = useState(0);
  const listBase =
    listTicketId === null ? null : `/api/v1/tickets/${encodeURIComponent(listTicketId)}`;
  const comments = useGrowingList<CommentWithAttachments>(listBase && `${listBase}/comments`, {
    newestFirst: true,
    reloadKey,
    enrich: (items, signal) => withAttachments(listBase!, items, signal),
  });
  const attachments = useGrowingList<TicketAttachmentRecord>(
    listBase && `${listBase}/attachments`,
    { filters: TICKET_LEVEL_FILES, reloadKey },
  );
  const links = useGrowingList<TicketLinkRecord>(listBase && `${listBase}/links`, { reloadKey });
  const watchers = useGrowingList<TicketWatcherRecord>(listBase && `${listBase}/watchers`, {
    reloadKey,
  });
  // Skips the request for types without approvals. An unknown type still asks.
  const listTicketType = results.find((ticket) => ticket.id === listTicketId)?.ticket_type;
  const mayHaveApprovals =
    !listTicketType || (APPROVAL_TICKET_TYPES as readonly TicketType[]).includes(listTicketType);
  const approvals = useGrowingList<TicketApprovalRecord>(
    listBase && mayHaveApprovals ? `${listBase}/approvals` : null,
    { reloadKey },
  );
  // Until the clicked ticket arrives, the previous one stays on screen without lists.
  const lists: ArchiveLists =
    selectedTicket?.id === listTicketId
      ? { comments, attachments, links, watchers, approvals }
      : PENDING_LISTS;
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);
  const showSearchLoading = useDelayedPending(searchLoading && results.length === 0);
  const showDetailLoading = useDelayedPending(detailLoading);

  const searchAbortRef = useRef<AbortController | null>(null);
  const searchSeqRef = useRef(0);
  const detailAbortRef = useRef<AbortController | null>(null);
  const detailSeqRef = useRef(0);

  const runSearch = useCallback(
    async (filters: ArchiveSearchFilters, targetOffset: number) => {
      searchAbortRef.current?.abort();
      const controller = new AbortController();
      searchAbortRef.current = controller;
      const requestSeq = ++searchSeqRef.current;

      setSearchLoading(true);
      setSearchError(null);
      try {
        const query = buildListQuery({
          filters: [
            ['text', 'like', filters.q],
            ['ticket_key', 'like', filters.ticketKey],
            ['title', 'like', filters.title],
            ['requester', 'like', filters.requester],
            ['ticket_type', 'eq', filters.ticketType],
            ['status', 'eq', filters.status],
            ['priority', 'eq', filters.priority],
            ['assignee_id', 'eq', filters.assigneeId],
            ...detailFilters(filters, schemaRef.current),
            ['is_archived', 'eq', filters.includeArchived ? '' : 'false'],
          ],
          sort: filters.sort && {
            ...filters.sort,
            field: filters.sort.field.replace(/^detail:/, 'details.'),
          },
          limit: PAGE_SIZE,
          offset: targetOffset,
        });
        const data = await apiFetch<Page<TicketRecord>>(
          `/api/v1/tickets/search?${query}`,
          { signal: controller.signal },
        );
        if (controller.signal.aborted || requestSeq !== searchSeqRef.current) {
          return;
        }
        setResults(data.items);
        setTotal(data.total);
        setOffset(data.offset);
      } catch (error) {
        if (
          controller.signal.aborted ||
          requestSeq !== searchSeqRef.current ||
          isAbortError(error)
        ) {
          return;
        }
        setSearchError(error instanceof Error ? error.message : 'Archive search failed.');
      } finally {
        if (!controller.signal.aborted && requestSeq === searchSeqRef.current) {
          setSearchLoading(false);
        }
      }
    },
    [],
  );

  useEffect(() => {
    void runSearch(INITIAL_FILTERS, 0);
    return () => {
      searchAbortRef.current?.abort();
      detailAbortRef.current?.abort();
    };
  }, [runSearch]);

  const handleSelectRow = useCallback(async (ticketId: string) => {
    detailAbortRef.current?.abort();
    const controller = new AbortController();
    detailAbortRef.current = controller;
    const requestSeq = ++detailSeqRef.current;

    setListTicketId(ticketId);
    setReloadKey((key) => key + 1);
    setDetailLoading(true);
    setDetailError(null);
    try {
      const { ticket } = await apiFetch<{ ticket: TicketRecord }>(
        `/api/v1/tickets/${encodeURIComponent(ticketId)}`,
        {
          signal: controller.signal,
        },
      );
      if (controller.signal.aborted || requestSeq !== detailSeqRef.current) {
        return;
      }
      setSelectedTicket(ticket);
      setSelectedAlert(null);
      if (ticket.ticket_type === 'incident') {
        // Most Incidents have no alert, so the ticket does not wait for it, nor fail without it.
        apiFetch<TicketExternalRef | null>(
          `/api/v1/tickets/${encodeURIComponent(ticketId)}/external-ref`,
          { signal: controller.signal },
        ).then(
          (alert) => {
            if (!controller.signal.aborted) {
              setSelectedAlert(alert);
            }
          },
          () => {},
        );
      }
    } catch (error) {
      if (
        controller.signal.aborted ||
        requestSeq !== detailSeqRef.current ||
        isAbortError(error)
      ) {
        return;
      }
      setSelectedTicket(null);
      setDetailError(error instanceof Error ? error.message : 'Unable to load ticket details.');
    } finally {
      if (!controller.signal.aborted && requestSeq === detailSeqRef.current) {
        setDetailLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    if (initialTicketId) {
      void handleSelectRow(initialTicketId);
    }
  }, [handleSelectRow, initialTicketId, initialTicketSeq]);

  async function handleReopenSelected() {
    if (!selectedTicket) {
      return;
    }
    const reopened = await apiFetch<TicketRecord>(
      `/api/v1/tickets/${encodeURIComponent(selectedTicket.id)}/reopen`,
      { method: 'POST' },
    );
    onTicketReopened(reopened);
  }

  function handleSearchSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const nextSubmitted: ArchiveSearchFilters = {
      ...submittedFilters,
      q: draftQ,
      includeArchived: draftIncludeArchived,
    };
    setSubmittedFilters(nextSubmitted);
    void runSearch(nextSubmitted, 0);
  }

  function handleResetFilters() {
    setDraftQ('');
    setDraftIncludeArchived(true);
    setSubmittedFilters(INITIAL_FILTERS);
    void runSearch(INITIAL_FILTERS, 0);
  }

  const applyImmediateFilters = useCallback(
    (updater: (prev: ArchiveSearchFilters) => ArchiveSearchFilters) => {
      setSubmittedFilters((prev) => {
        const next = updater({
          ...prev,
          q: draftQ,
          includeArchived: draftIncludeArchived,
        });
        void runSearch(next, 0);
        return next;
      });
    },
    [draftIncludeArchived, draftQ, runSearch],
  );

  const handleTableFilterChange = useCallback(
    (filterKey: string, value: string | string[] | undefined) => {
      const scalar = typeof value === 'string' ? value : '';
      applyImmediateFilters((prev) => {
        switch (filterKey) {
          case 'ticket_key':
            return { ...prev, ticketKey: scalar };
          case 'title':
            return { ...prev, title: scalar };
          case 'requester':
            return { ...prev, requester: scalar };
          case 'ticket_type': {
            const nextType = scalar as TicketType | '';
            const compatibleStatus =
              !nextType ||
              !prev.status ||
              getStatusOptions(schema, nextType, { includeInactive: true }).some(
                (o) => o.option_key === prev.status,
              )
                ? prev.status
                : '';
            const validDetailKeys = nextType
              ? new Set(getDetailFields(schema, nextType).map((f) => f.field_key))
              : null;
            const nextCustomFilters = validDetailKeys
              ? Object.fromEntries(
                  Object.entries(prev.customFilters).filter(([k]) => validDetailKeys.has(k)),
                )
              : prev.customFilters;
            const nextSort =
              validDetailKeys &&
              prev.sort?.field.startsWith('detail:') &&
              !validDetailKeys.has(prev.sort.field.slice('detail:'.length))
                ? null
                : prev.sort;
            return {
              ...prev,
              ticketType: nextType,
              status: compatibleStatus,
              customFilters: nextCustomFilters,
              sort: nextSort,
            };
          }
          case 'status':
            return { ...prev, status: scalar };
          case 'priority':
            return { ...prev, priority: scalar as Priority | '' };
          case 'assignee':
            return { ...prev, assigneeId: scalar };
          default: {
            if (!filterKey.startsWith('detail:')) {
              return prev;
            }
            const detailKey = filterKey.slice('detail:'.length);
            const nextCustom = { ...prev.customFilters };
            const hasValue = Array.isArray(value)
              ? value.length > 0
              : typeof value === 'string' && value.length > 0;
            if (hasValue && value !== undefined) {
              nextCustom[detailKey] = value;
            } else {
              delete nextCustom[detailKey];
            }
            return { ...prev, customFilters: nextCustom };
          }
        }
      });
    },
    [applyImmediateFilters, schema],
  );

  const handleSortChange = useCallback(
    (nextSort: DataTableSort | null) => {
      applyImmediateFilters((prev) => ({ ...prev, sort: nextSort }));
    },
    [applyImmediateFilters],
  );

  const allColumns = useMemo(
    () =>
      buildTicketColumns({
        schema,
        operators,
        usersById,
        selectedTicketType: submittedFilters.ticketType || null,
        hideTypeFilter: false,
        hideTypeColumn: false,
        includeInactiveOptions: true,
        showArchivedColumn: true,
        onActivateTicket: (ticket) => void handleSelectRow(ticket.id),
      }),
    [handleSelectRow, operators, schema, submittedFilters.ticketType, usersById],
  );

  const { visibleColumns, options, selected, setSelected, reset, customized } =
    useColumnVisibility('ops-archive', allColumns);

  const tableFilters = useMemo<DataTableFilterValues>(() => {
    const map: DataTableFilterValues = {
      ticket_key: submittedFilters.ticketKey,
      ticket_type: submittedFilters.ticketType,
      title: submittedFilters.title,
      priority: submittedFilters.priority,
      status: submittedFilters.status,
      assignee: submittedFilters.assigneeId,
      requester: submittedFilters.requester,
    };
    for (const [key, value] of Object.entries(submittedFilters.customFilters)) {
      map[`detail:${key}`] = value;
    }
    return map;
  }, [submittedFilters]);

  const canReset =
    Boolean(draftQ.trim()) || !draftIncludeArchived || hasCustomFilters(submittedFilters);
  const startNum = total === 0 ? 0 : offset + 1;
  const endNum = Math.min(total, offset + results.length);
  const hasPrev = offset > 0;
  const hasNext = offset + PAGE_SIZE < total;

  return (
    <section className="flex min-w-0 flex-col gap-2.5" aria-label="Archive search">
      <Card className="gap-2 p-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="text-base leading-[1.3] font-bold tracking-[-0.01em] text-foreground">
            Archive &amp; Full History Search
          </h2>
          {onBackToActive && (
            <Button type="button" variant="outline" size="compact" onClick={onBackToActive}>
              <ArrowLeft className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Back to Active Queue</span>
            </Button>
          )}
        </div>

        <form
          onSubmit={handleSearchSubmit}
          className="flex flex-wrap items-center gap-2"
        >
          <div className="relative min-w-[14rem] flex-1">
            <Label htmlFor={`${idPrefix}-q`} className="sr-only">
              Keyword
            </Label>
            <Search
              className="pointer-events-none absolute start-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground"
              aria-hidden="true"
              focusable="false"
            />
            <Input
              id={`${idPrefix}-q`}
              type="search"
              spellCheck={false}
              autoCorrect="off"
              autoCapitalize="none"
              placeholder="Search ticket key, title, or description..."
              value={draftQ}
              onChange={(event) => setDraftQ(event.target.value)}
              className="h-8 ps-7.5 text-[0.8125rem] [@media(pointer:coarse)]:h-[var(--control-height)]"
            />
          </div>

          <div className="flex h-8 items-center gap-2 px-1 [@media(pointer:coarse)]:h-[var(--control-height)]">
            <Checkbox
              id={`${idPrefix}-include-archived`}
              checked={draftIncludeArchived}
              onCheckedChange={(checked) => setDraftIncludeArchived(checked === true)}
            />
            <Label
              htmlFor={`${idPrefix}-include-archived`}
              className="cursor-pointer text-[0.8125rem] font-medium text-foreground"
            >
              Include archived
            </Label>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            <Button
              type="submit"
              size="compact"
              aria-busy={searchLoading}
              className="[@media(pointer:coarse)]:h-[var(--control-height)]"
            >
              <Search className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Search Archive</span>
            </Button>
            <Button
              type="button"
              variant="outline"
              size="compact"
              disabled={!canReset || searchLoading}
              className="[@media(pointer:coarse)]:h-[var(--control-height)]"
              onClick={handleResetFilters}
            >
              <RotateCcw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Reset</span>
            </Button>
            <ColumnPicker
              options={options}
              value={selected}
              onChange={setSelected}
              onReset={reset}
              customized={customized}
            />
          </div>
        </form>
      </Card>

      {searchError && (
        <Alert variant="destructive">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{searchError}</AlertDescription>
        </Alert>
      )}

      <Card className="flex min-w-0 flex-col gap-0 overflow-hidden py-0">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-muted/40 px-3 py-1.5">
          <span className="font-mono text-xs font-medium text-muted-foreground tabular-nums">
            Showing {startNum}–{endNum} of {total}
          </span>
          <div className="inline-flex items-center gap-1.5">
            <Button
              type="button"
              variant="outline"
              size="compact"
              disabled={!hasPrev || searchLoading}
              onClick={() => void runSearch(submittedFilters, Math.max(0, offset - PAGE_SIZE))}
            >
              <ChevronLeft className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Previous</span>
            </Button>
            <Button
              type="button"
              variant="outline"
              size="compact"
              disabled={!hasNext || searchLoading}
              onClick={() => void runSearch(submittedFilters, offset + PAGE_SIZE)}
            >
              <span>Next</span>
              <ChevronRight className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
            </Button>
          </div>
        </div>

        <DataTable
          columns={visibleColumns}
          rows={results}
          caption="Archive search results"
          getRowKey={(ticket) => ticket.id}
          loading={showSearchLoading}
          loadingLabel="Searching archive"
          emptyMessage="No tickets matched your archive query."
          sort={submittedFilters.sort}
          onSortChange={handleSortChange}
          filters={tableFilters}
          onFilterChange={handleTableFilterChange}
          selectedRowKey={selectedTicket?.id ?? null}
          onRowClick={(ticket) => void handleSelectRow(ticket.id)}
          containerClassName="min-h-48 max-h-[48dvh]"
        />
      </Card>

      <div className="flex min-w-0 flex-col gap-3">
        {detailError && (
          <Alert variant="destructive">
            <AlertCircle aria-hidden="true" focusable="false" />
            <AlertDescription>{detailError}</AlertDescription>
          </Alert>
        )}
        <TicketDetail
          ticket={selectedTicket}
          comments={lists.comments.items}
          links={lists.links.items}
          attachments={[
            ...lists.attachments.items,
            ...lists.comments.items.flatMap((comment) => comment.attachments),
          ]}
          watchers={lists.watchers.items}
          approvals={lists.approvals.items}
          alert={selectedAlert}
          paging={lists}
          currentUserId={currentUserId}
          operators={operators}
          usersById={usersById}
          readOnly={true}
          isLoading={showDetailLoading}
          onReopen={workspaceReadOnly ? undefined : handleReopenSelected}
        />
      </div>
    </section>
  );
}
