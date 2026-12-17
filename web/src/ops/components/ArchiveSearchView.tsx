import {
  AlertCircle,
  Archive,
  ArrowLeft,
  ChevronLeft,
  ChevronRight,
  RotateCcw,
  Search,
} from 'lucide-react';
import { type FormEvent, useCallback, useEffect, useId, useRef, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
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
import { Skeleton } from '@/components/ui/skeleton';
import { cn, fromSelectValue, toSelectValue } from '@/lib/utils';
import {
  PriorityBadge,
  StatusPill,
  TicketTypeBadge,
  useDelayedPending,
} from '@/shared/DesignPrimitives';
import { apiFetch } from '@/shared/api';
import {
  getAllStatusOptions,
  getPriorityOptions,
  getStatusOptions,
} from '@/shared/ticketSchema';
import {
  TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type Priority,
  type TicketCommentRecord,
  type TicketLinkRecord,
  type TicketRecord,
  type TicketType,
  type UserRecord,
} from '@/shared/types';
import { useOpsTicketSchema } from '../TicketSchemaContext';
import { formatRelativeTime, formatTimestamp } from '../ticketFieldMeta';
import { TicketDetail } from './TicketDetail';

/** Paginated response returned by `GET /api/v1/tickets/search`. */
export interface TicketSearchResponse {
  items: TicketRecord[];
  total: number;
  limit: number;
  offset: number;
}

/** Ticket snapshot returned by `GET /api/v1/tickets/{id}` for read-only archive previews. */
export interface TicketDetailResponse {
  ticket: TicketRecord;
  comments: TicketCommentRecord[];
  links: TicketLinkRecord[];
}

/** Props for {@link ArchiveSearchView}. */
export interface ArchiveSearchViewProps {
  /** Assignable operator directory used in the Assignee filter and detail preview. */
  operators: UserRecord[];
  /** Lookup map of all known users keyed by user ID. */
  usersById: Map<string, UserRecord>;
  /** Currently signed-in operator user ID. */
  currentUserId?: string;
  /** Callback invoked when an archived or closed ticket is reopened into the active queue. */
  onTicketReopened: (ticket: TicketRecord) => void;
  /** Optional callback to return to the active ticket queue. */
  onBackToActive?: () => void;
}

interface ArchiveSearchFilters {
  q: string;
  ticketType: TicketType | '';
  status: string;
  priority: Priority | '';
  assigneeId: string;
  includeArchived: boolean;
}

const INITIAL_FILTERS: ArchiveSearchFilters = {
  q: '',
  ticketType: '',
  status: '',
  priority: '',
  assigneeId: '',
  includeArchived: true,
};

const PAGE_SIZE = 25;

function isAbortError(error: unknown): boolean {
  return error instanceof Error && error.name === 'AbortError';
}

function hasCustomFilters(filters: ArchiveSearchFilters): boolean {
  return Boolean(
    filters.q.trim() ||
      filters.ticketType ||
      filters.status ||
      filters.priority ||
      filters.assigneeId ||
      !filters.includeArchived,
  );
}

/**
 * Server-backed archive and full history search workspace with multi-faceted filters,
 * pagination, delayed skeleton placeholders, and a read-only {@link TicketDetail} preview pane.
 */
export function ArchiveSearchView({
  operators,
  usersById,
  currentUserId = '',
  onTicketReopened,
  onBackToActive,
}: ArchiveSearchViewProps) {
  const idPrefix = useId();
  const schema = useOpsTicketSchema();
  const [draftFilters, setDraftFilters] = useState<ArchiveSearchFilters>(INITIAL_FILTERS);
  const [submittedFilters, setSubmittedFilters] = useState<ArchiveSearchFilters>(INITIAL_FILTERS);
  const [offset, setOffset] = useState(0);

  const [results, setResults] = useState<TicketRecord[]>([]);
  const [total, setTotal] = useState(0);
  const [searchLoading, setSearchLoading] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);

  const [selectedDetail, setSelectedDetail] = useState<TicketDetailResponse | null>(null);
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
        const params = new URLSearchParams();
        const trimmedQ = filters.q.trim();
        const ticketType = fromSelectValue(filters.ticketType);
        const status = fromSelectValue(filters.status);
        const priority = fromSelectValue(filters.priority);
        const assigneeId = fromSelectValue(filters.assigneeId);

        if (trimmedQ) {
          params.set('q', trimmedQ);
        }
        if (ticketType) {
          params.set('ticket_type', ticketType);
        }
        if (status) {
          params.set('status', status);
        }
        if (priority) {
          params.set('priority', priority);
        }
        if (assigneeId) {
          params.set('assignee_id', assigneeId);
        }
        params.set('include_archived', filters.includeArchived ? 'true' : 'false');
        params.set('limit', String(PAGE_SIZE));
        params.set('offset', String(targetOffset));

        const data = await apiFetch<TicketSearchResponse>(
          `/api/v1/tickets/search?${params.toString()}`,
          { signal: controller.signal },
        );
        if (controller.signal.aborted || requestSeq !== searchSeqRef.current) {
          return;
        }
        setResults(data.items);
        setTotal(data.total);
        setOffset(data.offset);
      } catch (error) {
        if (controller.signal.aborted || requestSeq !== searchSeqRef.current || isAbortError(error)) {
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

  async function handleSelectRow(ticketId: string) {
    detailAbortRef.current?.abort();
    const controller = new AbortController();
    detailAbortRef.current = controller;
    const requestSeq = ++detailSeqRef.current;

    setDetailLoading(true);
    setDetailError(null);
    try {
      const detail = await apiFetch<TicketDetailResponse>(
        `/api/v1/tickets/${encodeURIComponent(ticketId)}`,
        {
          signal: controller.signal,
        },
      );
      if (controller.signal.aborted || requestSeq !== detailSeqRef.current) {
        return;
      }
      setSelectedDetail(detail);
    } catch (error) {
      if (controller.signal.aborted || requestSeq !== detailSeqRef.current || isAbortError(error)) {
        return;
      }
      setDetailError(error instanceof Error ? error.message : 'Unable to load ticket details.');
    } finally {
      if (!controller.signal.aborted && requestSeq === detailSeqRef.current) {
        setDetailLoading(false);
      }
    }
  }

  async function handleReopenSelected() {
    if (!selectedDetail) {
      return;
    }
    const reopened = await apiFetch<TicketRecord>(
      `/api/v1/tickets/${encodeURIComponent(selectedDetail.ticket.id)}/reopen`,
      { method: 'POST' },
    );
    onTicketReopened(reopened);
  }

  function handleSearchSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const nextSubmitted = { ...draftFilters };
    setSubmittedFilters(nextSubmitted);
    void runSearch(nextSubmitted, 0);
  }

  function handleResetFilters() {
    setDraftFilters(INITIAL_FILTERS);
    setSubmittedFilters(INITIAL_FILTERS);
    void runSearch(INITIAL_FILTERS, 0);
  }

  const canReset = hasCustomFilters(draftFilters) || hasCustomFilters(submittedFilters);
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
          className="grid grid-cols-1 items-end gap-2 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-[minmax(14rem,1.4fr)_repeat(4,minmax(8.5rem,1fr))_auto_auto]"
        >
          <div className="flex min-w-0 flex-col gap-1">
            <Label
              htmlFor={`${idPrefix}-q`}
              className="text-xs leading-4 font-semibold text-muted-foreground"
            >
              Keyword
            </Label>
            <div className="relative min-w-0">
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
                placeholder="Ticket key, title, or description..."
                value={draftFilters.q}
                onChange={(event) =>
                  setDraftFilters((prev) => ({ ...prev, q: event.target.value }))
                }
                className="h-8 ps-7.5 text-[0.8125rem] [@media(pointer:coarse)]:h-[var(--control-height)]"
              />
            </div>
          </div>

          <div className="flex min-w-0 flex-col gap-1">
            <Label
              htmlFor={`${idPrefix}-type`}
              className="text-xs leading-4 font-semibold text-muted-foreground"
            >
              Type
            </Label>
            <Select
              value={toSelectValue(draftFilters.ticketType)}
              onValueChange={(nextValue) => {
                const nextType = fromSelectValue(nextValue) as TicketType | '';
                setDraftFilters((prev) => {
                  const compatibleStatus =
                    !nextType ||
                    !prev.status ||
                    getStatusOptions(schema, nextType, { includeInactive: true }).some(
                      (o) => o.option_key === prev.status,
                    )
                      ? prev.status
                      : '';
                  return {
                    ...prev,
                    ticketType: nextType,
                    status: compatibleStatus,
                  };
                });
              }}
            >
              <SelectTrigger
                id={`${idPrefix}-type`}
                size="compact"
                className="w-full [@media(pointer:coarse)]:h-[var(--control-height)]"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={toSelectValue('')}>All types</SelectItem>
                {TICKET_TYPES.map((type) => (
                  <SelectItem key={type} value={type}>
                    {TICKET_TYPE_LABELS[type]}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>

          <div className="flex min-w-0 flex-col gap-1">
            <Label
              htmlFor={`${idPrefix}-status`}
              className="text-xs leading-4 font-semibold text-muted-foreground"
            >
              Status
            </Label>
            <Select
              value={toSelectValue(draftFilters.status)}
              onValueChange={(nextValue) =>
                setDraftFilters((prev) => ({ ...prev, status: fromSelectValue(nextValue) }))
              }
            >
              <SelectTrigger
                id={`${idPrefix}-status`}
                size="compact"
                className="w-full [@media(pointer:coarse)]:h-[var(--control-height)]"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={toSelectValue('')}>All statuses</SelectItem>
                {(draftFilters.ticketType
                  ? getStatusOptions(schema, draftFilters.ticketType, { includeInactive: true })
                  : getAllStatusOptions(schema, { includeInactive: true })
                ).map((s) => (
                  <SelectItem key={s.option_key} value={toSelectValue(s.option_key)}>
                    {s.is_active ? s.label : `${s.label} (Inactive)`}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>

          <div className="flex min-w-0 flex-col gap-1">
            <Label
              htmlFor={`${idPrefix}-priority`}
              className="text-xs leading-4 font-semibold text-muted-foreground"
            >
              Priority
            </Label>
            <Select
              value={toSelectValue(draftFilters.priority)}
              onValueChange={(nextValue) =>
                setDraftFilters((prev) => ({
                  ...prev,
                  priority: fromSelectValue(nextValue) as Priority | '',
                }))
              }
            >
              <SelectTrigger
                id={`${idPrefix}-priority`}
                size="compact"
                className="w-full [@media(pointer:coarse)]:h-[var(--control-height)]"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={toSelectValue('')}>All priorities</SelectItem>
                {getPriorityOptions(schema, { includeInactive: true }).map((p) => (
                  <SelectItem key={p.id} value={toSelectValue(p.option_key)}>
                    {p.is_active ? p.label : `${p.label} (Inactive)`}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>

          <div className="flex min-w-0 flex-col gap-1">
            <Label
              htmlFor={`${idPrefix}-assignee`}
              className="text-xs leading-4 font-semibold text-muted-foreground"
            >
              Assignee
            </Label>
            <Select
              value={toSelectValue(draftFilters.assigneeId)}
              onValueChange={(nextValue) =>
                setDraftFilters((prev) => ({
                  ...prev,
                  assigneeId: fromSelectValue(nextValue),
                }))
              }
            >
              <SelectTrigger
                id={`${idPrefix}-assignee`}
                size="compact"
                className="w-full [@media(pointer:coarse)]:h-[var(--control-height)]"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={toSelectValue('')}>Anyone</SelectItem>
                {operators.map((op) => (
                  <SelectItem key={op.id} value={toSelectValue(op.id)}>
                    {op.display_name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>

          <div className="flex h-8 items-center gap-2 [@media(pointer:coarse)]:h-[var(--control-height)]">
            <Checkbox
              id={`${idPrefix}-include-archived`}
              checked={draftFilters.includeArchived}
              onCheckedChange={(checked) =>
                setDraftFilters((prev) => ({
                  ...prev,
                  includeArchived: checked === true,
                }))
              }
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
          </div>
        </form>
      </Card>

      {searchError && (
        <Alert variant="destructive">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{searchError}</AlertDescription>
        </Alert>
      )}

      <div className="grid grid-cols-1 gap-2.5 min-[901px]:grid-cols-[minmax(21rem,27rem)_minmax(0,1fr)]">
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

          <div className="min-h-48 max-h-[72dvh] overflow-y-auto overscroll-contain">
            {showSearchLoading ? (
              <div
                role="status"
                aria-busy="true"
                aria-label="Searching archive"
                className="space-y-1.5 p-2.5"
              >
                <span className="sr-only">Searching server history...</span>
                {[0, 1, 2, 3, 4].map((index) => (
                  <div
                    key={index}
                    aria-hidden="true"
                    className="space-y-1.5 rounded-[var(--radius-control)] border border-border px-2.5 py-2"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <Skeleton className="h-3.5 w-3/4" />
                      <Skeleton className="h-3.5 w-10" />
                    </div>
                    <div className="flex items-center gap-1.5">
                      <Skeleton className="h-4 w-16 rounded-full" />
                      <Skeleton className="h-4 w-14 rounded-full" />
                      <Skeleton className="h-4 w-18 rounded-full" />
                    </div>
                  </div>
                ))}
              </div>
            ) : !searchLoading && results.length === 0 ? (
              <div className="grid place-content-center justify-items-center gap-2 p-8 text-center text-muted-foreground">
                <p className="text-sm">No tickets matched your archive query.</p>
              </div>
            ) : results.length > 0 ? (
              <ul className="divide-y divide-border">
                {results.map((item) => {
                  const isSelected = selectedDetail?.ticket.id === item.id;
                  return (
                    <li key={item.id}>
                      <button
                        type="button"
                        aria-pressed={isSelected}
                        onClick={() => void handleSelectRow(item.id)}
                        className={cn(
                          'flex w-full cursor-pointer flex-col gap-1 border-0 border-s-[3px] px-3 py-1.5 text-start transition-colors duration-[var(--motion-duration-fast)] focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-inset focus-visible:ring-ring forced-colors:focus-visible:outline forced-colors:focus-visible:outline-2 forced-colors:focus-visible:-outline-offset-2 [@media(pointer:coarse)]:min-h-11',
                          isSelected
                            ? 'border-s-primary bg-accent/50 forced-colors:border-s-[Highlight]'
                            : 'border-s-transparent bg-card hover:bg-muted/70',
                        )}
                      >
                        <div className="flex min-w-0 items-center gap-2">
                          <span className="shrink-0 font-mono text-xs leading-4 font-semibold whitespace-nowrap text-primary tabular-nums">
                            {item.ticket_key}
                          </span>
                          <span
                            title={item.title}
                            className="min-w-0 flex-1 truncate text-[0.8125rem] leading-[1.35] font-semibold text-foreground"
                          >
                            {item.title}
                          </span>
                          <time
                            className="shrink-0 font-mono text-xs font-medium whitespace-nowrap text-muted-foreground tabular-nums"
                            dateTime={item.updated_at}
                            title={formatTimestamp(item.updated_at)}
                          >
                            {formatRelativeTime(item.updated_at)}
                          </time>
                        </div>
                        <div className="flex flex-wrap items-center gap-1.5">
                          <TicketTypeBadge ticketType={item.ticket_type} />
                          <PriorityBadge schema={schema} priority={item.priority} />
                          <StatusPill
                            schema={schema}
                            ticketType={item.ticket_type}
                            status={item.status}
                          />
                          {item.is_archived && (
                            <Badge
                              variant="outline"
                              className="border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] font-mono text-[0.71875rem] text-[var(--color-waiting-fg)]"
                            >
                              <Archive
                                className="size-3 shrink-0"
                                aria-hidden="true"
                                focusable="false"
                              />
                              <span>Archived</span>
                            </Badge>
                          )}
                        </div>
                      </button>
                    </li>
                  );
                })}
              </ul>
            ) : null}
          </div>
        </Card>

        <div className="flex min-w-0 flex-col gap-3">
          {detailError && (
            <Alert variant="destructive">
              <AlertCircle aria-hidden="true" focusable="false" />
              <AlertDescription>{detailError}</AlertDescription>
            </Alert>
          )}
          <TicketDetail
            ticket={selectedDetail?.ticket ?? null}
            comments={selectedDetail?.comments ?? []}
            links={selectedDetail?.links ?? []}
            currentUserId={currentUserId}
            operators={operators}
            usersById={usersById}
            readOnly={true}
            isLoading={showDetailLoading}
            onReopen={handleReopenSelected}
          />
        </div>
      </div>
    </section>
  );
}
