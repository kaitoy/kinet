import {
  AlertTriangle,
  History,
  RefreshCw,
  RotateCcw,
  Search,
} from 'lucide-react';
import { type FormEvent, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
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
import { fromSelectValue, toSelectValue } from '@/lib/utils';
import { AutomationBadge, useDelayedPending } from '@/shared/DesignPrimitives';
import { UserAvatar } from '@/shared/UserAvatar';
import { apiFetch } from '@/shared/api';
import type {
  Page,
  TicketAuditLogRecord,
  TicketRecord,
  UserGroupRecord,
  UserRecord,
} from '@/shared/types';
import { formatTimestamp } from '@/shared/formatTimestamp';
import { useOpsTicketSchema } from '../TicketSchemaContext';
import {
  AUDIT_ACTION_OPTIONS,
  buildAuditLogsPath,
  extractAuditReferenceIds,
  formatAuditActionLabel,
  formatAuditDiffValue,
  formatAuditFieldLabel,
} from '../auditHistoryMeta';
import { useResolvedTicketNames, useResolvedUsers } from '../hooks/useResolvedNames';

/** Stable default so memoized consumers do not recompute on every render. */
const NO_GROUPS: readonly UserGroupRecord[] = [];

const AUDIT_PAGE_SIZE = 20;

type AuditSortOrder = '-created_at' | 'created_at';

/** Props for {@link TicketAuditHistory}. */
export interface TicketAuditHistoryProps {
  /** Active or archived ticket whose audit history is inspected. */
  ticket: TicketRecord;
  /** Whether the Audit History tab is currently visible (controls on-demand fetching). */
  active: boolean;
  /** Locally known users keyed by user ID to avoid redundant name-resolution calls. */
  usersById: Map<string, UserRecord>;
  /** Locally known user groups used to label group assignment changes. */
  groups?: readonly UserGroupRecord[];
  /** Locally known tickets to avoid redundant ticket-key lookups for active peers. */
  activeTickets?: readonly TicketRecord[];
  /** Optional callback to open a referenced peer ticket when clicked in diffs. */
  onSelectTicket?: (ticketId: string) => void;
}

function isAbortError(error: unknown): boolean {
  return error instanceof Error && error.name === 'AbortError';
}

/**
 * On-demand ticket change history timeline with `a2flow`-style filtering, sorting,
 * incremental pagination, and batch user/ticket reference resolution.
 */
export function TicketAuditHistory({
  ticket,
  active,
  usersById,
  groups = NO_GROUPS,
  activeTickets = [],
  onSelectTicket,
}: TicketAuditHistoryProps) {
  const idPrefix = useId();
  const schema = useOpsTicketSchema();

  const [entries, setEntries] = useState<TicketAuditLogRecord[]>([]);
  const [nextOffset, setNextOffset] = useState(0);
  const [loading, setLoading] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [hasMore, setHasMore] = useState(false);

  const [actionFilter, setActionFilter] = useState('');
  const [fieldDraft, setFieldDraft] = useState('');
  const [fieldFilter, setFieldFilter] = useState('');
  const [sortOrder, setSortOrder] = useState<AuditSortOrder>('-created_at');
  const [refreshTick, setRefreshTick] = useState(0);

  const abortRef = useRef<AbortController | null>(null);
  const requestSeqRef = useRef(0);
  const loadedKeyRef = useRef<string | null>(null);

  const showInitialLoading = useDelayedPending(loading && entries.length === 0);
  const hasCustomQuery = Boolean(
    actionFilter || fieldFilter || fieldDraft.trim() || sortOrder !== '-created_at',
  );

  const queryKey = `${ticket.id}|${actionFilter}|${fieldFilter}|${sortOrder}|${refreshTick}`;

  const fetchPage = useCallback(
    async (
      targetTicketId: string,
      targetOffset: number,
      mode: 'replace' | 'append',
      opts: { action: string; field: string; sort: AuditSortOrder; key: string },
    ) => {
      abortRef.current?.abort();
      const controller = new AbortController();
      abortRef.current = controller;
      const reqSeq = ++requestSeqRef.current;

      if (mode === 'replace') {
        setLoading(true);
        setLoadingMore(false);
      } else {
        setLoadingMore(true);
      }
      setError(null);

      try {
        const path = buildAuditLogsPath(targetTicketId, {
          limit: AUDIT_PAGE_SIZE,
          offset: targetOffset,
          sort: opts.sort === '-created_at' ? undefined : opts.sort,
          action: opts.action || undefined,
          field: opts.field || undefined,
        });
        const page = await apiFetch<Page<TicketAuditLogRecord>>(path, {
          signal: controller.signal,
        });
        if (controller.signal.aborted || reqSeq !== requestSeqRef.current) {
          return;
        }
        setEntries((prev) => {
          if (mode === 'replace') {
            return page.items;
          }
          const seen = new Set(prev.map((item) => item.id));
          const merged = [...prev];
          for (const item of page.items) {
            if (!seen.has(item.id)) {
              seen.add(item.id);
              merged.push(item);
            }
          }
          return merged;
        });
        const loadedUpTo = targetOffset + page.items.length;
        setNextOffset(loadedUpTo);
        setHasMore(page.items.length > 0 && loadedUpTo < page.total);
        loadedKeyRef.current = opts.key;
      } catch (err) {
        if (controller.signal.aborted || reqSeq !== requestSeqRef.current || isAbortError(err)) {
          return;
        }
        setError(err instanceof Error ? err.message : 'Unable to load audit logs.');
      } finally {
        if (!controller.signal.aborted && reqSeq === requestSeqRef.current) {
          setLoading(false);
          setLoadingMore(false);
        }
      }
    },
    [],
  );

  useEffect(() => {
    if (!active) {
      abortRef.current?.abort();
      requestSeqRef.current += 1;
      setLoading(false);
      setLoadingMore(false);
      return;
    }
    if (loadedKeyRef.current === queryKey) {
      return;
    }
    void fetchPage(ticket.id, 0, 'replace', {
      action: actionFilter,
      field: fieldFilter,
      sort: sortOrder,
      key: queryKey,
    });
    return () => {
      abortRef.current?.abort();
    };
  }, [active, queryKey, ticket.id, actionFilter, fieldFilter, sortOrder, fetchPage]);

  const { userIds, ticketIds } = useMemo(() => extractAuditReferenceIds(entries), [entries]);
  const resolvedUsers = useResolvedUsers(userIds, usersById);
  const userNames = useMemo(
    () => new Map(Array.from(resolvedUsers.entries(), ([id, entry]) => [id, entry.display_name])),
    [resolvedUsers],
  );
  const ticketNames = useResolvedTicketNames(ticketIds, activeTickets);

  const formatCtx = useMemo(
    () => ({
      ticketType: ticket.ticket_type,
      schema,
      userNames,
      ticketNames,
      groupNames: new Map(groups.map((g) => [g.id, g.name])),
    }),
    [ticket.ticket_type, schema, userNames, ticketNames, groups],
  );

  function handleFieldSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmed = fieldDraft.trim();
    if (trimmed === fieldFilter) {
      setRefreshTick((tick) => tick + 1);
      return;
    }
    setFieldFilter(trimmed);
  }

  function handleResetFilters() {
    setActionFilter('');
    setFieldDraft('');
    setFieldFilter('');
    setSortOrder('-created_at');
  }

  function handleRefresh() {
    setRefreshTick((tick) => tick + 1);
  }

  function handleLoadMore() {
    if (loading || loadingMore || !hasMore) {
      return;
    }
    void fetchPage(ticket.id, nextOffset, 'append', {
      action: actionFilter,
      field: fieldFilter,
      sort: sortOrder,
      key: queryKey,
    });
  }

  function renderDiffValue(field: string, value: unknown, isAfter: boolean) {
    const formatted = formatAuditDiffValue(field, value, formatCtx);
    if (
      field === 'target_ticket_id' &&
      typeof value === 'string' &&
      onSelectTicket &&
      ticketNames.has(value)
    ) {
      return (
        <button
          type="button"
          onClick={() => onSelectTicket(value)}
          className="inline cursor-pointer border-0 bg-transparent p-0 font-mono text-xs font-semibold text-primary underline-offset-2 hover:underline focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring"
        >
          {formatted}
        </button>
      );
    }
    if (isAfter) {
      return <strong className="font-semibold text-foreground">{formatted}</strong>;
    }
    return <span className="text-muted-foreground">{formatted}</span>;
  }

  return (
    <div className="flex flex-col gap-3">
      <form
        onSubmit={handleFieldSubmit}
        className="flex flex-wrap items-end gap-2 rounded-[var(--radius-control)] border border-border bg-muted/30 p-2.5"
      >
        <div className="flex min-w-36 flex-col gap-1">
          <Label
            htmlFor={`${idPrefix}-audit-action`}
            className="text-xs leading-4 font-semibold text-muted-foreground"
          >
            Action
          </Label>
          <Select
            value={toSelectValue(actionFilter)}
            onValueChange={(nextValue) => setActionFilter(fromSelectValue(nextValue))}
          >
            <SelectTrigger id={`${idPrefix}-audit-action`} size="compact" className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={toSelectValue('')}>All actions</SelectItem>
              {AUDIT_ACTION_OPTIONS.map((item) => (
                <SelectItem key={item.value} value={item.value}>
                  {item.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>

        <div className="flex min-w-44 flex-1 flex-col gap-1">
          <Label
            htmlFor={`${idPrefix}-audit-field`}
            className="text-xs leading-4 font-semibold text-muted-foreground"
          >
            Field
          </Label>
          <div className="relative min-w-0">
            <Search
              className="pointer-events-none absolute start-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground"
              aria-hidden="true"
              focusable="false"
            />
            <Input
              id={`${idPrefix}-audit-field`}
              type="search"
              spellCheck={false}
              autoCorrect="off"
              autoCapitalize="none"
              placeholder="e.g. status, details.severity"
              value={fieldDraft}
              onChange={(event) => setFieldDraft(event.target.value)}
              className="h-8 ps-7.5 text-[0.8125rem] [@media(pointer:coarse)]:h-[var(--control-height)]"
            />
          </div>
        </div>

        <div className="flex min-w-32 flex-col gap-1">
          <Label
            htmlFor={`${idPrefix}-audit-order`}
            className="text-xs leading-4 font-semibold text-muted-foreground"
          >
            Order
          </Label>
          <Select
            value={sortOrder}
            onValueChange={(nextValue) => setSortOrder(nextValue as AuditSortOrder)}
          >
            <SelectTrigger id={`${idPrefix}-audit-order`} size="compact" className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="-created_at">Newest first</SelectItem>
              <SelectItem value="created_at">Oldest first</SelectItem>
            </SelectContent>
          </Select>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            type="submit"
            size="compact"
            variant="secondary"
            disabled={loading}
            className="[@media(pointer:coarse)]:h-[var(--control-height)]"
          >
            Apply
          </Button>
          <Button
            type="button"
            variant="outline"
            size="compact"
            disabled={loading}
            onClick={handleRefresh}
            className="[@media(pointer:coarse)]:h-[var(--control-height)]"
          >
            <RefreshCw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
            <span>Refresh</span>
          </Button>
          {hasCustomQuery && (
            <Button
              type="button"
              variant="outline"
              size="compact"
              disabled={loading}
              onClick={handleResetFilters}
              className="[@media(pointer:coarse)]:h-[var(--control-height)]"
            >
              <RotateCcw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Reset</span>
            </Button>
          )}
        </div>
      </form>

      {showInitialLoading ? (
        <div
          role="status"
          aria-busy="true"
          aria-label="Loading audit history"
          className="flex flex-col gap-3 py-2"
        >
          <span className="sr-only">Loading audit history...</span>
          <div aria-hidden="true" className="space-y-2.5">
            <Skeleton className="h-20 w-full" />
            <Skeleton className="h-20 w-full" />
          </div>
        </div>
      ) : error ? (
        <Alert variant="destructive" className="items-center">
          <AlertTriangle aria-hidden="true" focusable="false" />
          <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-2">
            <span>{error}</span>
            <Button
              type="button"
              variant="secondary"
              size="compact"
              onClick={handleRefresh}
            >
              Retry
            </Button>
          </AlertDescription>
        </Alert>
      ) : !loading && entries.length === 0 ? (
        <p className="text-[0.8125rem] text-muted-foreground">
          {actionFilter || fieldFilter
            ? 'No audit entries match the active filters.'
            : 'No audit entries recorded for this ticket yet.'}
        </p>
      ) : entries.length > 0 ? (
        <>
          <ol role="list" className="flex flex-col gap-2.5">
            {entries.map((entry) => {
              const diffEntries = Object.entries(entry.diffs ?? {});
              const actorName =
                entry.actor_display_name ??
                userNames.get(entry.actor_id) ??
                usersById.get(entry.actor_id)?.display_name ??
                entry.actor_id;
              return (
                <li
                  key={entry.id}
                  className="flex flex-col gap-2 rounded-[var(--radius-control)] border border-border bg-[var(--color-surface-recessed)] p-3"
                >
                  <div className="flex flex-wrap items-center gap-2">
                    <Badge
                      variant="outline"
                      title={entry.action}
                      className="gap-1 font-mono text-[0.71875rem]"
                    >
                      <History className="size-3 shrink-0" aria-hidden="true" focusable="false" />
                      <span>{formatAuditActionLabel(entry.action)}</span>
                    </Badge>
                    <UserAvatar
                      seed={entry.actor_id}
                      userId={entry.actor_id}
                      variant={
                        usersById.get(entry.actor_id)?.avatar_style ??
                        resolvedUsers.get(entry.actor_id)?.avatar_style ??
                        entry.actor_avatar_style
                      }
                      avatarUpdatedAt={
                        usersById.get(entry.actor_id)?.avatar_updated_at ??
                        resolvedUsers.get(entry.actor_id)?.avatar_updated_at ??
                        entry.actor_avatar_updated_at
                      }
                      size={20}
                    />
                    <strong className="text-sm font-semibold text-foreground">{actorName}</strong>
                    {entry.automation_rule_name && (
                      <>
                        <AutomationBadge />
                        <span className="text-xs text-muted-foreground">
                          Rule: {entry.automation_rule_name}
                        </span>
                      </>
                    )}
                    <time
                      dateTime={entry.created_at}
                      className="font-mono text-xs font-medium text-muted-foreground tabular-nums"
                    >
                      {formatTimestamp(entry.created_at)}
                    </time>
                  </div>
                  {diffEntries.length > 0 && (
                    <ul
                      role="list"
                      className="space-y-1 rounded-[var(--radius-xs)] border border-border bg-card px-3 py-2 font-mono text-xs leading-relaxed"
                    >
                      {diffEntries.map(([field, change]) => (
                        <li key={field}>
                          <code
                            title={field}
                            className="rounded-[var(--radius-xs)] bg-muted px-1 py-0.5 text-foreground"
                          >
                            {formatAuditFieldLabel(field, ticket.ticket_type, schema)}
                          </code>
                          {': '}
                          {renderDiffValue(field, change?.before, false)}
                          {' → '}
                          {renderDiffValue(field, change?.after, true)}
                        </li>
                      ))}
                    </ul>
                  )}
                </li>
              );
            })}
          </ol>

          {hasMore && (
            <div className="flex justify-center pt-1">
              <Button
                type="button"
                variant="outline"
                size="compact"
                disabled={loadingMore}
                onClick={handleLoadMore}
                className="[@media(pointer:coarse)]:h-[var(--control-height)]"
              >
                {loadingMore ? 'Loading more...' : 'Load more'}
              </Button>
            </div>
          )}
        </>
      ) : null}
    </div>
  );
}
